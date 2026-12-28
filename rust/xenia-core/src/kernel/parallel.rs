//! The six hardware threads side by side.
//!
//! The kernel stays on one host thread: scheduling, system calls, interrupts and everything else
//! that changes kernel state happen there, in turns, as without this module. Only batches of
//! recompiled guest code, which touch nothing but guest memory and their own registers, run
//! elsewhere: each hardware thread has a host thread for them.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::{Duration, Instant};

use super::fast_calls::FastCalls;
use super::{
    FaultTrackingMemory, GuestMemoryFault, GuestQuantum, KernelExecutionError, KernelRuntime,
    NtStatus, ProcessGuestMemory, ProcessTable, ThreadId, XENON_HARDWARE_THREADS,
};
use crate::cpu::{PpcError, PpcInterpreter};
use crate::jit::Jit;
use crate::memory::GuestMemoryAccess;

const CPUS: usize = XENON_HARDWARE_THREADS as usize;
/// How long a hardware thread that waits for the kernel looks at the shared state before it
/// sleeps. Most batches end in a system call after a few microseconds, and waking a thread takes
/// as long.
const SPIN: Duration = Duration::from_micros(40);
/// The same for the kernel, which six others keep awake: longer costs a quarter of a core and
/// gains nothing.
const KERNEL_SPIN: Duration = Duration::from_micros(5);
/// How long the kernel sleeps at most: idle hardware threads may have become due meanwhile.
const REST: Duration = Duration::from_micros(100);
/// How long an idle hardware thread is left alone after it found nothing to run, unless something
/// is signaled: only deadlines, which count in milliseconds, can bring it work meanwhile.
const LOOK_AGAIN: Duration = Duration::from_micros(50);

/// A batch of recompiled code to run.
struct Batch {
    interpreter: Box<PpcInterpreter>,
    process_id: u32,
    thread_id: ThreadId,
    jit: Arc<Jit>,
    limit: usize,
    stop: u32,
}

/// The registers after a batch and how it ended.
struct Outcome {
    interpreter: Box<PpcInterpreter>,
    completed: usize,
    error: Option<PpcError>,
    fault: Option<GuestMemoryFault>,
}

enum Exchange {
    Empty,
    Batch(Batch),
    Outcome(Outcome),
}

const IDLE: u8 = 0;
const READY: u8 = 1;
const DONE: u8 = 2;
const STOP: u8 = 3;
const DEAD: u8 = 4;

struct Slot {
    /// What `exchange` holds; whoever may take it reads this first.
    state: AtomicU8,
    exchange: Mutex<Box<Exchange>>,
}

impl Slot {
    fn put(&self, exchange: Exchange, state: u8) {
        **self.exchange.lock().expect("a guest CPU thread panicked") = exchange;
        self.state.store(state, Ordering::Release);
    }

    fn take(&self) -> Exchange {
        let mut exchange = self.exchange.lock().expect("a guest CPU thread panicked");
        std::mem::replace(&mut **exchange, Exchange::Empty)
    }
}

/// Tells the kernel thread when a worker ends for any reason, a panic among them.
struct Farewell<'a>(&'a Slot, &'a Thread);

impl Drop for Farewell<'_> {
    fn drop(&mut self) {
        self.0.state.store(DEAD, Ordering::Release);
        self.1.unpark();
    }
}

fn work(slot: &Slot, processes: &ProcessTable, calls: &FastCalls, kernel: &Thread) {
    let _farewell = Farewell(slot, kernel);
    loop {
        let waiting = Instant::now();
        loop {
            match slot.state.load(Ordering::Acquire) {
                READY => break,
                STOP => return,
                _ if waiting.elapsed() < SPIN => std::hint::spin_loop(),
                _ => std::thread::park(),
            }
        }
        let Exchange::Batch(mut batch) = slot.take() else {
            unreachable!("the slot holds a batch when it is ready");
        };
        let flat = crate::guest_arena::FlatMemory::new(Arc::clone(batch.jit.arena()));
        let mut memory = ProcessGuestMemory {
            flat,
            processes,
            process_id: batch.process_id,
            instruction_pc: 0,
            trace_physical_cpu_writes: false,
        };
        let mut memory = FaultTrackingMemory::new(&mut memory);
        let mut completed = 0;
        let error = loop {
            let (done, error) = batch.jit.execute(
                &mut batch.interpreter,
                &mut memory,
                batch.limit - completed,
                batch.stop,
            );
            completed += done;
            if let Some(PpcError::SystemCall { pc, level: 2 }) = error
                && completed + 1 < batch.limit
                && let Some(flat) = memory.flat_memory()
                && calls.run(
                    pc,
                    &mut batch.interpreter.state,
                    flat,
                    batch.process_id,
                    batch.thread_id,
                )
            {
                completed += 1;
                if batch.interpreter.state.pc != batch.stop {
                    continue;
                }
                break None;
            }
            break error;
        };
        let outcome = Outcome {
            interpreter: batch.interpreter,
            completed,
            error,
            fault: memory.fault(),
        };
        slot.put(Exchange::Outcome(outcome), DONE);
        kernel.unpark();
    }
}

