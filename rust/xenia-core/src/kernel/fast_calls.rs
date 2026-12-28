//! The kernel calls guest threads make most, done where the guest code runs.
//!
//! Taking a free lock, giving it back, changing the IRQL, reading a TLS slot, signaling an object
//! and a wait that is over at once need nothing but guest memory and a table or two. Going to the kernel thread and back for each of them costs
//! more than the guest code between them. Whatever is not the plain case (a held lock, a bad
//! argument) is left untouched for the kernel, which does the whole call.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::Thread;

use super::{
    CooperativeWaits, FastMap, GuestScheduler, KernelImportSymbol, KernelRuntime, ObjectTable,
    SpinLocks, ThreadId, XENON_TIME_BASE_HZ,
};
use crate::cpu::PpcState;
use crate::guest_arena::FlatMemory;
use crate::kernel_abi::GUEST_KPCR_CURRENT_IRQL_OFFSET;

const DISPATCH_LEVEL: u8 = 2;

#[derive(Clone, Copy, Debug)]
enum Call {
    EnterSection,
    LeaveSection,
    AcquireLock,
    AcquireLockAtDispatch,
    ReleaseLock,
    ReleaseLockAtDispatch,
    RaiseToDispatch,
    LowerIrql,
    TlsGet,
    TryEnterSection,
    Wait,
    SetEvent,
    ReleaseSemaphore,
    ReleaseMutant,
    AddressProtection,
    Frequency,
    ProcessType,
    DisplayGamma,
}

const CALLS: [(&str, Call); 18] = [
    ("RtlEnterCriticalSection", Call::EnterSection),
    ("RtlLeaveCriticalSection", Call::LeaveSection),
    ("KfAcquireSpinLock", Call::AcquireLock),
    ("KeAcquireSpinLockAtRaisedIrql", Call::AcquireLockAtDispatch),
    ("KfReleaseSpinLock", Call::ReleaseLock),
    (
        "KeReleaseSpinLockFromRaisedIrql",
        Call::ReleaseLockAtDispatch,
    ),
    ("KeRaiseIrqlToDpcLevel", Call::RaiseToDispatch),
    ("KfLowerIrql", Call::LowerIrql),
    ("KeTlsGetValue", Call::TlsGet),
    ("RtlTryEnterCriticalSection", Call::TryEnterSection),
    ("NtWaitForSingleObjectEx", Call::Wait),
    ("NtSetEvent", Call::SetEvent),
    ("NtReleaseSemaphore", Call::ReleaseSemaphore),
    ("NtReleaseMutant", Call::ReleaseMutant),
    ("MmQueryAddressProtect", Call::AddressProtection),
    ("KeQueryPerformanceFrequency", Call::Frequency),
    ("KeGetCurrentProcessType", Call::ProcessType),
    ("VdGetCurrentDisplayGamma", Call::DisplayGamma),
];

pub(super) struct FastCalls {
    /// By the address of the title's import stub.
    stubs: FastMap<u32, Call>,
    scheduler: GuestScheduler,
    spin_locks: SpinLocks,
    irqls: Arc<Mutex<FastMap<ThreadId, u8>>>,
    sections: Arc<Mutex<()>>,
    objects: ObjectTable,
    waits: CooperativeWaits,
    protections: Arc<Mutex<HashMap<(u32, u32), u32>>>,
    process_type: Arc<Mutex<u32>>,
    /// The kernel's host thread.
    kernel: Thread,
}

impl FastCalls {
    /// Must be called on the kernel's thread. `stubs`: where the title calls the kernel, with the
    /// call made there.
    pub(super) fn new(runtime: &KernelRuntime, stubs: impl Iterator<Item = (u32, u32)>) -> Self {
        let known: Vec<_> = CALLS
            .iter()
            .filter_map(|(name, call)| {
                let symbol = KernelImportSymbol::Name((*name).to_owned());
                let export = runtime.modules.resolve("xboxkrnl.exe", &symbol).ok()?;
                Some((export.syscall_id, *call))
            })
            .collect();
        Self {
            stubs: stubs
                .filter_map(|(pc, id)| {
                    let (_, call) = known.iter().find(|(known, _)| *known == id)?;
                    Some((pc, *call))
                })
                .collect(),
            scheduler: runtime.scheduler.clone(),
            spin_locks: runtime.spin_locks.clone(),
            irqls: runtime.irql_by_thread.clone(),
            sections: runtime.section_lock.clone(),
            objects: runtime.objects.clone(),
            waits: runtime.cooperative.clone(),
            protections: runtime.physical_allocations.clone(),
            process_type: runtime.process_type.clone(),
            kernel: std::thread::current(),
        }
    }

