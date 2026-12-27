//! The kernel calls guest threads make most, done where the guest code runs.
//!
//! Taking a free lock, giving it back, changing the IRQL and reading a TLS slot need nothing but
//! guest memory and a table or two. Going to the kernel thread and back for each of them costs
//! more than the guest code between them. Whatever is not the plain case (a held lock, a bad
//! argument) is left untouched for the kernel, which does the whole call.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use super::{FastMap, GuestScheduler, KernelImportSymbol, KernelRuntime, SpinLocks, ThreadId};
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
}

const CALLS: [(&str, Call); 9] = [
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
];

pub(super) struct FastCalls {
    /// By the address of the title's import stub.
    stubs: FastMap<u32, Call>,
    scheduler: GuestScheduler,
    spin_locks: SpinLocks,
    irqls: Arc<Mutex<FastMap<ThreadId, u8>>>,
    sections: Arc<Mutex<()>>,
}

impl FastCalls {
    /// `stubs`: where the title calls the kernel, with the call made there.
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
        let kpcr = state.gpr[13] as u32;
        match call {
            Call::EnterSection => self.enter(argument, kpcr, flat),
            Call::LeaveSection => self.leave(argument, kpcr, flat),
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

    fn leave(&self, section: u32, kpcr: u32, flat: &FlatMemory) -> Option<u64> {
        let thread = word(flat, kpcr.wrapping_add(0x100))?;
        let guard = self.sections.lock().ok()?;
        let (count, recursion, owner) = section_words(flat, section)?;
        if thread == 0 || owner != thread || recursion == 0 || count as i32 <= -1 {
            return None;
        }
        let owner = if recursion == 1 { 0 } else { thread };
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