struct Cpu {
    slot: Arc<Slot>,
    worker: Option<std::thread::JoinHandle<()>>,
    /// The turn in progress; its batch is with the worker.
    quantum: Option<GuestQuantum>,
    /// Room for the registers of the next batch: they are large, and move by pointer.
    spare: Option<Box<PpcInterpreter>>,
    /// When it last found nothing to run, and the count of signals before it looked.
    idle: Option<(Instant, u64)>,
}

/// What a call of [`ParallelCpus::turn`] did.
pub enum Turn {
    /// A guest thread advanced by this many instructions.
    Ran(ThreadId, usize),
    /// Every hardware thread is either busy or has nothing to run.
    Waiting,
    /// No hardware thread has anything to run.
    Idle,
}

pub struct ParallelCpus {
    cpus: Vec<Cpu>,
    next: usize,
    /// Since when nothing has happened.
    quiet: Option<Instant>,
}

impl ParallelCpus {
    /// Must be called on the thread that will call [`Self::turn`].
    /// `imports`: the addresses of the title's import stubs, with the system call of each.
    pub fn start(
        runtime: &KernelRuntime,
        imports: impl Iterator<Item = (u32, u32)>,
    ) -> std::io::Result<Self> {
        let calls = Arc::new(FastCalls::new(runtime, imports));
        let mut cpus = Vec::with_capacity(CPUS);
        for index in 0..CPUS {
            let slot = Arc::new(Slot {
                state: AtomicU8::new(IDLE),
                exchange: Mutex::new(Box::new(Exchange::Empty)),
            });
            let (shared, processes) = (Arc::clone(&slot), runtime.processes.clone());
            let calls = Arc::clone(&calls);
            let kernel = std::thread::current();
            let worker = std::thread::Builder::new()
                .name(format!("guest-cpu-{index}"))
                .spawn(move || work(&shared, &processes, &calls, &kernel))?;
            cpus.push(Cpu {
                slot,
                worker: Some(worker),
                quantum: None,
                spare: None,
                idle: None,
            });
        }
        Ok(Self {
            cpus,
            next: 0,
            quiet: None,
        })
    }

    /// Advances one hardware thread: takes back a finished batch or starts a new quantum, does
    /// what needs the kernel, and hands out the next batch. `interpreter` receives the registers
    /// meanwhile.
    pub fn turn<F>(
        &mut self,
        runtime: &KernelRuntime,
        interpreter: &mut PpcInterpreter,
        budget: usize,
        mut resolve_syscall: F,
    ) -> Result<Turn, KernelExecutionError>
    where
        F: FnMut(u32, u8) -> Result<u32, NtStatus>,
    {
        let mut busy = false;
        // Finished batches first: their guest threads are held up, while an idle hardware thread
        // mostly finds that nothing has changed.
        for step in 0..CPUS {
            let index = (self.next + step) % CPUS;
            if self.cpus[index].quantum.is_none() {
                continue;
            }
            match self.cpus[index].slot.state.load(Ordering::Acquire) {
                DONE => {
                    let ran = self.take_back(runtime, index, interpreter, &mut resolve_syscall)?;
                    self.next = (index + 1) % CPUS;
                    self.quiet = None;
                    return Ok(Turn::Ran(ran.0, ran.1));
                }
                DEAD => panic!("a guest CPU thread died"),
                _ => busy = true,
            }
        }
        let now = Instant::now();
        for step in 0..CPUS {
            let index = (self.next + step) % CPUS;
            if self.cpus[index].quantum.is_some() {
                continue;
            }
            let signals = runtime.scheduler.signals();
            // With no other hardware thread at work, "nothing to run" must be the truth.
            if busy
                && self.cpus[index]
                    .idle
                    .is_some_and(|(since, seen)| seen == signals && now < since + LOOK_AGAIN)
            {
                continue;
            }
            let begun = self.begin(runtime, index, interpreter, budget, &mut resolve_syscall)?;
            self.cpus[index].idle = begun.is_none().then_some((now, signals));
            if let Some((thread_id, executed)) = begun {
                self.next = (index + 1) % CPUS;
                self.quiet = None;
                return Ok(Turn::Ran(thread_id, executed));
            }
        }
        if !busy {
            self.quiet = None;
            return Ok(Turn::Idle);
        }
        if now.duration_since(*self.quiet.get_or_insert(now)) < KERNEL_SPIN {
            std::hint::spin_loop();
        } else {
            std::thread::park_timeout(REST);
        }
        Ok(Turn::Waiting)
    }