    /// Does the call made at `pc`, if it can be done here. `state` is then past it.
    pub(super) fn run(
        &self,
        pc: u32,
        state: &mut PpcState,
        flat: &FlatMemory,
        process_id: u32,
        thread_id: ThreadId,
    ) -> bool {
        let Some(call) = self.stubs.get(&pc) else {
            return false;
        };
        let Some(result) = self.call(*call, state, flat, process_id, thread_id) else {
            return false;
        };
        state.gpr[3] = result;
        state.pc = state.lr as u32 & !3;
        true
    }

    fn call(
        &self,
        call: Call,
        state: &PpcState,
        flat: &FlatMemory,
        process_id: u32,
        thread_id: ThreadId,
    ) -> Option<u64> {
        let argument = state.gpr[3] as u32;
        let (second, third) = (state.gpr[4] as u32, state.gpr[5] as u32);
        let kpcr = state.gpr[13] as u32;
        match call {
            Call::EnterSection => self.enter(argument, kpcr, flat),
            Call::TryEnterSection => self.try_enter(argument, kpcr, flat),
            Call::Wait => {
                let alertable = third != 0;
                if alertable || !self.objects.take_signal(argument, thread_id) {
                    return None;
                }
                // This may be a wait that had to be repeated, and its deadline is known.
                self.waits.finish(thread_id);
                Some(0)
            }
            Call::SetEvent => {
                probe(flat, second)?;
                let previous = self.objects.set_event(argument).ok()?;
                self.signaled(flat, second, previous.into())
            }
            Call::ReleaseSemaphore => {
                probe(flat, third)?;
                let previous = self.objects.release_semaphore(argument, second).ok()?;
                self.signaled(flat, third, previous)
            }
            Call::ReleaseMutant => {
                probe(flat, second)?;
                if !self.objects.release_mutant(argument, thread_id).ok()? {
                    return None;
                }
                self.signaled(flat, second, 0)
            }
            Call::AddressProtection => {
                let protections = self.protections.lock().ok()?;
                let found = protections.get(&(process_id, argument)).copied();
                Some(found.unwrap_or(0).into())
            }
            Call::Frequency => Some(XENON_TIME_BASE_HZ),
            Call::ProcessType => Some((*self.process_type.lock().ok()?).into()),
            Call::DisplayGamma => {
                if argument == 0 || second == 0 {
                    return None;
                }
                let written = put(flat, argument, 2) && put(flat, second, 2.2_f32.to_bits());
                written.then_some(0)
            }
            Call::LeaveSection => self.leave(argument, flat),
            Call::AcquireLock => {
                self.acquire(argument, flat, process_id, thread_id)?;
                self.set_irql(thread_id, kpcr, DISPATCH_LEVEL, flat)
            }
            Call::AcquireLockAtDispatch => self.acquire(argument, flat, process_id, thread_id),
            Call::ReleaseLock => {
                let irql = u8::try_from(state.gpr[4]).ok().filter(|irql| *irql <= 31)?;
                self.release(argument, flat, process_id)?;
                self.set_irql(thread_id, kpcr, irql, flat)?;
                Some(0)
            }
            Call::ReleaseLockAtDispatch => self.release(argument, flat, process_id),
            Call::RaiseToDispatch => self.set_irql(thread_id, kpcr, DISPATCH_LEVEL, flat),
            Call::LowerIrql => {
                let irql = u8::try_from(state.gpr[3]).ok().filter(|irql| *irql <= 31)?;
                self.set_irql(thread_id, kpcr, irql, flat)?;
                Some(0)
            }
            Call::TlsGet => self.scheduler.tls_value(thread_id, argument).map(u64::from),
        }
    }

    /// Returns the previous IRQL.
    fn set_irql(&self, thread: ThreadId, kpcr: u32, irql: u8, flat: &FlatMemory) -> Option<u64> {
        let mut irqls = self.irqls.lock().ok()?;
        if !flat.write_loose(
            kpcr.wrapping_add(GUEST_KPCR_CURRENT_IRQL_OFFSET as u32),
            [irql],
        ) {
            return None;
        }
        Some(irqls.insert(thread, irql).unwrap_or(0).into())
    }

    fn acquire(&self, lock: u32, flat: &FlatMemory, process: u32, thread: ThreadId) -> Option<u64> {
        let mut holders = self.spin_locks.holders.lock().ok()?;
        if lock == 0 || word(flat, lock)? != 0 || !put(flat, lock, 1) {
            return None;
        }
        holders.insert((process, lock), thread);
        Some(0)
    }