    fn take_back<F>(
        &mut self,
        runtime: &KernelRuntime,
        index: usize,
        interpreter: &mut PpcInterpreter,
        resolve_syscall: &mut F,
    ) -> Result<(ThreadId, usize), KernelExecutionError>
    where
        F: FnMut(u32, u8) -> Result<u32, NtStatus>,
    {
        let cpu = &mut self.cpus[index];
        let mut quantum = cpu.quantum.take().expect("the batch belongs to a quantum");
        let Exchange::Outcome(outcome) = cpu.slot.take() else {
            unreachable!("the slot holds an outcome when it is done");
        };
        cpu.slot.state.store(IDLE, Ordering::Release);
        interpreter.clone_from(&outcome.interpreter);
        cpu.spare = Some(outcome.interpreter);
        let thread_id = quantum.thread_id;
        runtime.scheduler.set_in_flight(thread_id, false);
        if !runtime.scheduler.contains(thread_id) {
            // Another guest thread ended this one meanwhile.
            return Ok((thread_id, outcome.completed));
        }
        let before = quantum.executed;
        if outcome.completed > 0 {
            runtime.note_progress(thread_id);
        }
        if let Some(error) = outcome.error {
            let (done, error) = runtime.finish_batch(
                interpreter,
                thread_id,
                outcome.completed,
                Err(error),
                outcome.fault,
                resolve_syscall,
            );
            quantum.batch_done(done, error);
        } else {
            runtime
                .scheduler
                .save_interpreter_state(thread_id, interpreter)
                .map_err(KernelExecutionError::Kernel)?;
            quantum.batch_done(outcome.completed, None);
        }
        let executed = self.carry_on(runtime, index, quantum, interpreter, resolve_syscall)?;
        Ok((thread_id, executed - before))
    }

    fn begin<F>(
        &mut self,
        runtime: &KernelRuntime,
        index: usize,
        interpreter: &mut PpcInterpreter,
        budget: usize,
        resolve_syscall: &mut F,
    ) -> Result<Option<(ThreadId, usize)>, KernelExecutionError>
    where
        F: FnMut(u32, u8) -> Result<u32, NtStatus>,
    {
        let Some((quantum, ())) = runtime.begin_quantum(
            index as u8,
            interpreter,
            budget,
            super::QUANTUM_DURATION,
            &mut |_| Ok(()),
        )?
        else {
            return Ok(None);
        };
        let thread_id = quantum.thread_id;
        self.carry_on(runtime, index, quantum, interpreter, resolve_syscall)
            .map(|executed| Some((thread_id, executed)))
    }

    /// Runs the quantum up to its next batch of recompiled code, or to its end. Returns the
    /// instructions it has completed so far.
    fn carry_on<F>(
        &mut self,
        runtime: &KernelRuntime,
        index: usize,
        mut quantum: GuestQuantum,
        interpreter: &mut PpcInterpreter,
        resolve_syscall: &mut F,
    ) -> Result<usize, KernelExecutionError>
    where
        F: FnMut(u32, u8) -> Result<u32, NtStatus>,
    {
        let thread_id = quantum.thread_id;
        let mut memory = runtime.thread_memory(thread_id)?;
        while let Some(limit) =
            runtime.advance_quantum(&mut quantum, interpreter, &mut memory, resolve_syscall)
        {
            if interpreter.plain_execution()
                && !memory.trace_physical_cpu_writes
                && let Some(jit) = runtime.recompiler(&memory.flat)
            {
                let mut registers = self.cpus[index].spare.take().unwrap_or_default();
                registers.as_mut().clone_from(interpreter);
                let batch = Batch {
                    interpreter: registers,
                    process_id: memory.process_id,
                    thread_id,
                    jit,
                    limit,
                    stop: runtime.batch_stop(thread_id),
                };
                runtime.scheduler.set_in_flight(thread_id, true);
                let executed = quantum.executed;
                let cpu = &mut self.cpus[index];
                cpu.quantum = Some(quantum);
                cpu.slot.put(Exchange::Batch(batch), READY);
                if let Some(worker) = &cpu.worker {
                    worker.thread().unpark();
                }
                return Ok(executed);
            }
            let (done, error) = runtime.run_plain_batch(
                interpreter,
                &mut memory,
                thread_id,
                limit,
                resolve_syscall,
            );
            quantum.batch_done(done, error);
        }
        let executed = quantum.executed;
        if !runtime.scheduler.contains(thread_id) {
            return match quantum.error {
                Some(error) => Err(error),
                None => Ok(executed),
            };
        }
        runtime.end_quantum(quantum, interpreter)?;
        Ok(executed)
    }

    /// Waits for the batches still running and stores their registers, so that the kernel state
    /// is complete.
    pub fn settle(&mut self, runtime: &KernelRuntime) {
        for cpu in &mut self.cpus {
            let Some(quantum) = cpu.quantum.take() else {
                continue;
            };
            while cpu.slot.state.load(Ordering::Acquire) == READY {
                std::thread::park_timeout(REST);
            }
            if let Exchange::Outcome(outcome) = cpu.slot.take() {
                cpu.slot.state.store(IDLE, Ordering::Release);
                let _ = runtime
                    .scheduler
                    .save_interpreter_state(quantum.thread_id, &outcome.interpreter);
            }
            runtime.scheduler.set_in_flight(quantum.thread_id, false);
        }
    }
}

impl Drop for ParallelCpus {
    fn drop(&mut self) {
        for cpu in &mut self.cpus {
            while cpu.slot.state.load(Ordering::Acquire) == READY {
                std::thread::park_timeout(REST);
            }
            cpu.slot.state.store(STOP, Ordering::Release);
            if let Some(worker) = cpu.worker.take() {
                worker.thread().unpark();
                let _ = worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address_space::MemoryPermissions;
    use crate::kernel::{GuestThread, KernelImportSymbol};
    use crate::memory::GuestAddress;

    #[test]
    fn hardware_threads_share_counters_without_losing_a_step() {
        const ROUNDS: u32 = 20_000;
        const CODE: [u32; 16] = [
            0x3880_1800,          // li r4, 0x1800
            0x38A0_0000 | ROUNDS, // li r5, ROUNDS
            0x7CA9_03A6,          // mtctr r5
            0x7CC0_2028,          // again: lwarx r6, 0, r4
            0x38C6_0001,          // addi r6, r6, 1
            0x7CC0_212D,          // stwcx. r6, 0, r4
            0x4082_FFF4,          // bne again
            0x3860_1900,          // li r3, 0x1900
            0x4800_00E1,          // bl acquire
            0x80C4_0004,          // lwz r6, 4(r4)
            0x38C6_0001,          // addi r6, r6, 1
            0x90C4_0004,          // stw r6, 4(r4)
            0x3860_1900,          // li r3, 0x1900
            0x4800_00D1,          // bl release
            0x4200_FFD4,          // bdnz again
            0x4800_0000,          // b .
        ];
        const END: u32 = 0x103C;
        let runtime = KernelRuntime::new().unwrap();
        runtime.set_cooperative_waits(true);
        let process = runtime.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let access = MemoryPermissions::READ_WRITE_EXECUTE;
        let (start, stubs) = (GuestAddress(0x1000), GuestAddress(0x1100));
        let processes = &runtime.processes;
        processes
            .map_memory(process, start, 0x1000, access)
            .unwrap();
        let bytes = |words: &[u32]| -> Vec<u8> {
            words.iter().flat_map(|word| word.to_be_bytes()).collect()
        };
        processes
            .write_guest_bytes(process, start, &bytes(&CODE))
            .unwrap();
        processes
            .write_guest_bytes(process, stubs, &bytes(&[0x4400_0042; 2]))
            .unwrap();
        let call = |name: &str| {
            let symbol = KernelImportSymbol::Name(name.to_owned());
            let export = runtime.modules.resolve("xboxkrnl.exe", &symbol).unwrap();
            export.syscall_id
        };
        let calls = [
            (0x1100, call("KeAcquireSpinLockAtRaisedIrql")),
            (0x1104, call("KeReleaseSpinLockFromRaisedIrql")),
        ];
        let threads = [70, 71, 72];
        for (cpu, id) in threads.into_iter().enumerate() {
            let stack = 0x30000 + 0x4000 * cpu as u32;
            let thread = GuestThread::new(id, stack, 0x4000, start.0, 0, 8, 1 << cpu).unwrap();
            runtime.create_thread(process, thread).unwrap();
            runtime.scheduler.make_ready(id).unwrap();
        }

        let mut cpus = ParallelCpus::start(&runtime, calls.into_iter()).unwrap();
        let mut interpreter = PpcInterpreter::default();
        let began = Instant::now();
        let done = || {
            let ended = |id: &ThreadId| runtime.scheduler.load_context(*id).unwrap().pc == END;
            threads.iter().all(ended)
        };
        while !done() && began.elapsed() < Duration::from_secs(60) {
            cpus.turn(&runtime, &mut interpreter, 50_000, |pc, _| {
                let found = calls.iter().find(|(stub, _)| *stub == pc);
                Ok(found.expect("a known stub").1)
            })
            .unwrap();
        }
        cpus.settle(&runtime);
        let count = |address| {
            processes
                .read_memory(process, GuestAddress(address))
                .unwrap()
        };
        let expected = ROUNDS * threads.len() as u32;
        assert_eq!((count(0x1800), count(0x1804)), (expected, expected));
        assert_eq!(count(0x1900), 0);
        assert!(runtime.held_spin_locks().is_empty());
    }
}