    fn release(&self, lock: u32, flat: &FlatMemory, process: u32) -> Option<u64> {
        let mut holders = self.spin_locks.holders.lock().ok()?;
        if lock == 0 || !put(flat, lock, 0) {
            return None;
        }
        holders.remove(&(process, lock));
        drop(holders);
        self.unlocked();
        Some(0)
    }

    /// Lets the threads look again that found a lock held.
    fn unlocked(&self) {
        if self
            .spin_locks
            .waits
            .lock_wanted
            .swap(false, Ordering::AcqRel)
        {
            self.scheduler.note_signal();
        }
    }

    /// After an object was signaled: hands out its previous state, for which `probe` found room,
    /// and has the kernel look at the threads that wait.
    fn signaled(&self, flat: &FlatMemory, pointer: u32, previous: u32) -> Option<u64> {
        if pointer != 0 {
            put(flat, pointer, previous);
        }
        self.scheduler.note_signal();
        self.kernel.unpark();
        Some(0)
    }

    fn try_enter(&self, section: u32, kpcr: u32, flat: &FlatMemory) -> Option<u64> {
        let thread = word(flat, kpcr.wrapping_add(0x100))?;
        let guard = self.sections.lock().ok()?;
        let (_, recursion, owner) = section_words(flat, section)?;
        if thread != 0 && owner != 0 && owner != thread && recursion > 0 {
            return Some(0);
        }
        drop(guard);
        self.enter(section, kpcr, flat).map(|_| 1)
    }

    fn enter(&self, section: u32, kpcr: u32, flat: &FlatMemory) -> Option<u64> {
        let thread = word(flat, kpcr.wrapping_add(0x100))?;
        let _guard = self.sections.lock().ok()?;
        let (count, recursion, owner) = section_words(flat, section)?;
        let recursion = match owner {
            _ if thread == 0 => return None,
            0 if count == u32::MAX && recursion == 0 => 1,
            owner if owner == thread && recursion > 0 => recursion.checked_add(1)?,
            _ => return None,
        };
        put_section(flat, section, count.wrapping_add(1), recursion, thread)
    }

    /// Whoever holds the section: see the kernel's own `RtlLeaveCriticalSection`.
    fn leave(&self, section: u32, flat: &FlatMemory) -> Option<u64> {
        let guard = self.sections.lock().ok()?;
        let (count, recursion, owner) = section_words(flat, section)?;
        if recursion == 0 || count as i32 <= -1 {
            return None;
        }
        let owner = if recursion == 1 { 0 } else { owner };
        put_section(flat, section, count.wrapping_sub(1), recursion - 1, owner)?;
        drop(guard);
        self.unlocked();
        Some(0)
    }
}

fn word(flat: &FlatMemory, address: u32) -> Option<u32> {
    flat.read_loose(address).map(u32::from_be_bytes)
}

fn put(flat: &FlatMemory, address: u32, value: u32) -> bool {
    flat.write_loose(address, value.to_be_bytes())
}

/// Whether a result can be stored at `pointer`, which may also be null.
fn probe(flat: &FlatMemory, pointer: u32) -> Option<()> {
    (pointer == 0 || put(flat, pointer, word(flat, pointer)?)).then_some(())
}

/// Lock count, recursion count and owner of an initialized critical section.
fn section_words(flat: &FlatMemory, section: u32) -> Option<(u32, u32, u32)> {
    if section == 0 || section & 3 != 0 {
        return None;
    }
    let bytes = flat
        .read_loose::<0x1C>(section)
        .filter(|bytes| bytes[0] == 1)?;
    let word =
        |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    Some((word(0x10), word(0x14), word(0x18)))
}

fn put_section(
    flat: &FlatMemory,
    section: u32,
    count: u32,
    recursion: u32,
    owner: u32,
) -> Option<u64> {
    let mut bytes = [0; 12];
    bytes[..4].copy_from_slice(&count.to_be_bytes());
    bytes[4..8].copy_from_slice(&recursion.to_be_bytes());
    bytes[8..].copy_from_slice(&owner.to_be_bytes());
    flat.write_loose(section + 0x10, bytes).then_some(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address_space::MemoryPermissions;
    use crate::memory::GuestAddress;

    /// Each call here and, from the same state, in the kernel: results, objects and memory agree.
    /// Whatever is left to the kernel must not have changed anything.
    #[test]
    fn calls_answer_as_the_kernel_does() {
        const THREAD: ThreadId = 7;
        const OUT: u32 = 0x1800;
        let machine = || {
            let runtime = KernelRuntime::new().unwrap();
            runtime.set_cooperative_waits(true);
            let process = runtime.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
            let access = MemoryPermissions::READ_WRITE;
            runtime
                .processes
                .map_memory(process, GuestAddress(0x1000), 0x1000, access)
                .unwrap();
            let objects = &runtime.objects;
            let handles = [
                objects.create_event(false, true, None).unwrap(),
                objects.create_event(true, false, None).unwrap(),
                objects.create_semaphore(1, 2, None).unwrap(),
                objects.create_mutant(Some(THREAD), None).unwrap(),
                objects.create_mutant(Some(THREAD + 1), None).unwrap(),
                objects.create_mutant(None, None).unwrap(),
                0xDEAD_0001,
            ];
            (runtime, process, handles)
        };
        let (runtime, process, handles) = machine();
        let (other, _, same) = machine();
        assert_eq!(handles, same);
        let calls = FastCalls::new(&runtime, std::iter::empty());
        let mut done = 0;
        let named = |wanted: &str| CALLS.iter().find(|(name, _)| *name == wanted).unwrap().1;
        for name in [
            "NtWaitForSingleObjectEx",
            "NtSetEvent",
            "NtReleaseSemaphore",
            "NtReleaseMutant",
            "NtWaitForSingleObjectEx",
            "NtWaitForSingleObjectEx",
            "NtReleaseSemaphore",
            "NtReleaseMutant",
            "MmQueryAddressProtect",
            "KeQueryPerformanceFrequency",
            "KeGetCurrentProcessType",
        ] {
            for handle in handles {
                let arguments = match name {
                    "NtWaitForSingleObjectEx" => [handle, 1, 0, 0],
                    "NtReleaseSemaphore" => [handle, 1, OUT, 0],
                    _ => [handle, OUT, 0, 0],
                };
                let arguments = arguments.map(u64::from);
                let mut state = PpcState::default();
                state.gpr[3..7].copy_from_slice(&arguments);
                let states = |runtime: &KernelRuntime| {
                    handles.map(|handle| runtime.objects.signal_state(handle).ok())
                };
                let before = states(&runtime);
                let space = runtime.processes.flat_memory(process).unwrap();
                let fast = calls.call(named(name), &state, &space, process, THREAD);
                let symbol = KernelImportSymbol::Name(name.to_owned());
                let export = other.modules.resolve("xboxkrnl.exe", &symbol).unwrap();
                let context = crate::kernel::KernelCallContext {
                    process_id: process,
                    thread_id: THREAD,
                };
                let slow = other.exports.dispatch_syscall_with_context(
                    context,
                    export.syscall_id,
                    &arguments,
                );
                let _ = other.cooperative.take_retry(THREAD);
                let place = format!("{name} {handle:08X}");
                if let Some(result) = fast {
                    done += 1;
                    assert_eq!(Ok(result), slow, "{place}");
                    let out = |runtime: &KernelRuntime| {
                        let processes = &runtime.processes;
                        processes.read_memory(process, GuestAddress(OUT)).unwrap()
                    };
                    if state.gpr[4] as u32 == OUT || state.gpr[5] as u32 == OUT {
                        assert_eq!(out(&runtime), out(&other), "{place}");
                    }
                } else {
                    assert_eq!(states(&runtime), before, "{place}");
                }
                assert_eq!(states(&runtime), states(&other), "{place}");
            }
        }
        assert!(done > 30, "{done}");
    }

    /// The kernel looks at an object and then takes its signal; no other thread may take it in
    /// between.
    #[test]
    fn a_signal_is_taken_once() {
        const ROUNDS: usize = 200_000;
        let objects = ObjectTable::new();
        let semaphore = objects.create_semaphore(0, 1, None).unwrap();
        let taken = std::sync::atomic::AtomicUsize::new(0);
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    if objects.take_signal(semaphore, 1) {
                        taken.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
            scope.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    let result = objects.wait_one(semaphore, 2, Some(std::time::Duration::ZERO));
                    if result.unwrap() != crate::kernel::WaitResult::Timeout {
                        taken.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
            for round in 0..ROUNDS {
                if objects.release_semaphore(semaphore, 1).is_err() {
                    break;
                }
                let began = std::time::Instant::now();
                while taken.load(Ordering::Relaxed) <= round && began.elapsed().as_secs() < 5 {
                    std::hint::spin_loop();
                }
            }
            done.store(true, Ordering::Release);
        });
        assert_eq!(taken.into_inner(), ROUNDS);
        assert_eq!(objects.signal_state(semaphore), Ok(0));
    }
}
