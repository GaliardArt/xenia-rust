//! Xbox 360 kernel runtime primitives.
//!
//! This module models guest-visible dispatcher objects, kernel export dispatch,
//! and bounded PPC thread quanta. The emulator's outer CPU loop still owns quantum
//! cadence, import resolution and hardware exception entry/return.

use crate::address_space::{AddressSpaceError, GuestAddressSpace, MemoryPermissions};
use crate::cpu::{
    PPC_MSR_FP, PPC_MSR_VP, PpcError, PpcException, PpcInterpreter, PpcMemoryAccess, PpcState,
};
use crate::gpu::GuestGpuState;
use crate::kernel_abi::{
    GUEST_KTHREAD_SIZE, GUEST_KWAIT_BLOCK_SIZE, GuestApc, GuestDispatcherHeader, GuestDpc,
    GuestKMutant, GuestKSemaphore, GuestKThread, GuestKThreadState, GuestKTimer, GuestKWaitBlock,
    GuestKpcr, GuestListEntry, GuestObjectHeader, GuestObjectType, KernelAbiError,
};
use crate::kernel_exports::{KernelExportKind, XAM_EXPORTS, XBOXKRNL_EXPORTS};
use crate::loader::{XexLoadError, XexLoadedImage, XexResolvedImport, load_xex2_image};
use crate::memory::{GuestAddress, GuestMemoryAccess};
use crate::vfs::GuestVfs;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub type Handle = u32;
pub type ThreadId = u32;
pub type NtStatus = i32;

const KERNEL_TLS_SLOT_COUNT: u32 = 1024;
// ABI sizes are taken from Canary X_OBJECT_TYPE (0x1C) and
// XboxkrnlModule::kExLoaded{CommandLine,ImageName}Size.
const X_OBJECT_TYPE_SIZE: usize = 0x1C;
const EX_LOADED_COMMAND_LINE_SIZE: usize = 1024;
const EX_LOADED_IMAGE_NAME_SIZE: usize = 256;
const EX_THREAD_OBJECT_TYPE_ORDINAL: u16 = 0x001B;
const EX_LOADED_COMMAND_LINE_ORDINAL: u16 = 0x01AE;
const EX_LOADED_IMAGE_NAME_ORDINAL: u16 = 0x01AF;
// Canary KernelVersion is four consecutive big-endian u16 fields.
const XBOX_KRNL_VERSION_ORDINAL: u16 = 0x0158;
const KE_DEBUG_MONITOR_DATA_ORDINAL: u16 = 0x0059;
const KE_TIME_STAMP_BUNDLE_ORDINAL: u16 = 0x00AD;
const XBOX_HARDWARE_INFO_ORDINAL: u16 = 0x0156;
const XEX_EXECUTABLE_MODULE_HANDLE_ORDINAL: u16 = 0x0193;
const VD_GLOBAL_DEVICE_ORDINAL: u16 = 0x01BE;
const VD_GLOBAL_XAM_DEVICE_ORDINAL: u16 = 0x01BF;
const VD_GPU_CLOCK_IN_MHZ_ORDINAL: u16 = 0x01C0;
const VD_HSIO_CALIBRATION_LOCK_ORDINAL: u16 = 0x01C1;
const KE_CERT_MONITOR_DATA_ORDINAL: u16 = 0x0266;
const XBOX_KRNL_VERSION_BYTES: [u8; 8] = [0, 2, 0, 0, 0x07, 0x60, 0, 0]; // 2.0.1888.0

const XMA_REGISTER_BASE: GuestAddress = GuestAddress(0x7FEA_0000);
const XMA_REGISTER_SIZE: usize = 0x1_0000;
const KE_TIMESTAMP_BUNDLE_ADDRESS: GuestAddress = GuestAddress(0x8024_0EE0);
const KE_TIMESTAMP_BUNDLE_SIZE: usize = 0x18;
/// Xenon time-base frequency (mftb), independent of the kernel tick frequency.
const XENON_TIME_BASE_HZ: u64 = 50_000_000;
#[cfg(target_os = "linux")]
const DEFAULT_GUEST_TICK_FREQUENCY: u64 = 1_000_000_000;
#[cfg(windows)]
const DEFAULT_GUEST_TICK_FREQUENCY: u64 = 10_000_000;
#[cfg(not(any(target_os = "linux", windows)))]
const DEFAULT_GUEST_TICK_FREQUENCY: u64 = 10_000_000;

pub const STATUS_SUCCESS: NtStatus = 0;
pub const STATUS_PENDING: NtStatus = 0x0000_0103;
pub const STATUS_TIMEOUT: NtStatus = 0x0000_0102;
pub const STATUS_USER_APC: NtStatus = 0x0000_00C0;
pub const STATUS_KERNEL_APC: NtStatus = 0x0000_0100;
pub const STATUS_THREAD_IS_TERMINATING: NtStatus = 0xC000_004Bu32 as i32;
pub const STATUS_ABANDONED_WAIT_0: NtStatus = 0x0000_0080;
pub const STATUS_INVALID_HANDLE: NtStatus = 0xC000_0008u32 as i32;
pub const STATUS_INVALID_PARAMETER: NtStatus = 0xC000_000Du32 as i32;
pub const STATUS_TOO_MANY_POSTS: NtStatus = 0xC000_0047u32 as i32;
pub const STATUS_MUTANT_NOT_OWNED: NtStatus = 0xC000_0046u32 as i32;
pub const STATUS_OBJECT_TYPE_MISMATCH: NtStatus = 0xC000_0024u32 as i32;
pub const STATUS_NOT_SUPPORTED: NtStatus = 0xC000_00BBu32 as i32;
pub const STATUS_NO_MEMORY: NtStatus = 0xC000_0017u32 as i32;
pub const STATUS_ACCESS_DENIED: NtStatus = 0xC000_0022u32 as i32;
pub const STATUS_MEMORY_NOT_ALLOCATED: NtStatus = 0xC000_00A0u32 as i32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KernelError {
    InvalidHandle,
    InvalidParameter,
    SemaphoreLimitExceeded,
    ObjectTypeMismatch,
    HandleSpaceExhausted,
    DuplicateExport,
    DuplicateSyscall,
    DuplicateModule,
    ModuleNotFound,
    ExportNotFound,
    AddressSpace(AddressSpaceError),
    Abi(KernelAbiError),
    ThreadCreationFailed,
}

impl fmt::Display for KernelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl From<KernelAbiError> for KernelError {
    fn from(value: KernelAbiError) -> Self {
        Self::Abi(value)
    }
}

impl std::error::Error for KernelError {}

/// Failure while executing one guest PPC instruction through the kernel runtime.
#[derive(Debug)]
pub enum KernelExecutionError {
    Kernel(KernelError),
    Cpu(PpcError),
    Status(NtStatus),
}

impl fmt::Display for KernelExecutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaitResult {
    Signaled(usize),
    Abandoned(usize),
    Timeout,
    KernelApc,
    UserApc,
    Terminated,
}

#[derive(Clone, Debug)]
enum DispatcherObject {
    Event {
        manual_reset: bool,
        signaled: bool,
        priority_increment: u8,
    },
    Semaphore {
        count: u32,
        maximum: u32,
    },
    Mutant {
        owner: Option<ThreadId>,
        recursion: u32,
        abandoned: bool,
    },
    Timer {
        manual_reset: bool,
        signaled: bool,
        due_at: Option<Instant>,
        period: Option<Duration>,
        dpc_address: Option<u32>,
        guest_timer_address: Option<u32>,
        process_id: Option<u32>,
    },
    Thread {
        terminated: bool,
    },
}

impl DispatcherObject {
    fn is_abandoned(&self) -> bool {
        matches!(
            self,
            Self::Mutant {
                abandoned: true,
                ..
            }
        )
    }

    fn is_signaled(&self, thread: ThreadId) -> bool {
        match self {
            Self::Event { signaled, .. } | Self::Timer { signaled, .. } => *signaled,
            Self::Semaphore { count, .. } => *count != 0,
            Self::Mutant { owner, .. } => owner.is_none() || *owner == Some(thread),
            Self::Thread { terminated } => *terminated,
        }
    }

    fn consume_signal(&mut self, thread: ThreadId) {
        match self {
            Self::Event {
                manual_reset: false,
                signaled,
                ..
            } => *signaled = false,
            Self::Timer {
                manual_reset: false,
                signaled,
                ..
            } => *signaled = false,
            Self::Semaphore { count, .. } => *count -= 1,
            Self::Mutant {
                owner,
                recursion,
                abandoned,
            } => {
                if *owner == Some(thread) {
                    *recursion = recursion.saturating_add(1);
                } else {
                    *owner = Some(thread);
                    *recursion = 1;
                    *abandoned = false;
                }
            }
            _ => {}
        }
    }
}

fn refresh_timer_state(object: &mut DispatcherObject, now: Instant) -> Option<(u32, u32, u32)> {
    if let DispatcherObject::Timer {
        signaled,
        due_at,
        period,
        dpc_address,
        guest_timer_address,
        process_id,
        ..
    } = object
    {
        if due_at.is_some_and(|due| now >= due) {
            *signaled = true;
            let expired_dpc = dpc_address
                .zip(*guest_timer_address)
                .zip(*process_id)
                .map(|((dpc, timer), process)| (process, dpc, timer));
            if let Some(period) = period {
                let intervals = now
                    .saturating_duration_since(due_at.expect("expired timer has a deadline"))
                    .as_nanos()
                    .checked_div(period.as_nanos())
                    .unwrap_or(0)
                    .saturating_add(1);
                let next_due = u32::try_from(intervals)
                    .ok()
                    .and_then(|count| {
                        due_at
                            .expect("expired timer has a deadline")
                            .checked_add(*period * count)
                    })
                    .filter(|deadline| *deadline > now)
                    .or_else(|| now.checked_add(*period));
                *due_at = next_due;
            } else {
                *due_at = None;
            }
            return expired_dpc;
        }
    }
    None
}

#[derive(Clone, Debug)]
struct HandleEntry {
    generation: u16,
    object: Arc<Mutex<DispatcherObject>>,
}

#[derive(Default)]
struct KernelInner {
    slots: Vec<Option<HandleEntry>>,
    generations: Vec<u16>,
    names: HashMap<String, Handle>,
    expired_timer_dpcs: VecDeque<(u32, u32, u32)>,
}

/// Thread-safe object table and wait dispatcher. Handles include a generation
/// counter so a closed handle cannot accidentally resolve to a later object.
#[derive(Clone, Default)]
pub struct ObjectTable {
    inner: Arc<(Mutex<KernelInner>, Condvar)>,
    /// Timers that exist; `poll_timers` has nothing to do while it is zero.
    timers: Arc<AtomicUsize>,
}

impl ObjectTable {
    pub fn new() -> Self {
        Self::default()
    }

    fn insert(&self, object: DispatcherObject, name: Option<&str>) -> Result<Handle, KernelError> {
        let (lock, changed) = &*self.inner;
        let mut inner = lock.lock().expect("kernel object table poisoned");
        if let Some(name) = name {
            if name.is_empty() {
                return Err(KernelError::InvalidParameter);
            }
            let normalized_name = name.to_ascii_lowercase();
            if inner.names.contains_key(&normalized_name) {
                return Err(KernelError::InvalidParameter);
            }
        }
        let index = inner
            .slots
            .iter()
            .position(Option::is_none)
            .unwrap_or(inner.slots.len());
        if index >= u16::MAX as usize {
            return Err(KernelError::HandleSpaceExhausted);
        }
        if index == inner.slots.len() {
            inner.slots.push(None);
            inner.generations.push(1);
        }
        let generation = inner.generations[index].max(1);
        let handle = ((generation as u32) << 16) | (index as u32 + 1);
        inner.slots[index] = Some(HandleEntry {
            generation,
            object: Arc::new(Mutex::new(object)),
        });
        if let Some(name) = name {
            inner.names.insert(name.to_ascii_lowercase(), handle);
        }
        changed.notify_all();
        Ok(handle)
    }

    fn object(&self, handle: Handle) -> Result<Arc<Mutex<DispatcherObject>>, KernelError> {
        let index = (handle & 0xFFFF)
            .checked_sub(1)
            .ok_or(KernelError::InvalidHandle)? as usize;
        let generation = (handle >> 16) as u16;
        let inner = self.inner.0.lock().expect("kernel object table poisoned");
        let entry = inner
            .slots
            .get(index)
            .and_then(Option::as_ref)
            .ok_or(KernelError::InvalidHandle)?;
        if entry.generation != generation {
            return Err(KernelError::InvalidHandle);
        }
        Ok(Arc::clone(&entry.object))
    }

    pub fn create_event(
        &self,
        manual_reset: bool,
        initial_state: bool,
        name: Option<&str>,
    ) -> Result<Handle, KernelError> {
        self.insert(
            DispatcherObject::Event {
                manual_reset,
                signaled: initial_state,
                priority_increment: 0,
            },
            name,
        )
    }

    pub fn create_semaphore(
        &self,
        initial: u32,
        maximum: u32,
        name: Option<&str>,
    ) -> Result<Handle, KernelError> {
        if maximum == 0 || initial > maximum {
            return Err(KernelError::InvalidParameter);
        }
        self.insert(
            DispatcherObject::Semaphore {
                count: initial,
                maximum,
            },
            name,
        )
    }

    pub fn create_mutant(
        &self,
        initial_owner: Option<ThreadId>,
        name: Option<&str>,
    ) -> Result<Handle, KernelError> {
        self.insert(
            DispatcherObject::Mutant {
                owner: initial_owner,
                recursion: u32::from(initial_owner.is_some()),
                abandoned: false,
            },
            name,
        )
    }

    pub fn create_timer(
        &self,
        manual_reset: bool,
        name: Option<&str>,
    ) -> Result<Handle, KernelError> {
        let handle = self.insert(
            DispatcherObject::Timer {
                manual_reset,
                signaled: false,
                due_at: None,
                period: None,
                dpc_address: None,
                guest_timer_address: None,
                process_id: None,
            },
            name,
        )?;
        self.timers.fetch_add(1, Ordering::AcqRel);
        Ok(handle)
    }

    pub fn create_thread_object(
        &self,
        initially_terminated: bool,
        name: Option<&str>,
    ) -> Result<Handle, KernelError> {
        self.insert(
            DispatcherObject::Thread {
                terminated: initially_terminated,
            },
            name,
        )
    }

    pub fn terminate_thread_object(&self, handle: Handle) -> Result<(), KernelError> {
        let object = self.object(handle)?;
        let mut object = object.lock().expect("dispatcher object poisoned");
        match &mut *object {
            DispatcherObject::Thread { terminated } => *terminated = true,
            _ => return Err(KernelError::ObjectTypeMismatch),
        }
        drop(object);
        self.inner.1.notify_all();
        Ok(())
    }

    pub fn lookup_name(&self, name: &str) -> Option<Handle> {
        self.inner
            .0
            .lock()
            .ok()?
            .names
            .get(&name.to_ascii_lowercase())
            .copied()
    }

    pub fn close(&self, handle: Handle) -> Result<(), KernelError> {
        let (lock, changed) = &*self.inner;
        let mut inner = lock.lock().expect("kernel object table poisoned");
        let index = (handle & 0xFFFF)
            .checked_sub(1)
            .ok_or(KernelError::InvalidHandle)? as usize;
        let generation = (handle >> 16) as u16;
        let entry = inner
            .slots
            .get_mut(index)
            .and_then(Option::take)
            .ok_or(KernelError::InvalidHandle)?;
        if entry.generation != generation {
            inner.slots[index] = Some(entry);
            return Err(KernelError::InvalidHandle);
        }
        if matches!(
            &*entry.object.lock().expect("dispatcher object poisoned"),
            DispatcherObject::Timer { .. }
        ) {
            let mut count = self.timers.load(Ordering::Acquire);
            while count > 0 {
                match self.timers.compare_exchange(
                    count,
                    count - 1,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break,
                    Err(current) => count = current,
                }
            }
        }
        inner.names.retain(|_, value| *value != handle);
        inner.generations[index] = generation.wrapping_add(1).max(1);
        changed.notify_all();
        Ok(())
    }

    pub fn set_event(&self, handle: Handle) -> Result<bool, KernelError> {
        self.set_event_with_priority(handle, 0)
    }

    pub fn set_event_with_priority(
        &self,
        handle: Handle,
        priority_increment: u8,
    ) -> Result<bool, KernelError> {
        let object = self.object(handle)?;
        let mut object = object.lock().expect("dispatcher object poisoned");
        let previous = match &mut *object {
            DispatcherObject::Event {
                signaled,
                priority_increment: stored_increment,
                ..
            } => {
                let previous = *signaled;
                *signaled = true;
                *stored_increment = priority_increment;
                previous
            }
            DispatcherObject::Timer { signaled, .. } => {
                let previous = *signaled;
                *signaled = true;
                previous
            }
            _ => return Err(KernelError::ObjectTypeMismatch),
        };
        drop(object);
        self.inner.1.notify_all();
        Ok(previous)
    }

    pub fn event_priority_increment(&self, handle: Handle) -> Result<u8, KernelError> {
        let object = self.object(handle)?;
        let object = object.lock().expect("dispatcher object poisoned");
        match &*object {
            DispatcherObject::Event {
                priority_increment, ..
            } => Ok(*priority_increment),
            DispatcherObject::Timer { .. } => Ok(0),
            _ => Err(KernelError::ObjectTypeMismatch),
        }
    }

    pub fn reset_event(&self, handle: Handle) -> Result<bool, KernelError> {
        let object = self.object(handle)?;
        let mut object = object.lock().expect("dispatcher object poisoned");
        match &mut *object {
            DispatcherObject::Event { signaled, .. } | DispatcherObject::Timer { signaled, .. } => {
                let previous = *signaled;
                *signaled = false;
                Ok(previous)
            }
            _ => Err(KernelError::ObjectTypeMismatch),
        }
    }

    pub fn signal_state(&self, handle: Handle) -> Result<i32, KernelError> {
        let object = self.object(handle)?;
        let mut object = object.lock().expect("dispatcher object poisoned");
        let expired_dpc = refresh_timer_state(&mut object, Instant::now());
        let state = match &*object {
            DispatcherObject::Event { signaled, .. } | DispatcherObject::Timer { signaled, .. } => {
                i32::from(*signaled)
            }
            DispatcherObject::Semaphore { count, .. } => *count as i32,
            DispatcherObject::Mutant { owner, .. } => i32::from(owner.is_none()),
            DispatcherObject::Thread { terminated } => i32::from(*terminated),
        };
        drop(object);
        if let Some(expired_dpc) = expired_dpc {
            self.inner
                .0
                .lock()
                .expect("kernel object table poisoned")
                .expired_timer_dpcs
                .push_back(expired_dpc);
        }
        Ok(state)
    }

    pub fn release_semaphore(&self, handle: Handle, adjustment: u32) -> Result<u32, KernelError> {
        if adjustment == 0 {
            return Err(KernelError::InvalidParameter);
        }
        let object = self.object(handle)?;
        let mut object = object.lock().expect("dispatcher object poisoned");
        let previous = match &mut *object {
            DispatcherObject::Semaphore { count, maximum } => {
                let next = count
                    .checked_add(adjustment)
                    .ok_or(KernelError::InvalidParameter)?;
                if next > *maximum {
                    return Err(KernelError::SemaphoreLimitExceeded);
                }
                let old = *count;
                *count = next;
                old
            }
            _ => return Err(KernelError::ObjectTypeMismatch),
        };
        drop(object);
        self.inner.1.notify_all();
        Ok(previous)
    }

    pub fn mutant_state(&self, handle: Handle) -> Result<(Option<ThreadId>, bool), KernelError> {
        let object = self.object(handle)?;
        let object = object.lock().expect("dispatcher object poisoned");
        match &*object {
            DispatcherObject::Mutant {
                owner, abandoned, ..
            } => Ok((*owner, *abandoned)),
            _ => Err(KernelError::ObjectTypeMismatch),
        }
    }

    pub fn release_mutant(&self, handle: Handle, thread: ThreadId) -> Result<bool, KernelError> {
        let object = self.object(handle)?;
        let mut object = object.lock().expect("dispatcher object poisoned");
        match &mut *object {
            DispatcherObject::Mutant {
                owner, recursion, ..
            } if *owner == Some(thread) => {
                *recursion = recursion.saturating_sub(1);
                if *recursion == 0 {
                    *owner = None;
                    drop(object);
                    self.inner.1.notify_all();
                }
                Ok(true)
            }
            DispatcherObject::Mutant { .. } => Ok(false),
            _ => Err(KernelError::ObjectTypeMismatch),
        }
    }

    /// Releases every mutant owned by a terminating thread and marks it abandoned.
    /// Waiting threads are notified so the next waiter can acquire the mutant.
    pub fn abandon_mutants_owned_by(&self, thread: ThreadId) -> usize {
        let (lock, changed) = &*self.inner;
        let inner = lock.lock().expect("kernel object table poisoned");
        let mut abandoned_count = 0;
        for entry in inner.slots.iter().flatten() {
            let mut object = entry.object.lock().expect("dispatcher object poisoned");
            if let DispatcherObject::Mutant {
                owner,
                recursion,
                abandoned,
            } = &mut *object
            {
                if *owner == Some(thread) {
                    *owner = None;
                    *recursion = 0;
                    *abandoned = true;
                    abandoned_count += 1;
                }
            }
        }
        if abandoned_count != 0 {
            changed.notify_all();
        }
        abandoned_count
    }

    pub fn timer_armed(&self, handle: Handle) -> Result<bool, KernelError> {
        let object = self.object(handle)?;
        let mut object = object.lock().expect("dispatcher object poisoned");
        let expired_dpc = refresh_timer_state(&mut object, Instant::now());
        let armed = match &*object {
            DispatcherObject::Timer { due_at, .. } => Ok(due_at.is_some()),
            _ => Err(KernelError::ObjectTypeMismatch),
        };
        drop(object);
        if let Some(expired_dpc) = expired_dpc {
            self.inner
                .0
                .lock()
                .expect("kernel object table poisoned")
                .expired_timer_dpcs
                .push_back(expired_dpc);
        }
        armed
    }

    pub fn cancel_timer(&self, handle: Handle) -> Result<bool, KernelError> {
        let object = self.object(handle)?;
        let mut object = object.lock().expect("dispatcher object poisoned");
        let expired_dpc = refresh_timer_state(&mut object, Instant::now());
        let armed = match &mut *object {
            DispatcherObject::Timer {
                due_at,
                period,
                dpc_address,
                guest_timer_address,
                process_id,
                ..
            } => {
                let armed = due_at.take().is_some();
                *period = None;
                *dpc_address = None;
                *guest_timer_address = None;
                *process_id = None;
                armed
            }
            _ => return Err(KernelError::ObjectTypeMismatch),
        };
        drop(object);
        if let Some(expired_dpc) = expired_dpc {
            self.inner
                .0
                .lock()
                .expect("kernel object table poisoned")
                .expired_timer_dpcs
                .push_back(expired_dpc);
        }
        if armed {
            self.inner.1.notify_all();
        }
        Ok(armed)
    }

    pub fn arm_timer(
        &self,
        handle: Handle,
        due_after: Duration,
        period: Option<Duration>,
    ) -> Result<(), KernelError> {
        self.arm_timer_with_dpc(handle, due_after, period, None, None, None)
    }

    pub fn arm_timer_with_dpc(
        &self,
        handle: Handle,
        due_after: Duration,
        period: Option<Duration>,
        dpc_address: Option<u32>,
        guest_timer_address: Option<u32>,
        process_id: Option<u32>,
    ) -> Result<(), KernelError> {
        if dpc_address.is_some() != guest_timer_address.is_some()
            || dpc_address.is_some() != process_id.is_some()
        {
            return Err(KernelError::InvalidParameter);
        }
        let object = self.object(handle)?;
        let mut object = object.lock().expect("dispatcher object poisoned");
        match &mut *object {
            DispatcherObject::Timer {
                signaled,
                due_at,
                period: timer_period,
                dpc_address: timer_dpc,
                guest_timer_address: timer_guest_address,
                process_id: timer_process_id,
                ..
            } => {
                // Validate the deadline before mutating an existing timer.
                // An overflowing due time must leave the old arm intact.
                let deadline = Instant::now()
                    .checked_add(due_after)
                    .ok_or(KernelError::InvalidParameter)?;
                *signaled = false;
                *due_at = Some(deadline);
                *timer_period = period.filter(|p| !p.is_zero());
                *timer_dpc = dpc_address;
                *timer_guest_address = guest_timer_address;
                *timer_process_id = process_id;
            }
            _ => return Err(KernelError::ObjectTypeMismatch),
        }
        drop(object);
        self.inner.1.notify_all();
        Ok(())
    }

    pub fn poll_timers(&self) {
        if self.timers.load(Ordering::Acquire) == 0 {
            return;
        }
        let mut inner = self.inner.0.lock().expect("kernel object table poisoned");
        let objects = inner
            .slots
            .iter()
            .flatten()
            .map(|entry| Arc::clone(&entry.object))
            .collect::<Vec<_>>();
        let now = Instant::now();
        let mut expired = Vec::new();
        for object in objects {
            let mut state = object.lock().expect("dispatcher object poisoned");
            if let Some(dpc) = refresh_timer_state(&mut state, now) {
                expired.push(dpc);
            }
        }
        inner.expired_timer_dpcs.extend(expired);
    }

    pub fn take_expired_timer_dpcs(&self) -> Vec<(u32, u32, u32)> {
        self.inner
            .0
            .lock()
            .expect("kernel object table poisoned")
            .expired_timer_dpcs
            .drain(..)
            .collect()
    }

    /// Waits for one object. A zero timeout polls; None waits indefinitely.
    pub fn wait_one(
        &self,
        handle: Handle,
        thread: ThreadId,
        timeout: Option<Duration>,
    ) -> Result<WaitResult, KernelError> {
        self.wait_one_interruptible(handle, thread, timeout, || false)
    }

    pub fn wait_one_interruptible<F>(
        &self,
        handle: Handle,
        thread: ThreadId,
        timeout: Option<Duration>,
        interrupted: F,
    ) -> Result<WaitResult, KernelError>
    where
        F: FnMut() -> bool,
    {
        self.wait_many_interruptible(&[handle], thread, false, timeout, interrupted)
    }

    /// Waits for any or all objects. Wait-all consumes signals only after every
    /// object is ready, avoiding partial consumption on timeout.
    pub fn wait_many(
        &self,
        handles: &[Handle],
        thread: ThreadId,
        wait_all: bool,
        timeout: Option<Duration>,
    ) -> Result<WaitResult, KernelError> {
        self.wait_many_interruptible(handles, thread, wait_all, timeout, || false)
    }

    pub fn wait_many_interruptible<F>(
        &self,
        handles: &[Handle],
        thread: ThreadId,
        wait_all: bool,
        timeout: Option<Duration>,
        mut interrupted: F,
    ) -> Result<WaitResult, KernelError>
    where
        F: FnMut() -> bool,
    {
        self.wait_many_interruptible_with_status(handles, thread, wait_all, timeout, || {
            interrupted().then_some(WaitResult::UserApc)
        })
    }

    pub fn wait_many_interruptible_with_status<F>(
        &self,
        handles: &[Handle],
        thread: ThreadId,
        wait_all: bool,
        timeout: Option<Duration>,
        mut interrupted: F,
    ) -> Result<WaitResult, KernelError>
    where
        F: FnMut() -> Option<WaitResult>,
    {
        if handles.is_empty()
            || handles.len() > 64
            || handles
                .iter()
                .enumerate()
                .any(|(index, handle)| handles[..index].contains(handle))
        {
            return Err(KernelError::InvalidParameter);
        }
        let objects = handles
            .iter()
            .map(|h| self.object(*h))
            .collect::<Result<Vec<_>, _>>()?;
        let deadline = timeout.and_then(|duration| Instant::now().checked_add(duration));
        let (table_lock, changed) = &*self.inner;
        let mut table_guard = table_lock.lock().expect("kernel object table poisoned");
        loop {
            let mut ready = Vec::new();
            for (index, object) in objects.iter().enumerate() {
                let mut state = object.lock().expect("dispatcher object poisoned");
                if let Some(expired_dpc) = refresh_timer_state(&mut state, Instant::now()) {
                    table_guard.expired_timer_dpcs.push_back(expired_dpc);
                }
                if state.is_signaled(thread) {
                    ready.push(index);
                }
            }
            let satisfied = if wait_all {
                ready.len() == handles.len()
            } else {
                !ready.is_empty()
            };
            if satisfied {
                let selected = if wait_all {
                    (0..handles.len()).collect::<Vec<_>>()
                } else {
                    vec![ready[0]]
                };
                let abandoned = selected.iter().copied().find(|index| {
                    objects[*index]
                        .lock()
                        .expect("dispatcher object poisoned")
                        .is_abandoned()
                });
                for index in &selected {
                    objects[*index]
                        .lock()
                        .expect("dispatcher object poisoned")
                        .consume_signal(thread);
                }
                return Ok(match abandoned {
                    Some(index) => WaitResult::Abandoned(index),
                    None => WaitResult::Signaled(selected[0]),
                });
            }
            if let Some(interrupt_status) = interrupted() {
                return Ok(interrupt_status);
            }
            let remaining = match deadline {
                Some(end) => match end.checked_duration_since(Instant::now()) {
                    Some(value) if !value.is_zero() => Some(value),
                    _ => return Ok(WaitResult::Timeout),
                },
                None => None,
            };
            if timeout == Some(Duration::ZERO) {
                return Ok(WaitResult::Timeout);
            }
            let next_timer = objects
                .iter()
                .filter_map(|object| {
                    let state = object.lock().expect("dispatcher object poisoned");
                    match &*state {
                        DispatcherObject::Timer {
                            due_at: Some(due), ..
                        } => Some(*due),
                        _ => None,
                    }
                })
                .min();
            let timer_remaining =
                next_timer.and_then(|due| due.checked_duration_since(Instant::now()));
            let sleep_for = match (remaining, timer_remaining) {
                (Some(user), Some(timer)) => Some(user.min(timer)),
                (Some(user), None) => Some(user),
                (None, Some(timer)) => Some(timer),
                (None, None) => None,
            };
            match sleep_for {
                Some(duration) => {
                    let (guard, result) = changed
                        .wait_timeout(table_guard, duration)
                        .expect("kernel wait poisoned");
                    table_guard = guard;
                    if result.timed_out() && deadline.is_some_and(|end| Instant::now() >= end) {
                        return Ok(WaitResult::Timeout);
                    }
                }
                None => {
                    table_guard = changed.wait(table_guard).expect("kernel wait poisoned");
                }
            }
        }
    }

    pub fn wait_duration_interruptible<F>(
        &self,
        timeout: Duration,
        mut interrupted: F,
    ) -> Result<WaitResult, KernelError>
    where
        F: FnMut() -> bool,
    {
        self.wait_duration_interruptible_with_status(timeout, || {
            interrupted().then_some(WaitResult::UserApc)
        })
    }

    pub fn wait_duration_interruptible_with_status<F>(
        &self,
        timeout: Duration,
        mut interrupted: F,
    ) -> Result<WaitResult, KernelError>
    where
        F: FnMut() -> Option<WaitResult>,
    {
        let deadline = Instant::now().checked_add(timeout);
        let (table_lock, changed) = &*self.inner;
        let mut table_guard = table_lock.lock().expect("kernel object table poisoned");
        loop {
            if let Some(interrupt_status) = interrupted() {
                return Ok(interrupt_status);
            }
            let remaining = deadline.and_then(|end| end.checked_duration_since(Instant::now()));
            if deadline.is_some() && remaining.is_none_or(|duration| duration.is_zero()) {
                return Ok(WaitResult::Timeout);
            }
            match remaining {
                Some(duration) => {
                    let (guard, result) = changed
                        .wait_timeout(table_guard, duration)
                        .expect("kernel wait poisoned");
                    table_guard = guard;
                    if result.timed_out() {
                        return Ok(WaitResult::Timeout);
                    }
                }
                None => {
                    table_guard = changed.wait(table_guard).expect("kernel wait poisoned");
                }
            }
        }
    }

    pub fn notify_waiters(&self) {
        let _guard = self.inner.0.lock().expect("kernel object table poisoned");
        self.inner.1.notify_all();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuestThreadState {
    Initialized,
    Ready,
    Running,
    Waiting,
    Suspended,
    Terminated,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuestThread {
    pub id: ThreadId,
    pub state: GuestThreadState,
    pub priority: i8,
    pub base_priority: i8,
    /// Unconsumed dynamic boost that is drained on the first quantum decay.
    pub boost_amount: i8,
    pub affinity_mask: u32,
    pub active_cpu: u8,
    pub suspend_count: u8,
    pub stack_base: u32,
    pub stack_size: u32,
    pub start_address: u32,
    pub start_context: u32,
    pub exit_status: Option<NtStatus>,
    pub context: PpcState,
    pending_exception: Option<PpcException>,
    tls_values: HashMap<u32, u32>,
}

impl GuestThread {
    pub fn new(
        id: ThreadId,
        stack_base: u32,
        stack_size: u32,
        start_address: u32,
        start_context: u32,
        priority: i8,
        affinity_mask: u32,
    ) -> Result<Self, KernelError> {
        if id == 0
            || stack_size == 0
            || start_address == 0
            || affinity_mask == 0
            || stack_base.checked_add(stack_size).is_none()
        {
            return Err(KernelError::InvalidParameter);
        }
        // Canary clamps negative priority increments to zero.
        let priority = priority.max(0);
        let stack_top = stack_base
            .checked_add(stack_size)
            .ok_or(KernelError::InvalidParameter)?
            & !0xF;
        let mut gpr = [0; 32];
        gpr[1] = stack_top as u64;
        gpr[3] = start_context as u64;
        // Xbox 360 title threads enter user code with floating-point and
        // vector execution available. PpcState::default() represents a reset
        // architectural state (MSR=0), not a ready-to-run title thread.
        // Leaving FP disabled faults on newlib's first 'stfd' save.
        let context = PpcState {
            pc: start_address,
            gpr,
            // Title threads run with external interrupts enabled (Canary: msr 0x9030); the
            // D3D critical sections clear and restore EE with mtmsrd.
            msr: PPC_MSR_FP | PPC_MSR_VP | crate::cpu::PPC_MSR_EE,
            ..PpcState::default()
        };
        Ok(Self {
            id,
            state: GuestThreadState::Initialized,
            priority,
            base_priority: priority,
            boost_amount: 0,
            affinity_mask,
            active_cpu: 0,
            suspend_count: 0,
            stack_base,
            stack_size,
            start_address,
            start_context,
            exit_status: None,
            context,
            pending_exception: None,
            tls_values: HashMap::new(),
        })
    }
    pub fn make_ready(&mut self) -> Result<(), KernelError> {
        if self.state != GuestThreadState::Initialized && self.state != GuestThreadState::Suspended
        {
            return Err(KernelError::InvalidParameter);
        }
        self.state = GuestThreadState::Ready;
        Ok(())
    }
    pub fn terminate(&mut self, status: NtStatus) {
        self.state = GuestThreadState::Terminated;
        self.suspend_count = 0;
        self.exit_status = Some(status);
    }
}

/// A symbol exported by an Xbox kernel module. The syscall identifier is an
/// emulator-internal dispatch key, not a guest virtual address.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KernelExportDescriptor {
    pub name: String,
    pub ordinal: u16,
    pub kind: KernelExportKind,
    pub syscall_id: u32,
    pub implemented: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KernelImportSymbol {
    Name(String),
    Ordinal(u16),
}

#[derive(Clone, Debug, Default)]
struct KernelModule {
    exports_by_name: HashMap<String, KernelExportDescriptor>,
    names_by_ordinal: HashMap<u16, String>,
}

/// Registry for xboxkrnl.exe, xam.xex, and title-specific kernel modules.
/// Module and export names are resolved case-insensitively, as expected by
/// Windows-style loader naming.
#[derive(Clone, Default)]
pub struct KernelModuleRegistry {
    modules: Arc<RwLock<HashMap<String, KernelModule>>>,
    variable_addresses: Arc<RwLock<HashMap<(String, u16), u32>>>,
}

impl KernelModuleRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads the canonical Xenia Canary name/ordinal catalog. These entries
    /// are metadata only and remain unimplemented until a Rust shim is bound.
    pub fn register_reference_catalog(&self) -> Result<(), KernelError> {
        self.register_module("xboxkrnl.exe")?;
        self.register_module("xam.xex")?;
        for export in XBOXKRNL_EXPORTS {
            self.register_export(
                "xboxkrnl.exe",
                KernelExportDescriptor {
                    name: export.name.to_owned(),
                    ordinal: export.ordinal,
                    kind: export.kind,
                    syscall_id: (1 << 16) | export.ordinal as u32,
                    implemented: false,
                },
            )?;
        }
        for export in XAM_EXPORTS {
            self.register_export(
                "xam.xex",
                KernelExportDescriptor {
                    name: export.name.to_owned(),
                    ordinal: export.ordinal,
                    kind: export.kind,
                    syscall_id: (2 << 16) | export.ordinal as u32,
                    implemented: false,
                },
            )?;
        }
        Ok(())
    }

    pub fn register_module(&self, name: &str) -> Result<(), KernelError> {
        let key = name.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Err(KernelError::InvalidParameter);
        }
        let mut modules = self
            .modules
            .write()
            .expect("kernel module registry poisoned");
        if modules.contains_key(&key) {
            return Err(KernelError::DuplicateModule);
        }
        modules.insert(key, KernelModule::default());
        Ok(())
    }

    pub fn register_export(
        &self,
        module_name: &str,
        export: KernelExportDescriptor,
    ) -> Result<(), KernelError> {
        if export.name.trim().is_empty() {
            return Err(KernelError::InvalidParameter);
        }
        let module_key = module_name.trim().to_ascii_lowercase();
        let export_key = export.name.to_ascii_lowercase();
        let mut modules = self
            .modules
            .write()
            .expect("kernel module registry poisoned");
        let module = modules
            .get_mut(&module_key)
            .ok_or(KernelError::ModuleNotFound)?;
        if module.exports_by_name.contains_key(&export_key)
            || module.names_by_ordinal.contains_key(&export.ordinal)
        {
            return Err(KernelError::DuplicateExport);
        }
        module
            .names_by_ordinal
            .insert(export.ordinal, export_key.clone());
        module.exports_by_name.insert(export_key, export);
        Ok(())
    }

    /// Binds a variable export ordinal to a guest-visible kernel address.
    /// The address must already be backed by shared kernel memory.
    pub fn register_variable_address(
        &self,
        module_name: &str,
        ordinal: u16,
        address: u32,
    ) -> Result<(), KernelError> {
        if address == 0 {
            return Err(KernelError::InvalidParameter);
        }
        let export = self.resolve(module_name, &KernelImportSymbol::Ordinal(ordinal))?;
        if export.kind != KernelExportKind::Variable {
            return Err(KernelError::InvalidParameter);
        }
        let key = (module_name.trim().to_ascii_lowercase(), ordinal);
        let mut addresses = self
            .variable_addresses
            .write()
            .expect("kernel variable registry poisoned");
        if addresses.contains_key(&key) {
            return Err(KernelError::DuplicateExport);
        }
        addresses.insert(key, address);
        Ok(())
    }

    pub fn resolve_variable_address(
        &self,
        module_name: &str,
        ordinal: u16,
    ) -> Result<u32, KernelError> {
        self.variable_addresses
            .read()
            .expect("kernel variable registry poisoned")
            .get(&(module_name.trim().to_ascii_lowercase(), ordinal))
            .copied()
            .ok_or(KernelError::ExportNotFound)
    }

    pub fn set_implemented(
        &self,
        module_name: &str,
        symbol: &KernelImportSymbol,
        implemented: bool,
    ) -> Result<KernelExportDescriptor, KernelError> {
        let mut modules = self
            .modules
            .write()
            .expect("kernel module registry poisoned");
        let module = modules
            .get_mut(&module_name.trim().to_ascii_lowercase())
            .ok_or(KernelError::ModuleNotFound)?;
        let name = match symbol {
            KernelImportSymbol::Name(name) => name.to_ascii_lowercase(),
            KernelImportSymbol::Ordinal(ordinal) => module
                .names_by_ordinal
                .get(ordinal)
                .cloned()
                .ok_or(KernelError::ExportNotFound)?,
        };
        let export = module
            .exports_by_name
            .get_mut(&name)
            .ok_or(KernelError::ExportNotFound)?;
        export.implemented = implemented;
        Ok(export.clone())
    }

    pub fn resolve(
        &self,
        module_name: &str,
        symbol: &KernelImportSymbol,
    ) -> Result<KernelExportDescriptor, KernelError> {
        let modules = self
            .modules
            .read()
            .expect("kernel module registry poisoned");
        let module = modules
            .get(&module_name.trim().to_ascii_lowercase())
            .ok_or(KernelError::ModuleNotFound)?;
        let name = match symbol {
            KernelImportSymbol::Name(name) => name.to_ascii_lowercase(),
            KernelImportSymbol::Ordinal(ordinal) => module
                .names_by_ordinal
                .get(ordinal)
                .cloned()
                .ok_or(KernelError::ExportNotFound)?,
        };
        module
            .exports_by_name
            .get(&name)
            .cloned()
            .ok_or(KernelError::ExportNotFound)
    }

    pub fn module_count(&self) -> usize {
        self.modules
            .read()
            .map(|modules| modules.len())
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuestProcessState {
    Created,
    Running,
    Terminated,
}

#[derive(Clone, Debug)]
pub struct GuestProcess {
    pub id: u32,
    pub title_id: u32,
    pub state: GuestProcessState,
    pub image_base: u32,
    pub entry_point: u32,
    pub threads: Vec<ThreadId>,
    pub exit_status: Option<NtStatus>,
    pub address_space: GuestAddressSpace,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoadedXexProcess {
    pub process_id: u32,
    pub main_thread_id: ThreadId,
    pub main_thread_handle: Handle,
    pub imports: Vec<XexResolvedImport>,
}

#[derive(Default)]
struct ProcessTableInner {
    next_id: u32,
    processes: HashMap<u32, GuestProcess>,
    thread_owners: HashMap<ThreadId, u32>,
}

/// Per-title process table with isolated guest address spaces and explicit
/// process/thread ownership. It is independent of the host process model.
#[derive(Clone, Default)]
pub struct ProcessTable {
    inner: Arc<Mutex<ProcessTableInner>>,
    shared_kernel_space: Arc<Mutex<GuestAddressSpace>>,
    gpu_mmio: GuestGpuState,
    clock: Option<Arc<KernelClock>>,
}

impl ProcessTable {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(ProcessTableInner {
                next_id: 1,
                ..ProcessTableInner::default()
            })),
            shared_kernel_space: Arc::new(Mutex::new(GuestAddressSpace::new())),
            gpu_mmio: GuestGpuState::default(),
            clock: None,
        }
    }

    fn with_clock(clock: Arc<KernelClock>) -> Self {
        let mut processes = Self::new();
        processes.clock = Some(clock);
        processes
    }

    pub fn gpu_state(&self) -> GuestGpuState {
        self.gpu_mmio.clone()
    }

    pub fn create_process(
        &self,
        title_id: u32,
        image_base: u32,
        entry_point: u32,
    ) -> Result<u32, KernelError> {
        if image_base == 0 || entry_point == 0 {
            return Err(KernelError::InvalidParameter);
        }
        let mut inner = self.inner.lock().expect("process table poisoned");
        let id = inner.next_id.max(1);
        inner.next_id = id.checked_add(1).ok_or(KernelError::HandleSpaceExhausted)?;
        inner.processes.insert(
            id,
            GuestProcess {
                id,
                title_id,
                state: GuestProcessState::Created,
                image_base,
                entry_point,
                threads: Vec::new(),
                exit_status: None,
                address_space: GuestAddressSpace::new(),
            },
        );
        Ok(id)
    }

    pub fn start_process(&self, id: u32) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        if process.state != GuestProcessState::Created {
            return Err(KernelError::InvalidParameter);
        }
        process.state = GuestProcessState::Running;
        Ok(())
    }

    pub fn attach_thread(&self, process_id: u32, thread_id: ThreadId) -> Result<(), KernelError> {
        if thread_id == 0 {
            return Err(KernelError::InvalidParameter);
        }
        let mut inner = self.inner.lock().expect("process table poisoned");
        if inner.thread_owners.contains_key(&thread_id) {
            return Err(KernelError::InvalidParameter);
        }
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        if process.state == GuestProcessState::Terminated {
            return Err(KernelError::InvalidParameter);
        }
        process.threads.push(thread_id);
        inner.thread_owners.insert(thread_id, process_id);
        Ok(())
    }

    pub fn detach_thread(&self, process_id: u32, thread_id: ThreadId) -> Result<bool, KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        let Some(index) = process.threads.iter().position(|id| *id == thread_id) else {
            return Ok(false);
        };
        process.threads.remove(index);
        inner.thread_owners.remove(&thread_id);
        Ok(true)
    }

    pub fn terminate_process(&self, id: u32, status: NtStatus) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let thread_ids = {
            let process = inner
                .processes
                .get_mut(&id)
                .ok_or(KernelError::InvalidParameter)?;
            process.state = GuestProcessState::Terminated;
            process.exit_status = Some(status);
            process.threads.clone()
        };
        for thread_id in thread_ids {
            inner.thread_owners.remove(&thread_id);
        }
        Ok(())
    }

    pub fn map_shared_kernel_memory_at(
        &self,
        base: GuestAddress,
        size: usize,
        permissions: MemoryPermissions,
    ) -> Result<(), KernelError> {
        self.shared_kernel_space
            .lock()
            .expect("shared kernel address space poisoned")
            .map(base, size, permissions)
            .map_err(KernelError::AddressSpace)
    }

    pub fn read_shared_kernel_bytes(
        &self,
        address: GuestAddress,
        size: usize,
    ) -> Result<Vec<u8>, KernelError> {
        let shared = self
            .shared_kernel_space
            .lock()
            .expect("shared kernel address space poisoned");
        Ok(shared
            .read_bytes(address, size)
            .map_err(KernelError::AddressSpace)?
            .to_vec())
    }

    pub fn write_shared_kernel_bytes(
        &self,
        address: GuestAddress,
        bytes: &[u8],
    ) -> Result<(), KernelError> {
        self.shared_kernel_space
            .lock()
            .expect("shared kernel address space poisoned")
            .write_bytes(address, bytes)
            .map_err(KernelError::AddressSpace)
    }

    /// Allocates a kernel region visible through every process address space.
    pub fn allocate_shared_kernel_memory(
        &self,
        size: usize,
        alignment: u32,
        permissions: MemoryPermissions,
    ) -> Result<GuestAddress, KernelError> {
        self.shared_kernel_space
            .lock()
            .expect("shared kernel address space poisoned")
            .map_first_fit(
                size,
                alignment,
                GuestAddress(0xF000_0000),
                0xF100_0000,
                permissions,
            )
            .map_err(KernelError::AddressSpace)
    }

    pub fn query_shared_kernel_memory(
        &self,
        address: GuestAddress,
    ) -> Result<crate::address_space::GuestMemoryRegionInfo, KernelError> {
        self.shared_kernel_space
            .lock()
            .expect("shared kernel address space poisoned")
            .query_region(address)
            .map_err(KernelError::AddressSpace)
    }

    pub fn unmap_shared_kernel_memory(&self, base: GuestAddress) -> Result<(), KernelError> {
        self.shared_kernel_space
            .lock()
            .expect("shared kernel address space poisoned")
            .unmap(base)
            .map_err(KernelError::AddressSpace)
    }

    pub fn map_memory(
        &self,
        process_id: u32,
        base: GuestAddress,
        size: usize,
        permissions: MemoryPermissions,
    ) -> Result<(), KernelError> {
        let end = (base.0 as u64)
            .checked_add(size as u64)
            .ok_or(KernelError::AddressSpace(
                AddressSpaceError::AddressRangeOverflow,
            ))?;
        if base.0 >= 0xF000_0000 || end > 0xF000_0000 {
            return Err(KernelError::AddressSpace(
                AddressSpaceError::AddressRangeOverflow,
            ));
        }
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        if process.state == GuestProcessState::Terminated {
            return Err(KernelError::InvalidParameter);
        }
        process
            .address_space
            .map(base, size, permissions)
            .map_err(KernelError::AddressSpace)
    }

    /// Allocates a process-owned region, using the requested alignment for
    /// first-fit placement when no preferred base is supplied.
    pub fn allocate_memory(
        &self,
        process_id: u32,
        preferred_base: Option<GuestAddress>,
        size: usize,
        alignment: u32,
        permissions: MemoryPermissions,
    ) -> Result<GuestAddress, KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        if process.state == GuestProcessState::Terminated {
            return Err(KernelError::InvalidParameter);
        }
        if let Some(base) = preferred_base {
            let end = (base.0 as u64)
                .checked_add(size as u64)
                .ok_or(KernelError::AddressSpace(
                    AddressSpaceError::AddressRangeOverflow,
                ))?;
            if base.0 >= 0xF000_0000 || end > 0xF000_0000 {
                return Err(KernelError::AddressSpace(
                    AddressSpaceError::AddressRangeOverflow,
                ));
            }
            process
                .address_space
                .map(base, size, permissions)
                .map_err(KernelError::AddressSpace)?;
            Ok(base)
        } else {
            process
                .address_space
                .map_first_fit(
                    size,
                    alignment,
                    GuestAddress(0x10000),
                    0x4000_0000,
                    permissions,
                )
                .map_err(KernelError::AddressSpace)
        }
    }

    /// Reserve guest virtual addresses without committing physical host storage.
    pub fn reserve_memory(
        &self,
        process_id: u32,
        preferred_base: Option<GuestAddress>,
        size: usize,
        alignment: u32,
    ) -> Result<GuestAddress, KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        if process.state == GuestProcessState::Terminated {
            return Err(KernelError::InvalidParameter);
        }
        if let Some(base) = preferred_base {
            let end = (base.0 as u64)
                .checked_add(size as u64)
                .ok_or(KernelError::AddressSpace(
                    AddressSpaceError::AddressRangeOverflow,
                ))?;
            if base.0 >= 0xF000_0000 || end > 0xF000_0000 {
                return Err(KernelError::AddressSpace(
                    AddressSpaceError::AddressRangeOverflow,
                ));
            }
            process
                .address_space
                .reserve(base, size)
                .map_err(KernelError::AddressSpace)?;
            Ok(base)
        } else {
            process
                .address_space
                .reserve_first_fit(size, alignment, GuestAddress(0x10000), 0x4000_0000)
                .map_err(KernelError::AddressSpace)
        }
    }

    /// Commit a page-aligned subrange of a guest virtual reservation.
    pub fn commit_reserved_memory(
        &self,
        process_id: u32,
        base: GuestAddress,
        size: usize,
        permissions: MemoryPermissions,
    ) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        process
            .address_space
            .commit_reserved(base, size, permissions)
            .map_err(KernelError::AddressSpace)
    }

    pub fn release_reserved_memory(
        &self,
        process_id: u32,
        base: GuestAddress,
    ) -> Result<usize, KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        let size = process
            .address_space
            .reservation_size(base)
            .map_err(KernelError::AddressSpace)?;
        process
            .address_space
            .release_reservation(base)
            .map_err(KernelError::AddressSpace)?;
        Ok(size)
    }

    pub fn query_memory(
        &self,
        process_id: u32,
        address: GuestAddress,
    ) -> Result<crate::address_space::GuestMemoryRegionInfo, KernelError> {
        let inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        if let Ok(region) = process.address_space.query_region(address) {
            return Ok(region);
        }
        drop(inner);
        self.query_shared_kernel_memory(address)
    }

    pub fn protect_memory(
        &self,
        process_id: u32,
        base: GuestAddress,
        permissions: MemoryPermissions,
    ) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        process
            .address_space
            .protect(base, permissions)
            .map_err(KernelError::AddressSpace)
    }

    pub fn unmap_memory(&self, process_id: u32, base: GuestAddress) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        process
            .address_space
            .unmap(base)
            .map_err(KernelError::AddressSpace)
    }

    pub fn write_memory(
        &self,
        process_id: u32,
        address: GuestAddress,
        value: u32,
    ) -> Result<(), KernelError> {
        self.write_guest_bytes(process_id, address, &value.to_be_bytes())
    }

    pub fn read_memory(&self, process_id: u32, address: GuestAddress) -> Result<u32, KernelError> {
        let bytes = self.read_guest_bytes(process_id, address, 4)?;
        Ok(u32::from_be_bytes(
            bytes.try_into().expect("four-byte guest read"),
        ))
    }

    /// Fetches an instruction word while enforcing guest execute permission.
    pub fn fetch_instruction(
        &self,
        process_id: u32,
        address: GuestAddress,
    ) -> Result<u32, KernelError> {
        let inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        if process.address_space.query_region(address).is_ok() {
            return GuestMemoryAccess::fetch_u32_be(&process.address_space, address)
                .map_err(KernelError::AddressSpace);
        }
        drop(inner);
        let shared = self
            .shared_kernel_space
            .lock()
            .expect("shared kernel address space poisoned");
        GuestMemoryAccess::fetch_u32_be(&*shared, address).map_err(KernelError::AddressSpace)
    }

    pub fn read_guest_bytes(
        &self,
        process_id: u32,
        address: GuestAddress,
        size: usize,
    ) -> Result<Vec<u8>, KernelError> {
        let inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        if GuestGpuState::intersects_mmio(address.0, size) {
            drop(inner);
            let result = if let Some(clock) = self.clock.as_ref() {
                self.gpu_mmio.read_mmio_bytes_with_clock(
                    address.0,
                    size,
                    clock.interrupt_time_ticks(),
                    clock.tick_frequency,
                )
            } else {
                self.gpu_mmio.read_mmio_bytes(address.0, size)
            };
            return result
                .map_err(|_| KernelError::AddressSpace(AddressSpaceError::UnmappedAddress));
        }
        if process.address_space.query_region(address).is_ok() {
            return Ok(process
                .address_space
                .read_bytes(address, size)
                .map_err(KernelError::AddressSpace)?
                .to_vec());
        }
        drop(inner);
        let shared = self
            .shared_kernel_space
            .lock()
            .expect("shared kernel address space poisoned");
        Ok(shared
            .read_bytes(address, size)
            .map_err(KernelError::AddressSpace)?
            .to_vec())
    }

    /// Re-evaluates a command-processor wait (WAIT_REG_MEM) that the guest's CPU threads may
    /// have satisfied by plain memory stores, which raise no MMIO kick.
    pub fn poll_parked_command_processor(&self, process_id: u32) {
        if !self.gpu_mmio.has_parked_wait() {
            return;
        }
        const CP_RB_WPTR_ADDRESS: u32 = crate::gpu::XENON_GPU_MMIO_BASE + 0x01C5 * 4;
        let Ok(index) = self.gpu_mmio.read_mmio_bytes(CP_RB_WPTR_ADDRESS, 4) else {
            return;
        };
        let write_index = u32::from_be_bytes(index.try_into().expect("four-byte GPU register"));
        let mut inner = self.inner.lock().expect("process table poisoned");
        let Some(process) = inner.processes.get_mut(&process_id) else {
            return;
        };
        let mut memory =
            crate::physical_memory::GuestPhysicalMemory::new(&mut process.address_space);
        self.gpu_mmio
            .execute_known_pm4_prefix_with_physical_memory(write_index, &mut memory);
    }

    pub fn write_guest_bytes(
        &self,
        process_id: u32,
        address: GuestAddress,
        bytes: &[u8],
    ) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        if GuestGpuState::intersects_mmio(address.0, bytes.len()) {
            drop(inner);
            self.gpu_mmio
                .write_mmio_bytes(address.0, bytes)
                .map_err(|_| KernelError::AddressSpace(AddressSpaceError::UnmappedAddress))?;
            // CPU kicks the Xenon command processor by writing CP_RB_WPTR.
            // Only fully modeled PM4 operations may advance the read pointer;
            // unknown shader, DMA or rendering commands remain blocked.
            const CP_RB_WPTR_ADDRESS: u32 = crate::gpu::XENON_GPU_MMIO_BASE + 0x01C5 * 4;
            const CRTC_FLIP_CONTROL_ADDRESS: u32 = crate::gpu::XENON_GPU_MMIO_BASE + 0x183B * 4;
            let write_start = u64::from(address.0);
            let write_end = write_start + bytes.len() as u64;
            let scanout_flip_requested = write_start <= u64::from(CRTC_FLIP_CONTROL_ADDRESS)
                && write_end >= u64::from(CRTC_FLIP_CONTROL_ADDRESS) + 4
                && {
                    let offset = (u64::from(CRTC_FLIP_CONTROL_ADDRESS) - write_start) as usize;
                    u32::from_be_bytes(
                        bytes[offset..offset + 4]
                            .try_into()
                            .expect("four-byte CRTC flip write"),
                    ) & 1
                        != 0
                };
            let command_ring_kick = write_start <= u64::from(CP_RB_WPTR_ADDRESS)
                && write_end >= u64::from(CP_RB_WPTR_ADDRESS) + 4;
            let write_index = if command_ring_kick {
                let index = self
                    .gpu_mmio
                    .read_mmio_bytes(CP_RB_WPTR_ADDRESS, 4)
                    .map_err(|_| KernelError::InvalidParameter)?;
                Some(u32::from_be_bytes(
                    index.try_into().expect("four-byte GPU register"),
                ))
            } else {
                None
            };
            if scanout_flip_requested || write_index.is_some() {
                // Give scanout and PM4 one exclusive process-owned physical
                // aperture. The Vulkan presenter reads only mapped guest pages;
                // missing pages remain a failed presentation, never an implicit map.
                let mut inner = self.inner.lock().expect("process table poisoned");
                let process = inner
                    .processes
                    .get_mut(&process_id)
                    .ok_or(KernelError::InvalidParameter)?;
                let mut memory =
                    crate::physical_memory::GuestPhysicalMemory::new(&mut process.address_space);
                if let Some(write_index) = write_index {
                    self.gpu_mmio
                        .execute_known_pm4_prefix_with_physical_memory(write_index, &mut memory);
                }
                if scanout_flip_requested {
                    let _ = self
                        .gpu_mmio
                        .present_scanout_frame_with_physical_memory(&mut memory);
                }
            }
            return Ok(());
        }
        if process.address_space.query_region(address).is_ok() {
            return process
                .address_space
                .write_bytes(address, bytes)
                .map_err(KernelError::AddressSpace);
        }
        drop(inner);
        self.shared_kernel_space
            .lock()
            .expect("shared kernel address space poisoned")
            .write_bytes(address, bytes)
            .map_err(KernelError::AddressSpace)
    }

    pub fn read_dispatcher_header(
        &self,
        process_id: u32,
        address: GuestAddress,
    ) -> Result<GuestDispatcherHeader, KernelError> {
        let inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        let bytes = process
            .address_space
            .read_bytes(address, crate::kernel_abi::GUEST_DISPATCH_HEADER_SIZE)
            .map_err(KernelError::AddressSpace)?;
        GuestDispatcherHeader::decode(bytes).map_err(KernelError::Abi)
    }

    pub fn write_dispatcher_header(
        &self,
        process_id: u32,
        address: GuestAddress,
        header: GuestDispatcherHeader,
    ) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        process
            .address_space
            .write_bytes(address, &header.encode())
            .map_err(KernelError::AddressSpace)
    }

    pub fn read_object_header(
        &self,
        process_id: u32,
        address: GuestAddress,
    ) -> Result<GuestObjectHeader, KernelError> {
        let inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        let bytes = process
            .address_space
            .read_bytes(address, crate::kernel_abi::GUEST_OBJECT_HEADER_SIZE)
            .map_err(KernelError::AddressSpace)?;
        GuestObjectHeader::decode(bytes).map_err(KernelError::Abi)
    }

    pub fn write_object_header(
        &self,
        process_id: u32,
        address: GuestAddress,
        header: GuestObjectHeader,
    ) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        process
            .address_space
            .write_bytes(address, &header.encode())
            .map_err(KernelError::AddressSpace)
    }

    pub fn process(&self, id: u32) -> Option<GuestProcess> {
        self.inner.lock().ok()?.processes.get(&id).cloned()
    }

    pub fn with_address_space_mut<T>(
        &self,
        process_id: u32,
        operation: impl FnOnce(&mut GuestAddressSpace) -> T,
    ) -> Result<T, KernelError> {
        let mut inner = self.inner.lock().expect("process table poisoned");
        let process = inner
            .processes
            .get_mut(&process_id)
            .ok_or(KernelError::InvalidParameter)?;
        if process.state == GuestProcessState::Terminated {
            return Err(KernelError::InvalidParameter);
        }
        Ok(operation(&mut process.address_space))
    }

    pub fn thread_owner(&self, thread_id: ThreadId) -> Option<u32> {
        self.inner
            .lock()
            .ok()?
            .thread_owners
            .get(&thread_id)
            .copied()
    }

    pub fn process_count(&self) -> usize {
        self.inner
            .lock()
            .map(|inner| inner.processes.len())
            .unwrap_or_default()
    }
}

pub const XENON_HARDWARE_THREADS: u8 = 6;
const DPC_RETURN_TRAMPOLINE: u32 = 0xFFFF_FFF0;
const APC_RETURN_TRAMPOLINE: u32 = 0xFFFF_FFEC;
/// A guest thread's entry function returns here; the kernel then ends the thread with the
/// function's return value, as ExTerminateThread does.
const THREAD_EXIT_TRAMPOLINE: u32 = 0xFFFF_FFE0;
const APC_KERNEL_RETURN_TRAMPOLINE: u32 = 0xFFFF_FFE8;
const APC_RUNDOWN_RETURN_TRAMPOLINE: u32 = 0xFFFF_FFE4;
const APC_DUMMY_KERNEL_ROUTINE: u32 = 0xF00D_FF00;

fn update_guest_irql(
    processes: &ProcessTable,
    irql_by_thread: &Mutex<HashMap<ThreadId, u8>>,
    kpcr_by_thread: &Mutex<HashMap<ThreadId, GuestAddress>>,
    thread_id: ThreadId,
    new_irql: u8,
    _direction: i8,
) -> Result<u8, NtStatus> {
    let mut irqls = irql_by_thread.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
    let current = irqls.get(&thread_id).copied().unwrap_or(0);
    // Canary logs inverted raise/lower transitions but still updates KPCR.
    // Mirror its observable state even when the caller uses the wrong verb.
    let kpcr_address = kpcr_by_thread
        .lock()
        .map_err(|_| STATUS_NOT_SUPPORTED)?
        .get(&thread_id)
        .copied();
    if let Some(address) = kpcr_address {
        let process_id = processes
            .thread_owner(thread_id)
            .ok_or(STATUS_INVALID_PARAMETER)?;
        let bytes = processes
            .read_guest_bytes(process_id, address, crate::kernel_abi::GUEST_KPCR_SIZE)
            .map_err(|_| STATUS_INVALID_PARAMETER)?;
        let mut kpcr = GuestKpcr::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
        kpcr.set_current_irql(new_irql);
        processes
            .write_guest_bytes(process_id, address, &kpcr.encode())
            .map_err(|_| STATUS_INVALID_PARAMETER)?;
    }
    irqls.insert(thread_id, new_irql);
    Ok(current)
}

fn update_guest_dpc_active(
    processes: &ProcessTable,
    kpcr_by_thread: &Mutex<HashMap<ThreadId, GuestAddress>>,
    thread_id: ThreadId,
    active: bool,
) -> Result<(), NtStatus> {
    let address = kpcr_by_thread
        .lock()
        .map_err(|_| STATUS_NOT_SUPPORTED)?
        .get(&thread_id)
        .copied();
    let Some(address) = address else {
        return Ok(());
    };
    let process_id = processes
        .thread_owner(thread_id)
        .ok_or(STATUS_INVALID_PARAMETER)?;
    let bytes = processes
        .read_guest_bytes(process_id, address, crate::kernel_abi::GUEST_KPCR_SIZE)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let mut kpcr = GuestKpcr::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
    kpcr.set_dpc_active(u32::from(active));
    let prcb_address = kpcr.prcb_pointer();
    processes
        .write_guest_bytes(process_id, address, &kpcr.encode())
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    if prcb_address != 0 {
        let prcb_bytes = processes
            .read_guest_bytes(
                process_id,
                GuestAddress(prcb_address),
                crate::kernel_abi::GUEST_KPRCB_SIZE,
            )
            .map_err(|_| STATUS_INVALID_PARAMETER)?;
        let mut prcb = crate::kernel_abi::GuestKprcb::decode(&prcb_bytes)
            .map_err(|_| STATUS_INVALID_PARAMETER)?;
        prcb.set_dpc_active(u32::from(active));
        processes
            .write_guest_bytes(process_id, GuestAddress(prcb_address), &prcb.encode())
            .map_err(|_| STATUS_INVALID_PARAMETER)?;
    }
    Ok(())
}

/// A queued kernel APC. Routine addresses and arguments are guest virtual
/// addresses/values; this record never stores host function pointers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KernelApc {
    pub apc_address: u32,
    pub thread_id: ThreadId,
    pub kernel_routine: u32,
    pub rundown_routine: u32,
    pub normal_routine: u32,
    pub normal_context: u32,
    pub argument1: u32,
    pub argument2: u32,
    pub processor_mode: u8,
}

/// A queued DPC associated with one of the six Xenon hardware threads.
#[derive(Clone, Debug)]
struct PendingThreadTermination {
    status: NtStatus,
    rundown_apcs: VecDeque<KernelApc>,
    active_rundown: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KernelDpc {
    pub dpc_address: u32,
    pub target_cpu: u8,
    pub importance: i8,
    pub routine: u32,
    pub context: u32,
    pub argument1: u32,
    pub argument2: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PendingGraphicsInterrupt {
    process_id: u32,
    callback: u32,
    user_data: u32,
    source: u32,
    target_cpu: u8,
}

#[derive(Clone, Copy, Debug)]
struct GuestMemoryFault {
    address: GuestAddress,
    access: PpcMemoryAccess,
}

struct FaultTrackingMemory<'a, M> {
    inner: &'a mut M,
    fault: RefCell<Option<GuestMemoryFault>>,
}

impl<'a, M> FaultTrackingMemory<'a, M> {
    fn new(inner: &'a mut M) -> Self {
        Self {
            inner,
            fault: RefCell::new(None),
        }
    }

    fn record_fault(&self, address: GuestAddress, access: PpcMemoryAccess) {
        let mut fault = self.fault.borrow_mut();
        if fault.is_none() {
            *fault = Some(GuestMemoryFault { address, access });
        }
    }

    fn fault(&self) -> Option<GuestMemoryFault> {
        *self.fault.borrow()
    }
}

impl<M> GuestMemoryAccess for FaultTrackingMemory<'_, M>
where
    M: GuestMemoryAccess,
    M::Error: Into<PpcError>,
{
    type Error = PpcError;

    fn read_u8(&self, address: GuestAddress) -> Result<u8, Self::Error> {
        self.inner.read_u8(address).map_err(|error| {
            self.record_fault(address, PpcMemoryAccess::Read);
            error.into()
        })
    }

    fn write_u8(&mut self, address: GuestAddress, value: u8) -> Result<(), Self::Error> {
        self.inner.write_u8(address, value).map_err(|error| {
            self.record_fault(address, PpcMemoryAccess::Write);
            error.into()
        })
    }

    fn read_u32_be(&self, address: GuestAddress) -> Result<u32, Self::Error> {
        self.inner.read_u32_be(address).map_err(|error| {
            self.record_fault(address, PpcMemoryAccess::Read);
            error.into()
        })
    }

    fn read_u64_be(&self, address: GuestAddress) -> Result<u64, Self::Error> {
        self.inner.read_u64_be(address).map_err(|error| {
            self.record_fault(address, PpcMemoryAccess::Read);
            error.into()
        })
    }

    fn write_u32_be(&mut self, address: GuestAddress, value: u32) -> Result<(), Self::Error> {
        self.inner.write_u32_be(address, value).map_err(|error| {
            self.record_fault(address, PpcMemoryAccess::Write);
            error.into()
        })
    }

    fn write_u64_be(&mut self, address: GuestAddress, value: u64) -> Result<(), Self::Error> {
        self.inner.write_u64_be(address, value).map_err(|error| {
            self.record_fault(address, PpcMemoryAccess::Write);
            error.into()
        })
    }

    fn fetch_u32_be(&self, address: GuestAddress) -> Result<u32, Self::Error> {
        self.inner.fetch_u32_be(address).map_err(Into::into)
    }
}

/// Permission-checked memory view for one process, used by the PPC quantum
/// runner so instruction fetches and data accesses stay in the owning address space.
struct ProcessGuestMemory<'a> {
    processes: &'a ProcessTable,
    process_id: u32,
    instruction_pc: u32,
    trace_physical_cpu_writes: bool,
}

impl ProcessGuestMemory<'_> {
    fn record_physical_cpu_write(&self, address: GuestAddress, bytes: &[u8]) {
        if self.trace_physical_cpu_writes {
            self.processes.gpu_mmio.record_guest_physical_cpu_write(
                self.instruction_pc,
                address.0,
                bytes,
            );
        }
    }
}

fn process_memory_ppc_error(error: KernelError) -> PpcError {
    match error {
        KernelError::AddressSpace(error) => PpcError::AddressSpace(error),
        _ => PpcError::AddressSpace(AddressSpaceError::UnmappedAddress),
    }
}

impl GuestMemoryAccess for ProcessGuestMemory<'_> {
    type Error = PpcError;

    fn set_instruction_pc(&mut self, pc: u32) {
        self.instruction_pc = pc;
    }

    fn read_u8(&self, address: GuestAddress) -> Result<u8, Self::Error> {
        self.processes
            .read_guest_bytes(self.process_id, address, 1)
            .map(|bytes| bytes[0])
            .map_err(process_memory_ppc_error)
    }

    fn write_u8(&mut self, address: GuestAddress, value: u8) -> Result<(), Self::Error> {
        self.processes
            .write_guest_bytes(self.process_id, address, &[value])
            .map_err(process_memory_ppc_error)?;
        self.record_physical_cpu_write(address, &[value]);
        Ok(())
    }

    fn read_bytes(&self, address: GuestAddress, data: &mut [u8]) -> Result<(), Self::Error> {
        let bytes = self
            .processes
            .read_guest_bytes(self.process_id, address, data.len())
            .map_err(process_memory_ppc_error)?;
        data.copy_from_slice(&bytes);
        Ok(())
    }

    fn write_bytes(&mut self, address: GuestAddress, data: &[u8]) -> Result<(), Self::Error> {
        self.processes
            .write_guest_bytes(self.process_id, address, data)
            .map_err(process_memory_ppc_error)?;
        self.record_physical_cpu_write(address, data);
        Ok(())
    }

    fn read_u32_be(&self, address: GuestAddress) -> Result<u32, Self::Error> {
        self.processes
            .read_memory(self.process_id, address)
            .map_err(process_memory_ppc_error)
    }

    fn fetch_u32_be(&self, address: GuestAddress) -> Result<u32, Self::Error> {
        self.processes
            .fetch_instruction(self.process_id, address)
            .map_err(process_memory_ppc_error)
    }

    fn read_u64_be(&self, address: GuestAddress) -> Result<u64, Self::Error> {
        let bytes = self
            .processes
            .read_guest_bytes(self.process_id, address, 8)
            .map_err(process_memory_ppc_error)?;
        Ok(u64::from_be_bytes(
            bytes
                .try_into()
                .expect("guest read returned requested length"),
        ))
    }

    fn write_u32_be(&mut self, address: GuestAddress, value: u32) -> Result<(), Self::Error> {
        let bytes = value.to_be_bytes();
        self.processes
            .write_guest_bytes(self.process_id, address, &bytes)
            .map_err(process_memory_ppc_error)?;
        self.record_physical_cpu_write(address, &bytes);
        Ok(())
    }

    fn write_u64_be(&mut self, address: GuestAddress, value: u64) -> Result<(), Self::Error> {
        let bytes = value.to_be_bytes();
        self.processes
            .write_guest_bytes(self.process_id, address, &bytes)
            .map_err(process_memory_ppc_error)?;
        self.record_physical_cpu_write(address, &bytes);
        Ok(())
    }
}

#[derive(Clone, Debug)]
enum GuestCallbackKind {
    Restore,
    Dpc,
    GraphicsInterrupt { previous_process_type: u32 },
    KernelApc { process_id: u32, stack_address: u32 },
    ApcRundown,
}

#[derive(Clone, Debug)]
struct GuestCallbackFrame {
    return_address: u32,
    saved_context: PpcState,
    previous_irql: u8,
    kind: GuestCallbackKind,
}

#[derive(Default)]
struct SchedulerInner {
    threads: HashMap<ThreadId, GuestThread>,
    running: [Option<ThreadId>; XENON_HARDWARE_THREADS as usize],
    last_scheduled: [Option<ThreadId>; XENON_HARDWARE_THREADS as usize],
    apc_queues: HashMap<ThreadId, VecDeque<KernelApc>>,
    dpc_queues: [VecDeque<KernelDpc>; XENON_HARDWARE_THREADS as usize],
    recently_running: HashSet<ThreadId>,
}

/// Deterministic cooperative scheduler model for the six Xenon hardware
/// threads. It manages guest state only; PPC context switching is a separate
/// integration step in the emulator processor.
#[derive(Clone, Default)]
pub struct GuestScheduler {
    inner: Arc<Mutex<SchedulerInner>>,
}

impl GuestScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_thread(&self, thread: GuestThread) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        if inner.threads.contains_key(&thread.id) {
            return Err(KernelError::InvalidParameter);
        }
        inner.threads.insert(thread.id, thread);
        Ok(())
    }

    /// Inserts an APC into a live guest thread's FIFO delivery queue.
    /// An APC object can be queued only once until removed or dequeued.
    pub fn insert_apc(&self, apc: KernelApc) -> Result<bool, KernelError> {
        if apc.apc_address == 0 || apc.thread_id == 0 {
            return Err(KernelError::InvalidParameter);
        }
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get(&apc.thread_id)
            .ok_or(KernelError::InvalidParameter)?;
        if thread.state == GuestThreadState::Terminated {
            return Err(KernelError::InvalidParameter);
        }
        let queue = inner.apc_queues.entry(apc.thread_id).or_default();
        if queue
            .iter()
            .any(|queued| queued.apc_address == apc.apc_address)
        {
            return Ok(false);
        }
        queue.push_back(apc);
        Ok(true)
    }

    /// Removes a pending APC by its guest KAPC address.
    pub fn remove_apc(&self, thread_id: ThreadId, apc_address: u32) -> Result<bool, KernelError> {
        if apc_address == 0 {
            return Err(KernelError::InvalidParameter);
        }
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        if !inner.threads.contains_key(&thread_id) {
            return Err(KernelError::InvalidParameter);
        }
        let Some(queue) = inner.apc_queues.get_mut(&thread_id) else {
            return Ok(false);
        };
        let Some(index) = queue.iter().position(|apc| apc.apc_address == apc_address) else {
            return Ok(false);
        };
        queue.remove(index);
        if queue.is_empty() {
            inner.apc_queues.remove(&thread_id);
        }
        Ok(true)
    }

    /// Takes the next queued APC. The caller is responsible for checking
    /// guest IRQL/mode and executing the guest routines at a safe point.
    pub fn dequeue_apc(&self, thread_id: ThreadId) -> Result<Option<KernelApc>, KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get(&thread_id)
            .ok_or(KernelError::InvalidParameter)?;
        if thread.state == GuestThreadState::Terminated {
            return Ok(None);
        }
        let apc = inner
            .apc_queues
            .get_mut(&thread_id)
            .and_then(VecDeque::pop_front);
        if inner
            .apc_queues
            .get(&thread_id)
            .is_some_and(VecDeque::is_empty)
        {
            inner.apc_queues.remove(&thread_id);
        }
        Ok(apc)
    }

    /// Returns a snapshot of a thread's queued APCs without changing FIFO state.
    pub fn queued_apcs(&self, thread_id: ThreadId) -> Result<Vec<KernelApc>, KernelError> {
        let inner = self.inner.lock().expect("guest scheduler poisoned");
        if !inner.threads.contains_key(&thread_id) {
            return Err(KernelError::InvalidParameter);
        }
        Ok(inner
            .apc_queues
            .get(&thread_id)
            .map(|queue| queue.iter().copied().collect())
            .unwrap_or_default())
    }

    pub fn pending_user_apc_count(&self, thread_id: ThreadId) -> Result<usize, KernelError> {
        let inner = self.inner.lock().expect("guest scheduler poisoned");
        if !inner.threads.contains_key(&thread_id) {
            return Err(KernelError::InvalidParameter);
        }
        Ok(inner.apc_queues.get(&thread_id).map_or(0, |queue| {
            queue.iter().filter(|apc| apc.processor_mode == 1).count()
        }))
    }

    pub fn pending_kernel_apc_count(&self, thread_id: ThreadId) -> Result<usize, KernelError> {
        let inner = self.inner.lock().expect("guest scheduler poisoned");
        if !inner.threads.contains_key(&thread_id) {
            return Err(KernelError::InvalidParameter);
        }
        Ok(inner.apc_queues.get(&thread_id).map_or(0, |queue| {
            queue.iter().filter(|apc| apc.processor_mode == 0).count()
        }))
    }

    pub fn pending_apc_count(&self, thread_id: ThreadId) -> Result<usize, KernelError> {
        let inner = self.inner.lock().expect("guest scheduler poisoned");
        if !inner.threads.contains_key(&thread_id) {
            return Err(KernelError::InvalidParameter);
        }
        Ok(inner.apc_queues.get(&thread_id).map_or(0, VecDeque::len))
    }

    /// Inserts a DPC into the target Xenon CPU queue. Higher importance values
    /// are dequeued first; equal priorities retain FIFO order.
    pub fn insert_dpc(&self, dpc: KernelDpc) -> Result<bool, KernelError> {
        if dpc.dpc_address == 0 || dpc.routine == 0 || dpc.target_cpu >= XENON_HARDWARE_THREADS {
            return Err(KernelError::InvalidParameter);
        }
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        if inner.dpc_queues.iter().any(|queue| {
            queue
                .iter()
                .any(|queued| queued.dpc_address == dpc.dpc_address)
        }) {
            return Ok(false);
        }
        let queue = &mut inner.dpc_queues[dpc.target_cpu as usize];
        let position = queue
            .iter()
            .position(|queued| queued.importance < dpc.importance);
        if let Some(index) = position {
            queue.insert(index, dpc);
        } else {
            queue.push_back(dpc);
        }
        Ok(true)
    }

    pub fn remove_dpc(&self, dpc_address: u32) -> Result<bool, KernelError> {
        if dpc_address == 0 {
            return Err(KernelError::InvalidParameter);
        }
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        for queue in &mut inner.dpc_queues {
            if let Some(index) = queue.iter().position(|dpc| dpc.dpc_address == dpc_address) {
                queue.remove(index);
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Takes the next DPC for a CPU. Execution remains the responsibility of
    /// the runtime's guest safe-point dispatcher.
    pub fn dequeue_dpc(&self, hardware_thread: u8) -> Result<Option<KernelDpc>, KernelError> {
        if hardware_thread >= XENON_HARDWARE_THREADS {
            return Err(KernelError::InvalidParameter);
        }
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        Ok(inner.dpc_queues[hardware_thread as usize].pop_front())
    }

    pub fn pending_dpc_count(&self, hardware_thread: u8) -> Result<usize, KernelError> {
        if hardware_thread >= XENON_HARDWARE_THREADS {
            return Err(KernelError::InvalidParameter);
        }
        let inner = self.inner.lock().expect("guest scheduler poisoned");
        Ok(inner.dpc_queues[hardware_thread as usize].len())
    }

    pub fn make_ready(&self, id: ThreadId) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?
            .make_ready()
    }

    /// Makes a thread eligible to run termination callbacks, overriding waits
    /// and suspension while preserving an already-running callback context.
    fn make_runnable_for_termination(&self, id: ThreadId) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        match thread.state {
            GuestThreadState::Terminated => return Err(KernelError::InvalidParameter),
            GuestThreadState::Running | GuestThreadState::Ready => return Ok(()),
            _ => {
                thread.state = GuestThreadState::Ready;
                thread.suspend_count = 0;
            }
        }
        for current in &mut inner.running {
            if *current == Some(id) {
                *current = None;
            }
        }
        Ok(())
    }

    pub fn schedule_next(&self, hardware_thread: u8) -> Result<Option<ThreadId>, KernelError> {
        let core = hardware_thread as usize;
        if core >= XENON_HARDWARE_THREADS as usize {
            return Err(KernelError::InvalidParameter);
        }
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        if let Some(current) = inner.running[core] {
            inner.recently_running.insert(current);
            return Ok(Some(current));
        }
        let last = inner.last_scheduled[core];
        let selected = inner
            .threads
            .values()
            .filter(|thread| {
                thread.state == GuestThreadState::Ready
                    && thread.affinity_mask & (1u32 << hardware_thread) != 0
            })
            .min_by(|left, right| {
                right.priority.cmp(&left.priority).then_with(|| match last {
                    Some(last_id) => (left.id <= last_id)
                        .cmp(&(right.id <= last_id))
                        .then(left.id.cmp(&right.id)),
                    None => left.id.cmp(&right.id),
                })
            })
            .map(|thread| thread.id);
        if let Some(id) = selected {
            let thread = inner.threads.get_mut(&id).expect("selected thread exists");
            thread.state = GuestThreadState::Running;
            thread.active_cpu = hardware_thread;
            inner.running[core] = Some(id);
            inner.last_scheduled[core] = Some(id);
            inner.recently_running.insert(id);
        }
        Ok(selected)
    }

    pub fn yield_thread(&self, id: ThreadId) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let core = inner
            .running
            .iter()
            .position(|current| *current == Some(id));
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        if thread.state != GuestThreadState::Running || core.is_none() {
            return Err(KernelError::InvalidParameter);
        }
        thread.state = GuestThreadState::Ready;
        inner.running[core.expect("checked above")] = None;
        Ok(())
    }

    pub fn preempt(&self, hardware_thread: u8) -> Result<Option<ThreadId>, KernelError> {
        let core = hardware_thread as usize;
        if core >= XENON_HARDWARE_THREADS as usize {
            return Err(KernelError::InvalidParameter);
        }
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        if let Some(current) = inner.running[core].take() {
            if let Some(thread) = inner.threads.get_mut(&current) {
                if thread.state == GuestThreadState::Running {
                    thread.state = GuestThreadState::Ready;
                }
            }
        }
        let last = inner.last_scheduled[core];
        let selected = inner
            .threads
            .values()
            .filter(|thread| {
                thread.state == GuestThreadState::Ready
                    && thread.affinity_mask & (1u32 << hardware_thread) != 0
            })
            .min_by(|left, right| {
                right.priority.cmp(&left.priority).then_with(|| match last {
                    Some(last_id) => (left.id <= last_id)
                        .cmp(&(right.id <= last_id))
                        .then(left.id.cmp(&right.id)),
                    None => left.id.cmp(&right.id),
                })
            })
            .map(|thread| thread.id);
        if let Some(id) = selected {
            inner
                .threads
                .get_mut(&id)
                .expect("selected thread exists")
                .state = GuestThreadState::Running;
            inner.running[core] = Some(id);
            inner.last_scheduled[core] = Some(id);
        }
        Ok(selected)
    }

    pub fn wait_thread(&self, id: ThreadId) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        if !matches!(
            thread.state,
            GuestThreadState::Ready | GuestThreadState::Running
        ) {
            return Err(KernelError::InvalidParameter);
        }
        thread.state = GuestThreadState::Waiting;
        for current in &mut inner.running {
            if *current == Some(id) {
                *current = None;
            }
        }
        Ok(())
    }

    pub fn wake_thread(&self, id: ThreadId) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        if thread.state != GuestThreadState::Waiting {
            return Err(KernelError::InvalidParameter);
        }
        thread.state = GuestThreadState::Ready;
        Ok(())
    }

    pub fn suspend_thread(&self, id: ThreadId) -> Result<u8, KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        if !matches!(
            thread.state,
            GuestThreadState::Ready | GuestThreadState::Running | GuestThreadState::Suspended
        ) {
            return Err(KernelError::InvalidParameter);
        }
        let previous = thread.suspend_count;
        thread.suspend_count = thread.suspend_count.saturating_add(1);
        thread.state = GuestThreadState::Suspended;
        for current in &mut inner.running {
            if *current == Some(id) {
                *current = None;
            }
        }
        Ok(previous)
    }

    pub fn resume_thread(&self, id: ThreadId) -> Result<u8, KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        if thread.state != GuestThreadState::Suspended || thread.suspend_count == 0 {
            return Err(KernelError::InvalidParameter);
        }
        let previous = thread.suspend_count;
        thread.suspend_count -= 1;
        if thread.suspend_count == 0 {
            thread.state = GuestThreadState::Ready;
        }
        Ok(previous)
    }

    pub fn terminate_thread(&self, id: ThreadId, status: NtStatus) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        thread.terminate(status);
        inner.apc_queues.remove(&id);
        for current in &mut inner.running {
            if *current == Some(id) {
                *current = None;
            }
        }
        Ok(())
    }

    pub fn set_priority(&self, id: ThreadId, priority: i8) -> Result<i8, KernelError> {
        let priority = priority.max(0);
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        let previous = thread.priority;
        thread.priority = priority;
        thread.base_priority = priority;
        thread.boost_amount = 0;
        Ok(previous)
    }

    pub fn set_dynamic_priority(&self, id: ThreadId, priority: i8) -> Result<i8, KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        let previous = thread.priority;
        // Xenia Canary uses the dynamic band through 17, with realtime
        // priorities at 18 and above. Remember the extra boost so its first
        // 20ms quantum decay can drain the accumulated increment.
        if thread.priority < 18 {
            let boosted = priority.max(thread.base_priority).min(17);
            if boosted > thread.priority {
                thread.priority = boosted;
                thread.boost_amount = boosted.saturating_sub(thread.base_priority);
            }
        }
        Ok(previous)
    }

    /// Applies one quantum of dynamic-priority decay, never below base priority.
    pub fn decay_priority(&self, id: ThreadId) -> Result<i8, KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        let previous = thread.priority;
        if thread.priority < 18 {
            let decrement = thread.boost_amount.saturating_add(1);
            thread.boost_amount = 0;
            thread.priority = thread
                .priority
                .saturating_sub(decrement)
                .max(thread.base_priority);
        }
        Ok(previous)
    }

    pub fn set_affinity(&self, id: ThreadId, affinity_mask: u32) -> Result<u32, KernelError> {
        if affinity_mask == 0 || affinity_mask & !((1u32 << XENON_HARDWARE_THREADS) - 1) != 0 {
            return Err(KernelError::InvalidParameter);
        }
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        let previous = thread.affinity_mask;
        thread.affinity_mask = affinity_mask;
        let evicted_cores = inner
            .running
            .iter()
            .enumerate()
            .filter_map(|(core, current)| {
                (*current == Some(id) && affinity_mask & (1u32 << core) == 0).then_some(core)
            })
            .collect::<Vec<_>>();
        for core in &evicted_cores {
            inner.running[*core] = None;
        }
        if !evicted_cores.is_empty() {
            inner.threads.get_mut(&id).expect("thread exists").state = GuestThreadState::Ready;
        }
        Ok(previous)
    }

    pub fn thread(&self, id: ThreadId) -> Option<GuestThread> {
        self.inner.lock().ok()?.threads.get(&id).cloned()
    }

    /// A thread's state and the CPU it is running on, without cloning its
    /// saved context (the per-instruction hot path only needs these two).
    pub fn state_and_cpu(&self, id: ThreadId) -> Option<(GuestThreadState, u8)> {
        self.inner
            .lock()
            .ok()?
            .threads
            .get(&id)
            .map(|thread| (thread.state, thread.active_cpu))
    }

    /// True when the thread is `Running` on `cpu`.
    pub fn thread_is_running_on(&self, id: ThreadId, cpu: u8) -> bool {
        self.state_and_cpu(id)
            .is_some_and(|(state, active)| state == GuestThreadState::Running && active == cpu)
    }

    pub fn active_cpu(&self, id: ThreadId) -> Option<u8> {
        self.inner.lock().ok()?.threads.get(&id).and_then(|thread| {
            (thread.state == GuestThreadState::Running).then_some(thread.active_cpu)
        })
    }

    pub fn save_context(&self, id: ThreadId, context: PpcState) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        thread.context = context;
        Ok(())
    }

    pub fn load_context(&self, id: ThreadId) -> Result<PpcState, KernelError> {
        self.inner
            .lock()
            .expect("guest scheduler poisoned")
            .threads
            .get(&id)
            .map(|thread| thread.context.clone())
            .ok_or(KernelError::InvalidParameter)
    }

    /// Saves the complete interpreter state, including a deferred FP exception.
    pub fn save_interpreter_state(
        &self,
        id: ThreadId,
        interpreter: &PpcInterpreter,
    ) -> Result<(), KernelError> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        thread.context = interpreter.state.clone();
        thread.pending_exception = interpreter.pending_exception();
        Ok(())
    }

    /// Restores the complete interpreter state when a guest thread is scheduled.
    pub fn load_interpreter_state(
        &self,
        id: ThreadId,
        interpreter: &mut PpcInterpreter,
    ) -> Result<(), KernelError> {
        let inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get(&id)
            .ok_or(KernelError::InvalidParameter)?;
        interpreter.state = thread.context.clone();
        interpreter.restore_pending_exception(thread.pending_exception);
        Ok(())
    }

    pub fn tls_value(&self, id: ThreadId, slot: u32) -> Option<u32> {
        if slot >= KERNEL_TLS_SLOT_COUNT {
            return None;
        }
        let inner = self.inner.lock().ok()?;
        let thread = inner.threads.get(&id)?;
        Some(*thread.tls_values.get(&slot).unwrap_or(&0))
    }

    pub fn set_tls_value(&self, id: ThreadId, slot: u32, value: u32) -> Result<bool, KernelError> {
        if slot >= KERNEL_TLS_SLOT_COUNT {
            return Ok(false);
        }
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        let thread = inner
            .threads
            .get_mut(&id)
            .ok_or(KernelError::InvalidParameter)?;
        thread.tls_values.insert(slot, value);
        Ok(true)
    }

    pub fn clear_tls_value(&self, slot: u32) {
        if let Ok(mut inner) = self.inner.lock() {
            for thread in inner.threads.values_mut() {
                thread.tls_values.remove(&slot);
            }
        }
    }

    pub fn take_recently_running_threads(&self) -> Vec<ThreadId> {
        let mut inner = self.inner.lock().expect("guest scheduler poisoned");
        inner.recently_running.drain().collect()
    }

    pub fn running_thread(&self, hardware_thread: u8) -> Result<Option<ThreadId>, KernelError> {
        self.inner
            .lock()
            .map(|inner| {
                inner
                    .running
                    .get(hardware_thread as usize)
                    .copied()
                    .flatten()
            })
            .map_err(|_| KernelError::InvalidParameter)
            .and_then(|current| {
                if hardware_thread < XENON_HARDWARE_THREADS {
                    Ok(current)
                } else {
                    Err(KernelError::InvalidParameter)
                }
            })
    }

    pub fn ready_count(&self) -> usize {
        self.inner
            .lock()
            .map(|inner| {
                inner
                    .threads
                    .values()
                    .filter(|thread| thread.state == GuestThreadState::Ready)
                    .count()
            })
            .unwrap_or_default()
    }
}

pub type KernelCall = Arc<dyn Fn(&[u64]) -> Result<u64, NtStatus> + Send + Sync>;
pub type ContextualKernelCall =
    Arc<dyn Fn(KernelCallContext, &[u64]) -> Result<u64, NtStatus> + Send + Sync>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KernelCallContext {
    pub process_id: u32,
    pub thread_id: ThreadId,
}

/// Width of a guest PowerPC call argument as described by the export ABI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PpcArgumentWidth {
    U32,
    U64,
}

/// Failure while reading a guest call's register or stack argument window.
#[derive(Debug, Eq, PartialEq)]
pub enum PpcCallArgumentError<E> {
    AddressOverflow,
    GuestMemory(E),
}

/// Reads arguments using Xenia's Xenon PPC shim ABI: r3-r10 hold the first
/// eight arguments; subsequent arguments occupy 8-byte slots beginning at
/// r1 + 0x54. Stack slots are big-endian and preserve the declared width.
pub fn collect_ppc_call_arguments<M: GuestMemoryAccess>(
    context: &PpcState,
    memory: &M,
    widths: &[PpcArgumentWidth],
) -> Result<Vec<u64>, PpcCallArgumentError<M::Error>> {
    let mut arguments = Vec::with_capacity(widths.len());
    for (index, width) in widths.iter().copied().enumerate() {
        let value = if index < 8 {
            context.gpr[index + 3]
        } else {
            let stack_index =
                u32::try_from(index - 8).map_err(|_| PpcCallArgumentError::AddressOverflow)?;
            let offset = stack_index
                .checked_mul(8)
                .and_then(|offset| offset.checked_add(0x54))
                .ok_or(PpcCallArgumentError::AddressOverflow)?;
            let address = (context.gpr[1] as u32)
                .checked_add(offset)
                .ok_or(PpcCallArgumentError::AddressOverflow)?;
            match width {
                PpcArgumentWidth::U32 => memory
                    .read_u32_be(GuestAddress(address))
                    .map(u64::from)
                    .map_err(PpcCallArgumentError::GuestMemory)?,
                PpcArgumentWidth::U64 => memory
                    .read_u64_be(GuestAddress(address))
                    .map_err(PpcCallArgumentError::GuestMemory)?,
            }
        };
        arguments.push(match width {
            PpcArgumentWidth::U32 => value as u32 as u64,
            PpcArgumentWidth::U64 => value,
        });
    }
    Ok(arguments)
}

#[derive(Default, Clone)]
pub struct KernelExportTable {
    exports: Arc<Mutex<HashMap<String, KernelCall>>>,
    syscalls: Arc<Mutex<HashMap<u32, KernelCall>>>,
    contextual_syscalls: Arc<Mutex<HashMap<u32, ContextualKernelCall>>>,
}

impl KernelExportTable {
    pub fn register(&self, name: impl Into<String>, call: KernelCall) -> Result<(), KernelError> {
        let name = name.into();
        if name.is_empty() {
            return Err(KernelError::InvalidParameter);
        }
        let mut exports = self.exports.lock().expect("kernel export table poisoned");
        if exports.contains_key(&name) {
            return Err(KernelError::DuplicateExport);
        }
        exports.insert(name, call);
        Ok(())
    }
    pub fn contains(&self, name: &str) -> bool {
        self.exports.lock().is_ok_and(|map| map.contains_key(name))
    }
    pub fn dispatch(&self, name: &str, arguments: &[u64]) -> Result<u64, NtStatus> {
        let call = self
            .exports
            .lock()
            .map_err(|_| STATUS_NOT_SUPPORTED)?
            .get(name)
            .cloned()
            .ok_or(STATUS_NOT_SUPPORTED)?;
        call(arguments)
    }

    /// Binds an emulator-internal syscall key to a native Rust kernel shim.
    pub fn register_syscall(&self, syscall_id: u32, call: KernelCall) -> Result<(), KernelError> {
        let mut syscalls = self.syscalls.lock().expect("kernel syscall table poisoned");
        let contextual = self
            .contextual_syscalls
            .lock()
            .expect("contextual kernel syscall table poisoned");
        if syscalls.contains_key(&syscall_id) || contextual.contains_key(&syscall_id) {
            return Err(KernelError::DuplicateSyscall);
        }
        syscalls.insert(syscall_id, call);
        Ok(())
    }

    /// Registers a shim that requires the currently executing guest process/thread.
    pub fn register_contextual_syscall(
        &self,
        syscall_id: u32,
        call: ContextualKernelCall,
    ) -> Result<(), KernelError> {
        let syscalls = self.syscalls.lock().expect("kernel syscall table poisoned");
        let mut contextual = self
            .contextual_syscalls
            .lock()
            .expect("contextual kernel syscall table poisoned");
        if syscalls.contains_key(&syscall_id) || contextual.contains_key(&syscall_id) {
            return Err(KernelError::DuplicateSyscall);
        }
        contextual.insert(syscall_id, call);
        Ok(())
    }

    /// Binds a process/thread-aware function export and marks it implemented.
    pub fn bind_contextual_export(
        &self,
        registry: &KernelModuleRegistry,
        module_name: &str,
        symbol: &KernelImportSymbol,
        call: ContextualKernelCall,
    ) -> Result<KernelExportDescriptor, KernelError> {
        let descriptor = registry.resolve(module_name, symbol)?;
        if descriptor.kind != KernelExportKind::Function {
            return Err(KernelError::ObjectTypeMismatch);
        }
        self.register_contextual_syscall(descriptor.syscall_id, call)?;
        registry.set_implemented(module_name, symbol, true)
    }

    /// Binds a function export from the canonical module registry to a Rust
    /// shim and marks that symbol as implemented.
    pub fn bind_export(
        &self,
        registry: &KernelModuleRegistry,
        module_name: &str,
        symbol: &KernelImportSymbol,
        call: KernelCall,
    ) -> Result<KernelExportDescriptor, KernelError> {
        let descriptor = registry.resolve(module_name, symbol)?;
        if descriptor.kind != KernelExportKind::Function {
            return Err(KernelError::ObjectTypeMismatch);
        }
        self.register_syscall(descriptor.syscall_id, call)?;
        registry.set_implemented(module_name, symbol, true)
    }

    pub fn dispatch_syscall(&self, syscall_id: u32, arguments: &[u64]) -> Result<u64, NtStatus> {
        let call = self
            .syscalls
            .lock()
            .map_err(|_| STATUS_NOT_SUPPORTED)?
            .get(&syscall_id)
            .cloned()
            .ok_or(STATUS_NOT_SUPPORTED)?;
        call(arguments)
    }

    pub fn dispatch_syscall_with_context(
        &self,
        context: KernelCallContext,
        syscall_id: u32,
        arguments: &[u64],
    ) -> Result<u64, NtStatus> {
        let call = self
            .contextual_syscalls
            .lock()
            .map_err(|_| STATUS_NOT_SUPPORTED)?
            .get(&syscall_id)
            .cloned();
        match call {
            Some(call) => call(context, arguments),
            None => self.dispatch_syscall(syscall_id, arguments),
        }
    }
}

/// Top-level Rust kernel runtime that composes process, thread, dispatcher,
/// module-export and syscall services. Guest PPC context execution is connected
/// separately by the processor integration layer.
#[derive(Clone, Copy, Debug)]
struct GuestObjectBinding {
    process_id: u32,
    address: GuestAddress,
    thread_id: Option<ThreadId>,
}

fn initialized_dispatcher_header(
    address: GuestAddress,
    object_type: u8,
    signal_state: i32,
) -> Result<GuestDispatcherHeader, KernelError> {
    let list_head = address
        .0
        .checked_add(8)
        .ok_or(KernelError::InvalidParameter)?;
    Ok(GuestDispatcherHeader {
        object_type,
        signal_state,
        wait_list_forward: list_head,
        wait_list_backward: list_head,
        ..GuestDispatcherHeader::default()
    })
}

fn kernel_error_status(error: KernelError) -> NtStatus {
    match error {
        KernelError::InvalidHandle => STATUS_INVALID_HANDLE,
        KernelError::ObjectTypeMismatch => STATUS_OBJECT_TYPE_MISMATCH,
        KernelError::InvalidParameter => STATUS_INVALID_PARAMETER,
        KernelError::SemaphoreLimitExceeded => STATUS_TOO_MANY_POSTS,
        _ => STATUS_NOT_SUPPORTED,
    }
}

fn update_guest_event_at(
    objects: &ObjectTable,
    processes: &ProcessTable,
    bindings: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    process_id: u32,
    address: GuestAddress,
    set: bool,
    priority_increment: u8,
) -> Result<bool, NtStatus> {
    let (handle, binding) = {
        let bindings = bindings.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
        let mut matches = bindings
            .iter()
            .filter(|(_, binding)| binding.process_id == process_id && binding.address == address);
        let (handle, binding) = matches.next().ok_or(STATUS_INVALID_HANDLE)?;
        if matches.next().is_some() {
            return Err(STATUS_INVALID_PARAMETER);
        }
        (*handle, *binding)
    };
    let mut header = processes
        .read_dispatcher_header(binding.process_id, binding.address)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    processes
        .write_dispatcher_header(binding.process_id, binding.address, header)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let previous_increment = objects.event_priority_increment(handle).unwrap_or(0);
    let previous = if set {
        objects
            .set_event_with_priority(handle, priority_increment)
            .map_err(kernel_error_status)?
    } else {
        objects.reset_event(handle).map_err(kernel_error_status)?
    };
    header.signal_state = i32::from(set);
    if processes
        .write_dispatcher_header(binding.process_id, binding.address, header)
        .is_err()
    {
        if set && !previous {
            let _ = objects.set_event_with_priority(handle, previous_increment);
            let _ = objects.reset_event(handle);
        } else if !set && previous {
            let _ = objects.set_event_with_priority(handle, previous_increment);
        }
        return Err(STATUS_INVALID_PARAMETER);
    }
    Ok(previous)
}

/// KAPC images for I/O completion routines queued by NtReadFile/NtWriteFile. The guest APC
/// dispatcher reads the KAPC back from guest memory, so each queued completion needs a real
/// 40-byte image; slots are recycled once the APC has been dispatched.
#[derive(Default)]
struct IoApcSlots {
    free: Vec<(u32, u32)>,
    owned: std::collections::HashSet<(u32, u32)>,
}

const STATUS_INSUFFICIENT_RESOURCES: NtStatus = 0xC000_009Au32 as i32;
const IO_APC_SLOT_SIZE: u32 = 64;
const IO_APC_SLOTS_PER_PAGE: u32 = 4096 / IO_APC_SLOT_SIZE;
const IO_APC_SLOT_LIMIT: usize = 4096;

impl IoApcSlots {
    fn take(&mut self, processes: &ProcessTable, process_id: u32) -> Result<u32, NtStatus> {
        if let Some(index) = self.free.iter().position(|(owner, _)| *owner == process_id) {
            return Ok(self.free.swap_remove(index).1);
        }
        if self.owned.len() + IO_APC_SLOTS_PER_PAGE as usize > IO_APC_SLOT_LIMIT {
            return Err(STATUS_INSUFFICIENT_RESOURCES);
        }
        let base = processes
            .allocate_memory(process_id, None, 4096, 4096, MemoryPermissions::READ_WRITE)
            .map_err(|_| STATUS_INSUFFICIENT_RESOURCES)?;
        for slot in 0..IO_APC_SLOTS_PER_PAGE {
            self.owned
                .insert((process_id, base.0 + slot * IO_APC_SLOT_SIZE));
        }
        for slot in 1..IO_APC_SLOTS_PER_PAGE {
            self.free
                .push((process_id, base.0 + slot * IO_APC_SLOT_SIZE));
        }
        Ok(base.0)
    }

    fn release(&mut self, process_id: u32, address: u32) {
        let key = (process_id, address);
        if self.owned.contains(&key) && !self.free.contains(&key) {
            self.free.push(key);
        }
    }
}

/// Queues the completion routine of a finished NtReadFile/NtWriteFile on the calling thread,
/// as Canary does: `routine(context, io_status_block, 0)`, only when a context was supplied.
#[allow(clippy::too_many_arguments)]
fn queue_io_completion_apc(
    processes: &ProcessTable,
    scheduler: &GuestScheduler,
    bindings: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    slots: &Mutex<IoApcSlots>,
    objects: &ObjectTable,
    context: KernelCallContext,
    routine: u32,
    apc_context: u32,
    status_pointer: u32,
) -> Result<(), NtStatus> {
    let routine = routine & !1;
    if routine == 0 || apc_context == 0 {
        return Ok(());
    }
    let thread_address = bindings
        .lock()
        .map_err(|_| STATUS_NOT_SUPPORTED)?
        .values()
        .find(|binding| {
            binding.process_id == context.process_id && binding.thread_id == Some(context.thread_id)
        })
        .map(|binding| binding.address.0)
        .ok_or(STATUS_INVALID_PARAMETER)?;
    let address = slots
        .lock()
        .map_err(|_| STATUS_NOT_SUPPORTED)?
        .take(processes, context.process_id)?;
    let image = GuestApc {
        object_type: GuestObjectType::Apc as u16,
        processor_mode: 1,
        enqueued: 1,
        thread: thread_address,
        list_entry: GuestListEntry {
            forward: address + 8,
            backward: address + 8,
        },
        kernel_routine: APC_DUMMY_KERNEL_ROUTINE,
        rundown_routine: 0,
        normal_routine: routine,
        normal_context: apc_context,
        argument1: status_pointer,
        argument2: 0,
    };
    let release = |slots: &Mutex<IoApcSlots>| {
        if let Ok(mut slots) = slots.lock() {
            slots.release(context.process_id, address);
        }
    };
    if processes
        .write_guest_bytes(context.process_id, GuestAddress(address), &image.encode())
        .is_err()
    {
        release(slots);
        return Err(STATUS_INVALID_PARAMETER);
    }
    let queued = KernelApc {
        apc_address: address,
        thread_id: context.thread_id,
        kernel_routine: APC_DUMMY_KERNEL_ROUTINE,
        rundown_routine: 0,
        normal_routine: routine,
        normal_context: apc_context,
        argument1: status_pointer,
        argument2: 0,
        processor_mode: 1,
    };
    match scheduler.insert_apc(queued) {
        Ok(true) => {
            objects.notify_waiters();
            Ok(())
        }
        Ok(false) => {
            release(slots);
            Ok(())
        }
        Err(error) => {
            release(slots);
            Err(kernel_error_status(error))
        }
    }
}

fn guest_object_binding_at(
    bindings: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    process_id: u32,
    address: GuestAddress,
) -> Result<(Handle, GuestObjectBinding), NtStatus> {
    let bindings = bindings.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
    let mut matches = bindings
        .iter()
        .filter(|(_, binding)| binding.process_id == process_id && binding.address == address);
    let (handle, binding) = matches.next().ok_or(STATUS_INVALID_HANDLE)?;
    if matches.next().is_some() {
        return Err(STATUS_INVALID_PARAMETER);
    }
    Ok((*handle, *binding))
}

fn preflight_guest_thread_state_for(
    processes: &ProcessTable,
    bindings: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    thread_id: ThreadId,
) -> Result<(), KernelError> {
    let binding = bindings
        .lock()
        .expect("guest object bindings poisoned")
        .values()
        .find(|binding| binding.thread_id == Some(thread_id))
        .copied();
    if let Some(binding) = binding {
        let bytes =
            processes.read_guest_bytes(binding.process_id, binding.address, GUEST_KTHREAD_SIZE)?;
        processes.write_guest_bytes(binding.process_id, binding.address, &bytes)?;
    }
    Ok(())
}

fn sync_guest_thread_state_for(
    processes: &ProcessTable,
    scheduler: &GuestScheduler,
    bindings: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    thread_id: ThreadId,
) -> Result<(), KernelError> {
    let thread = scheduler
        .thread(thread_id)
        .ok_or(KernelError::InvalidParameter)?;
    let binding = bindings
        .lock()
        .expect("guest object bindings poisoned")
        .values()
        .find(|binding| binding.thread_id == Some(thread_id))
        .copied();
    let Some(binding) = binding else {
        return Ok(());
    };
    let bytes =
        processes.read_guest_bytes(binding.process_id, binding.address, GUEST_KTHREAD_SIZE)?;
    let mut guest_thread = GuestKThread::decode(&bytes)?;
    guest_thread.set_priority(thread.priority as u8);
    guest_thread.set_base_priority(thread.base_priority as u8);
    guest_thread.set_base_priority_copy(thread.base_priority as u8);
    guest_thread.set_current_cpu(thread.active_cpu);
    match thread.state {
        GuestThreadState::Initialized => {
            guest_thread.set_thread_state(GuestKThreadState::Initialized);
            guest_thread.set_suspend_count(thread.suspend_count);
        }
        GuestThreadState::Ready => {
            guest_thread.set_thread_state(GuestKThreadState::Ready);
            guest_thread.set_suspend_count(thread.suspend_count);
        }
        GuestThreadState::Running => {
            guest_thread.set_thread_state(GuestKThreadState::Running);
            guest_thread.set_suspend_count(thread.suspend_count);
        }
        GuestThreadState::Waiting => {
            guest_thread.set_thread_state(GuestKThreadState::Waiting);
            guest_thread.set_suspend_count(thread.suspend_count);
        }
        GuestThreadState::Suspended => {
            guest_thread.set_thread_state(GuestKThreadState::Waiting);
            guest_thread.set_suspend_count(thread.suspend_count);
        }
        GuestThreadState::Terminated => {
            guest_thread.set_thread_state(GuestKThreadState::Terminated);
            guest_thread.set_suspend_count(0);
            if let Some(status) = thread.exit_status {
                guest_thread.set_exit_status(status);
            }
        }
    }
    processes.write_guest_bytes(binding.process_id, binding.address, &guest_thread.encode())
}

fn abandon_guest_mutants_for_thread(
    objects: &ObjectTable,
    processes: &ProcessTable,
    bindings: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    process_id: u32,
    thread_id: ThreadId,
) -> Result<usize, KernelError> {
    let candidates = bindings
        .lock()
        .expect("guest object bindings poisoned")
        .iter()
        .filter_map(|(handle, binding)| {
            (binding.process_id == process_id && binding.thread_id.is_none())
                .then_some((*handle, *binding))
        })
        .collect::<Vec<_>>();
    let mut owned_mutants = Vec::new();
    for (handle, binding) in candidates {
        let header = processes.read_dispatcher_header(binding.process_id, binding.address)?;
        if header.object_type != GuestObjectType::Mutant as u8 {
            continue;
        }
        if objects.mutant_state(handle)?.0 == Some(thread_id) {
            let bytes = processes.read_guest_bytes(
                binding.process_id,
                binding.address,
                crate::kernel_abi::GUEST_KMUTANT_SIZE,
            )?;
            let mutant = GuestKMutant::decode(&bytes)?;
            processes.write_guest_bytes(binding.process_id, binding.address, &bytes)?;
            owned_mutants.push((binding, mutant));
        }
    }

    let abandoned_count = objects.abandon_mutants_owned_by(thread_id);
    for (binding, mut mutant) in owned_mutants {
        mutant.set_owner(0);
        mutant.set_abandoned(true);
        let mut header = mutant.dispatcher_header()?;
        header.signal_state = 1;
        mutant.set_dispatcher_header(header);
        processes.write_guest_bytes(binding.process_id, binding.address, &mutant.encode())?;
    }
    Ok(abandoned_count)
}

fn terminate_guest_thread_for_runtime(
    objects: &ObjectTable,
    processes: &ProcessTable,
    scheduler: &GuestScheduler,
    bindings: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    thread_id: ThreadId,
    status: NtStatus,
) -> Result<(), KernelError> {
    let process_id = processes
        .thread_owner(thread_id)
        .ok_or(KernelError::InvalidHandle)?;
    preflight_guest_thread_state_for(processes, bindings, thread_id)?;
    let thread_objects = bindings
        .lock()
        .expect("guest object bindings poisoned")
        .iter()
        .filter_map(|(handle, binding)| {
            (binding.process_id == process_id && binding.thread_id == Some(thread_id))
                .then_some((*handle, *binding))
        })
        .collect::<Vec<_>>();
    for (_, binding) in &thread_objects {
        let header = processes.read_dispatcher_header(binding.process_id, binding.address)?;
        processes.write_dispatcher_header(binding.process_id, binding.address, header)?;
    }
    let thread_address = thread_objects
        .iter()
        .find(|(_, binding)| binding.thread_id == Some(thread_id))
        .map(|(_, binding)| binding.address.0);
    let queued_apcs = scheduler.queued_apcs(thread_id)?;
    let mut guest_apcs = Vec::with_capacity(queued_apcs.len());
    for apc in queued_apcs {
        let address = GuestAddress(apc.apc_address);
        let bytes =
            processes.read_guest_bytes(process_id, address, crate::kernel_abi::GUEST_APC_SIZE)?;
        let mut guest_apc = GuestApc::decode(&bytes)?;
        if guest_apc.object_type != GuestObjectType::Apc as u16
            || guest_apc.enqueued == 0
            || thread_address.is_some_and(|address| guest_apc.thread != address)
        {
            return Err(KernelError::InvalidParameter);
        }
        guest_apc.enqueued = 0;
        let list = apc
            .apc_address
            .checked_add(8)
            .ok_or(KernelError::InvalidParameter)?;
        guest_apc.list_entry = GuestListEntry {
            forward: list,
            backward: list,
        };
        guest_apcs.push((address, bytes, guest_apc.encode()));
    }
    // Clear guest APC linkage before the scheduler drops its host queue. If a
    // guest write fails, restore every earlier record and leave the thread live.
    for (written, (address, _, cleared)) in guest_apcs.iter().enumerate() {
        if let Err(error) = processes.write_guest_bytes(process_id, *address, cleared) {
            for (rollback_address, rollback_bytes, _) in guest_apcs[..written].iter().rev() {
                let _ = processes.write_guest_bytes(process_id, *rollback_address, rollback_bytes);
            }
            return Err(error);
        }
    }
    if let Err(error) =
        abandon_guest_mutants_for_thread(objects, processes, bindings, process_id, thread_id)
    {
        for (address, original, _) in guest_apcs.iter().rev() {
            let _ = processes.write_guest_bytes(process_id, *address, original);
        }
        return Err(error);
    }
    if let Err(error) = scheduler.terminate_thread(thread_id, status) {
        for (address, original, _) in guest_apcs.iter().rev() {
            let _ = processes.write_guest_bytes(process_id, *address, original);
        }
        return Err(error);
    }
    sync_guest_thread_state_for(processes, scheduler, bindings, thread_id)?;
    for (handle, binding) in thread_objects {
        objects.terminate_thread_object(handle)?;
        let mut header = processes.read_dispatcher_header(binding.process_id, binding.address)?;
        header.signal_state = 1;
        processes.write_dispatcher_header(binding.process_id, binding.address, header)?;
    }
    processes.detach_thread(process_id, thread_id)?;
    Ok(())
}

fn nt_timeout_from_guest(
    processes: &ProcessTable,
    clock: &KernelClock,
    process_id: u32,
    timeout_address: u32,
) -> Result<Option<Duration>, NtStatus> {
    if timeout_address == 0 {
        return Ok(None);
    }
    let bytes = processes
        .read_guest_bytes(process_id, GuestAddress(timeout_address), 8)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let raw = i64::from_be_bytes(bytes.try_into().map_err(|_| STATUS_INVALID_PARAMETER)?);
    if raw == 0 {
        return Ok(Some(Duration::ZERO));
    }
    let ticks_100ns = if raw < 0 {
        raw.unsigned_abs()
    } else {
        let now_ticks = clock.system_time_100ns() as u128;
        let target_ticks = raw as u128;
        if target_ticks <= now_ticks {
            return Ok(Some(Duration::ZERO));
        }
        (target_ticks - now_ticks).min(u64::MAX as u128) as u64
    };
    let duration = Duration::from_nanos(ticks_100ns.saturating_mul(100));
    Ok(Some(clock.scale_duration(duration)))
}

struct GuestWaitContext<'a> {
    objects: &'a ObjectTable,
    processes: &'a ProcessTable,
    scheduler: &'a GuestScheduler,
    bindings: &'a Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    process_id: u32,
    thread_id: ThreadId,
    cooperative: Option<&'a CooperativeWaits>,
}

/// Waits that do not block the host. A guest thread that cannot proceed asks to retry its
/// system call: the call is polled (zero timeout), and if it would block the thread's PC and
/// registers are restored to the `sc` and the thread yields, so the other guest threads run.
/// The deadline is kept in guest ticks (instructions plus credited time), not host time.
#[derive(Clone, Default)]
struct CooperativeWaits {
    enabled: Arc<AtomicBool>,
    deadlines: Arc<Mutex<HashMap<ThreadId, u64>>>,
    retry: Arc<Mutex<std::collections::HashSet<ThreadId>>>,
    ticks: Arc<AtomicU64>,
}

impl CooperativeWaits {
    fn active(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    /// The tick at which a wait that began now with `timeout` ends; the first call for a
    /// thread fixes it, retries reuse it. `None` for an infinite wait.
    fn deadline(&self, thread: ThreadId, timeout: Option<Duration>) -> Option<u64> {
        let timeout = timeout?;
        let now = self.ticks.load(Ordering::Acquire);
        let span = (timeout.as_nanos() * XENON_TIME_BASE_HZ as u128 / 1_000_000_000)
            .min(u64::MAX as u128) as u64;
        let mut deadlines = self.deadlines.lock().expect("wait deadlines poisoned");
        Some(*deadlines.entry(thread).or_insert(now.saturating_add(span)))
    }

    fn expired(&self, deadline: Option<u64>) -> bool {
        deadline.is_some_and(|deadline| self.ticks.load(Ordering::Acquire) >= deadline)
    }

    fn finish(&self, thread: ThreadId) {
        self.deadlines
            .lock()
            .expect("wait deadlines poisoned")
            .remove(&thread);
    }

    fn request_retry(&self, thread: ThreadId) {
        self.retry
            .lock()
            .expect("wait retry set poisoned")
            .insert(thread);
    }

    fn take_retry(&self, thread: ThreadId) -> bool {
        self.retry
            .lock()
            .expect("wait retry set poisoned")
            .remove(&thread)
    }
}

fn guest_kernel_apcs_enabled(
    processes: &ProcessTable,
    bindings: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    process_id: u32,
    thread_id: ThreadId,
) -> Result<bool, NtStatus> {
    let address = bindings
        .lock()
        .map_err(|_| STATUS_NOT_SUPPORTED)?
        .values()
        .find(|binding| binding.process_id == process_id && binding.thread_id == Some(thread_id))
        .map(|binding| binding.address);
    let Some(address) = address else {
        return Ok(true);
    };
    let bytes = processes
        .read_guest_bytes(process_id, address, GUEST_KTHREAD_SIZE)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let guest_thread = GuestKThread::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
    Ok(guest_thread.apc_disable_count() >= 0)
}

fn apply_guest_wait_priority_boost(
    context: GuestWaitContext<'_>,
    handles: &[Handle],
    wait_all: bool,
    result: WaitResult,
) -> Result<(), NtStatus> {
    let GuestWaitContext {
        objects,
        processes,
        scheduler,
        bindings,
        process_id,
        thread_id,
        cooperative: _,
    } = context;
    if !matches!(
        result,
        WaitResult::Signaled(_) | WaitResult::UserApc | WaitResult::KernelApc
    ) {
        return Ok(());
    }
    let increment = if wait_all || !matches!(result, WaitResult::Signaled(_)) {
        handles
            .iter()
            .filter_map(|handle| objects.event_priority_increment(*handle).ok())
            .max()
            .unwrap_or(0)
    } else if let WaitResult::Signaled(index) = result {
        handles
            .get(index)
            .and_then(|handle| objects.event_priority_increment(*handle).ok())
            .unwrap_or(0)
    } else {
        0
    };
    if increment == 0 {
        return Ok(());
    }
    let address = bindings
        .lock()
        .map_err(|_| STATUS_NOT_SUPPORTED)?
        .values()
        .find(|binding| binding.process_id == process_id && binding.thread_id == Some(thread_id))
        .map(|binding| binding.address);
    let Some(address) = address else {
        return Ok(());
    };
    let bytes = processes
        .read_guest_bytes(process_id, address, GUEST_KTHREAD_SIZE)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let guest_thread = GuestKThread::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
    if guest_thread.priority_decrement() != 0 || guest_thread.boost_disabled() != 0 {
        return Ok(());
    }
    let current = guest_thread.priority();
    let base = if guest_thread.base_priority() == 0 {
        current
    } else {
        guest_thread.base_priority()
    };
    // Xenia Canary reserves priorities 18 and above for realtime threads.
    // Guest maximum dynamic priority may further constrain the boost.
    if current >= 18 || base >= 18 {
        return Ok(());
    }
    let cap = if guest_thread.max_dynamic_priority() == 0 {
        17
    } else {
        guest_thread.max_dynamic_priority().min(17)
    };
    let boosted = base.saturating_add(increment).min(cap);
    if boosted <= current {
        return Ok(());
    }
    scheduler
        .set_dynamic_priority(thread_id, boosted as i8)
        .map_err(kernel_error_status)?;
    sync_guest_thread_state_for(processes, scheduler, bindings, thread_id)
        .map_err(kernel_error_status)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn update_guest_wait_fields(
    processes: &ProcessTable,
    bindings: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    process_id: u32,
    thread_id: ThreadId,
    wait_result: NtStatus,
    wait_irql: u8,
    processor_mode: u8,
    wait_reason: u8,
    wait_next: bool,
    alertable: bool,
    wait_blocks: u32,
) -> Result<(), NtStatus> {
    let binding = bindings
        .lock()
        .map_err(|_| STATUS_NOT_SUPPORTED)?
        .values()
        .find(|binding| binding.process_id == process_id && binding.thread_id == Some(thread_id))
        .copied();
    let Some(binding) = binding else {
        return Ok(());
    };
    let bytes = processes
        .read_guest_bytes(process_id, binding.address, GUEST_KTHREAD_SIZE)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let mut thread = GuestKThread::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
    thread.set_wait_result(wait_result);
    thread.set_wait_irql(wait_irql);
    thread.set_processor_mode(processor_mode);
    thread.set_wait_reason(wait_reason);
    thread.set_wait_next(wait_next);
    thread.set_alertable(alertable);
    thread.set_wait_blocks(wait_blocks);
    processes
        .write_guest_bytes(process_id, binding.address, &thread.encode())
        .map_err(|_| STATUS_INVALID_PARAMETER)
}

fn wait_result_status(result: WaitResult) -> NtStatus {
    match result {
        WaitResult::Signaled(_) => STATUS_SUCCESS,
        WaitResult::Abandoned(index) => STATUS_ABANDONED_WAIT_0.wrapping_add(index as i32),
        WaitResult::Timeout => STATUS_TIMEOUT,
        WaitResult::KernelApc => STATUS_KERNEL_APC,
        WaitResult::UserApc => STATUS_USER_APC,
        WaitResult::Terminated => STATUS_THREAD_IS_TERMINATING,
    }
}

#[allow(clippy::too_many_arguments)]
fn wait_guest_objects_at(
    context: GuestWaitContext<'_>,
    addresses: &[GuestAddress],
    wait_all: bool,
    timeout: Option<Duration>,
    alertable: bool,
    user_mode: bool,
    wait_reason: u8,
    wait_irql: u8,
    wait_block_array: u32,
) -> Result<WaitResult, NtStatus> {
    let GuestWaitContext {
        objects,
        processes,
        scheduler,
        bindings,
        process_id,
        thread_id,
        cooperative,
    } = context;
    if addresses.is_empty() || addresses.len() > 64 {
        return Err(STATUS_INVALID_PARAMETER);
    }
    let mut guest_objects = Vec::with_capacity(addresses.len());
    let mut handles = Vec::with_capacity(addresses.len());
    let mut has_mutant = false;
    for address in addresses {
        let (handle, binding) = guest_object_binding_at(bindings, process_id, *address)?;
        if processes
            .thread_owner(thread_id)
            .is_some_and(|owner| owner != process_id)
        {
            return Err(STATUS_INVALID_HANDLE);
        }
        if handles.contains(&handle) {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let header = processes
            .read_dispatcher_header(binding.process_id, binding.address)
            .map_err(|_| STATUS_INVALID_PARAMETER)?;
        if header.object_type == GuestObjectType::Mutant as u8 {
            has_mutant = true;
            let mutant_bytes = processes
                .read_guest_bytes(
                    binding.process_id,
                    binding.address,
                    crate::kernel_abi::GUEST_KMUTANT_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            GuestKMutant::decode(&mutant_bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            processes
                .write_guest_bytes(binding.process_id, binding.address, &mutant_bytes)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
        } else {
            processes
                .write_dispatcher_header(binding.process_id, binding.address, header)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
        }
        handles.push(handle);
        guest_objects.push((handle, binding));
    }

    let current_thread_address = if has_mutant {
        Some(
            bindings
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .values()
                .find(|binding| {
                    binding.process_id == process_id && binding.thread_id == Some(thread_id)
                })
                .map(|binding| binding.address)
                .ok_or(STATUS_INVALID_HANDLE)?,
        )
    } else {
        None
    };
    update_guest_wait_fields(
        processes,
        bindings,
        process_id,
        thread_id,
        STATUS_PENDING,
        wait_irql,
        u8::from(user_mode),
        wait_reason,
        true,
        alertable,
        wait_block_array,
    )?;
    let scheduled_thread = scheduler.thread(thread_id).is_some();
    if scheduled_thread {
        preflight_guest_thread_state_for(processes, bindings, thread_id)
            .map_err(kernel_error_status)?;
        scheduler
            .wait_thread(thread_id)
            .map_err(kernel_error_status)?;
        sync_guest_thread_state_for(processes, scheduler, bindings, thread_id)
            .map_err(kernel_error_status)?;
    }
    let kernel_apc_enabled = if alertable {
        guest_kernel_apcs_enabled(processes, bindings, process_id, thread_id)?
    } else {
        false
    };
    // Cooperative mode polls (zero timeout) and leaves the real timeout to the retries.
    let cooperative = cooperative.filter(|waits| waits.active());
    let deadline = cooperative.and_then(|waits| waits.deadline(thread_id, timeout));
    let timeout = if cooperative.is_some() {
        Some(Duration::ZERO)
    } else {
        timeout
    };
    let wait_result =
        objects.wait_many_interruptible_with_status(&handles, thread_id, wait_all, timeout, || {
            if scheduler
                .thread(thread_id)
                .is_some_and(|thread| thread.state == GuestThreadState::Terminated)
            {
                Some(WaitResult::Terminated)
            } else if !alertable {
                None
            } else if kernel_apc_enabled
                && scheduler.pending_kernel_apc_count(thread_id).unwrap_or(0) != 0
            {
                Some(WaitResult::KernelApc)
            } else if user_mode && scheduler.pending_user_apc_count(thread_id).unwrap_or(0) != 0 {
                Some(WaitResult::UserApc)
            } else {
                None
            }
        });
    let result = wait_result.map_err(kernel_error_status)?;
    if let Some(waits) = cooperative {
        if result == WaitResult::Timeout && !waits.expired(deadline) {
            waits.request_retry(thread_id);
        } else {
            waits.finish(thread_id);
        }
    }
    apply_guest_wait_priority_boost(
        GuestWaitContext {
            objects,
            processes,
            scheduler,
            bindings,
            process_id,
            thread_id,
            cooperative: None,
        },
        &handles,
        wait_all,
        result,
    )?;
    if scheduled_thread {
        if result != WaitResult::Terminated {
            scheduler
                .wake_thread(thread_id)
                .map_err(kernel_error_status)?;
        }
        sync_guest_thread_state_for(processes, scheduler, bindings, thread_id)
            .map_err(kernel_error_status)?;
    }
    update_guest_wait_fields(
        processes,
        bindings,
        process_id,
        thread_id,
        wait_result_status(result),
        wait_irql,
        u8::from(user_mode),
        wait_reason,
        false,
        false,
        0,
    )?;
    if matches!(result, WaitResult::Signaled(_) | WaitResult::Abandoned(_)) {
        let acquired_indices = if wait_all {
            (0..guest_objects.len()).collect::<Vec<_>>()
        } else {
            match result {
                WaitResult::Signaled(index) | WaitResult::Abandoned(index) => vec![index],
                _ => Vec::new(),
            }
        };
        for (index, (handle, binding)) in guest_objects.into_iter().enumerate() {
            let mut header = processes
                .read_dispatcher_header(binding.process_id, binding.address)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            header.signal_state = objects.signal_state(handle).map_err(kernel_error_status)?;
            if acquired_indices.contains(&index)
                && header.object_type == GuestObjectType::Mutant as u8
            {
                let thread_address = current_thread_address.ok_or(STATUS_INVALID_HANDLE)?;
                let bytes = processes
                    .read_guest_bytes(
                        binding.process_id,
                        binding.address,
                        crate::kernel_abi::GUEST_KMUTANT_SIZE,
                    )
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                let mut mutant =
                    GuestKMutant::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
                mutant.set_owner(thread_address.0);
                mutant.set_abandoned(false);
                mutant.set_dispatcher_header(header);
                processes
                    .write_guest_bytes(binding.process_id, binding.address, &mutant.encode())
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            } else {
                processes
                    .write_dispatcher_header(binding.process_id, binding.address, header)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            }
        }
    }
    Ok(result)
}

fn prepare_guest_wait_blocks(
    processes: &ProcessTable,
    bindings: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    process_id: u32,
    thread_id: ThreadId,
    addresses: &[GuestAddress],
    wait_all: bool,
    wait_block_array: u32,
) -> Result<Option<Vec<u8>>, NtStatus> {
    if wait_block_array == 0 {
        return if addresses.len() > 3 {
            Err(STATUS_INVALID_PARAMETER)
        } else {
            Ok(None)
        };
    }
    let thread_address = bindings
        .lock()
        .map_err(|_| STATUS_NOT_SUPPORTED)?
        .values()
        .find(|binding| binding.process_id == process_id && binding.thread_id == Some(thread_id))
        .map(|binding| binding.address)
        .ok_or(STATUS_INVALID_HANDLE)?;
    let byte_len = addresses
        .len()
        .checked_mul(GUEST_KWAIT_BLOCK_SIZE)
        .ok_or(STATUS_INVALID_PARAMETER)?;
    let base = GuestAddress(wait_block_array);
    let original = processes
        .read_guest_bytes(process_id, base, byte_len)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    processes
        .write_guest_bytes(process_id, base, &original)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;

    let mut encoded = Vec::with_capacity(byte_len);
    for (index, address) in addresses.iter().enumerate() {
        let block_offset = index * GUEST_KWAIT_BLOCK_SIZE;
        let next_offset = ((index + 1) % addresses.len()) * GUEST_KWAIT_BLOCK_SIZE;
        let block_address = wait_block_array
            .checked_add(block_offset as u32)
            .ok_or(STATUS_INVALID_PARAMETER)?;
        let next_address = wait_block_array
            .checked_add(next_offset as u32)
            .ok_or(STATUS_INVALID_PARAMETER)?;
        let block = GuestKWaitBlock {
            wait_list_entry: GuestListEntry {
                forward: block_address,
                backward: block_address,
            },
            thread: thread_address.0,
            object: address.0,
            next_wait_block: next_address,
            wait_result_xstatus: index as u16,
            wait_type: if wait_all { 0 } else { 1 },
        };
        encoded.extend_from_slice(&block.encode());
    }
    processes
        .write_guest_bytes(process_id, base, &encoded)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    Ok(Some(original))
}

fn restore_guest_wait_blocks(
    processes: &ProcessTable,
    process_id: u32,
    wait_block_array: u32,
    original: Option<&[u8]>,
) -> Result<(), NtStatus> {
    if let Some(original) = original {
        processes
            .write_guest_bytes(process_id, GuestAddress(wait_block_array), original)
            .map_err(|_| STATUS_INVALID_PARAMETER)?;
    }
    Ok(())
}

fn wait_guest_object_at(
    context: GuestWaitContext<'_>,
    address: GuestAddress,
    timeout: Option<Duration>,
    alertable: bool,
    user_mode: bool,
    wait_reason: u8,
    wait_irql: u8,
) -> Result<WaitResult, NtStatus> {
    wait_guest_objects_at(
        context,
        &[address],
        false,
        timeout,
        alertable,
        user_mode,
        wait_reason,
        wait_irql,
        0,
    )
}

fn delay_guest_thread(
    context: GuestWaitContext<'_>,
    timeout: Duration,
    alertable: bool,
    user_mode: bool,
) -> Result<WaitResult, NtStatus> {
    let GuestWaitContext {
        objects,
        processes,
        scheduler,
        bindings,
        process_id,
        thread_id,
        cooperative,
    } = context;
    if let Some(waits) = cooperative.filter(|waits| waits.active()) {
        // Sleeping is a deadline in guest ticks: until it passes the call is retried and the
        // other guest threads run in the meantime.
        let deadline = waits.deadline(thread_id, Some(timeout));
        if waits.expired(deadline) {
            waits.finish(thread_id);
        } else {
            waits.request_retry(thread_id);
        }
        return Ok(WaitResult::Timeout);
    }
    let scheduled_thread = scheduler.thread(thread_id).is_some();
    if scheduled_thread {
        preflight_guest_thread_state_for(processes, bindings, thread_id)
            .map_err(kernel_error_status)?;
        scheduler
            .wait_thread(thread_id)
            .map_err(kernel_error_status)?;
        sync_guest_thread_state_for(processes, scheduler, bindings, thread_id)
            .map_err(kernel_error_status)?;
    }
    let kernel_apc_enabled = if alertable {
        guest_kernel_apcs_enabled(processes, bindings, process_id, thread_id)?
    } else {
        false
    };
    let wait_result = objects
        .wait_duration_interruptible_with_status(timeout, || {
            if scheduler
                .thread(thread_id)
                .is_some_and(|thread| thread.state == GuestThreadState::Terminated)
            {
                Some(WaitResult::Terminated)
            } else if !alertable {
                None
            } else if kernel_apc_enabled
                && scheduler.pending_kernel_apc_count(thread_id).unwrap_or(0) != 0
            {
                Some(WaitResult::KernelApc)
            } else if user_mode && scheduler.pending_user_apc_count(thread_id).unwrap_or(0) != 0 {
                Some(WaitResult::UserApc)
            } else {
                None
            }
        })
        .map_err(kernel_error_status)?;
    if scheduled_thread {
        if wait_result != WaitResult::Terminated {
            scheduler
                .wake_thread(thread_id)
                .map_err(kernel_error_status)?;
        }
        sync_guest_thread_state_for(processes, scheduler, bindings, thread_id)
            .map_err(kernel_error_status)?;
    }
    Ok(wait_result)
}

struct KernelTlsAllocator {
    allocated: [bool; KERNEL_TLS_SLOT_COUNT as usize],
    next_hint: usize,
}

impl Default for KernelTlsAllocator {
    fn default() -> Self {
        Self {
            allocated: [false; KERNEL_TLS_SLOT_COUNT as usize],
            next_hint: 0,
        }
    }
}

impl KernelTlsAllocator {
    fn allocate(&mut self) -> u32 {
        for offset in 0..KERNEL_TLS_SLOT_COUNT as usize {
            let slot = (self.next_hint + offset) % KERNEL_TLS_SLOT_COUNT as usize;
            if !self.allocated[slot] {
                self.allocated[slot] = true;
                self.next_hint = (slot + 1) % KERNEL_TLS_SLOT_COUNT as usize;
                return slot as u32;
            }
        }
        u32::MAX
    }

    fn release(&mut self, slot: u32) {
        if slot < KERNEL_TLS_SLOT_COUNT {
            self.allocated[slot as usize] = false;
            self.next_hint = self.next_hint.min(slot as usize);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct KernelPoolAllocation {
    size: usize,
    pool_type: u32,
    tag: u32,
}

#[derive(Clone, Debug)]
struct KernelClock {
    boot_instant: Instant,
    /// When set, time is guest time: `virtual_ticks` (50 MHz time-base ticks of
    /// retired instructions plus credited sleeps) instead of the host clock.
    virtual_enabled: Arc<AtomicBool>,
    virtual_ticks: Arc<AtomicU64>,
    system_time_base_100ns: u64,
    tick_frequency: u64,
    time_scale_numerator: u32,
    time_scale_denominator: u32,
}

impl KernelClock {
    fn new(
        tick_frequency: u64,
        time_scale_numerator: u32,
        time_scale_denominator: u32,
    ) -> Result<Self, KernelError> {
        if tick_frequency == 0 || time_scale_numerator == 0 || time_scale_denominator == 0 {
            return Err(KernelError::InvalidParameter);
        }
        const WINDOWS_EPOCH_OFFSET_100NS: u128 = 116_444_736_000_000_000;
        let unix_time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| KernelError::InvalidParameter)?;
        let system_time_base_100ns = (unix_time.as_nanos() / 100)
            .saturating_add(WINDOWS_EPOCH_OFFSET_100NS)
            .min(u64::MAX as u128) as u64;
        Ok(Self {
            boot_instant: Instant::now(),
            virtual_enabled: Arc::new(AtomicBool::new(false)),
            virtual_ticks: Arc::new(AtomicU64::new(0)),
            system_time_base_100ns,
            tick_frequency,
            time_scale_numerator,
            time_scale_denominator,
        })
    }

    fn scale_duration(&self, duration: Duration) -> Duration {
        let scaled_nanos = duration
            .as_nanos()
            .saturating_mul(self.time_scale_numerator as u128)
            / self.time_scale_denominator as u128;
        let seconds = (scaled_nanos / 1_000_000_000).min(u64::MAX as u128) as u64;
        let nanos = if seconds == u64::MAX {
            999_999_999
        } else {
            (scaled_nanos % 1_000_000_000) as u32
        };
        Duration::new(seconds, nanos)
    }

    fn scale_guest_millis(&self, milliseconds: u32) -> u32 {
        if milliseconds == 0 || milliseconds == u32::MAX {
            return milliseconds;
        }
        ((milliseconds as u128).saturating_mul(self.time_scale_numerator as u128)
            / self.time_scale_denominator as u128)
            .min(u32::MAX as u128) as u32
    }

    /// Time since boot: the host's, or guest time in deterministic mode.
    fn elapsed(&self) -> Duration {
        if self.virtual_enabled.load(Ordering::Acquire) {
            let nanos = self.virtual_ticks.load(Ordering::Acquire) as u128 * 1_000_000_000
                / XENON_TIME_BASE_HZ as u128;
            return Duration::from_nanos(nanos.min(u64::MAX as u128) as u64);
        }
        self.boot_instant.elapsed()
    }

    fn interrupt_time_ticks(&self) -> u64 {
        (self
            .elapsed()
            .as_nanos()
            .saturating_mul(self.tick_frequency as u128)
            / 1_000_000_000)
            .min(u64::MAX as u128) as u64
    }

    fn system_time_100ns(&self) -> u64 {
        let elapsed_100ns = self
            .elapsed()
            .as_nanos()
            .saturating_mul(self.time_scale_numerator as u128)
            / self.time_scale_denominator as u128
            / 100;
        self.system_time_base_100ns
            .saturating_add(elapsed_100ns.min(u64::MAX as u128) as u64)
    }

    fn uptime_millis(&self) -> u32 {
        let elapsed_millis = self
            .elapsed()
            .as_nanos()
            .saturating_mul(self.time_scale_numerator as u128)
            / self.time_scale_denominator as u128
            / 1_000_000;
        elapsed_millis.min(u32::MAX as u128) as u32
    }
}

fn write_ke_timestamp_bundle(
    processes: &ProcessTable,
    clock: &KernelClock,
) -> Result<(), KernelError> {
    let mut bytes = [0_u8; KE_TIMESTAMP_BUNDLE_SIZE];
    bytes[0..8].copy_from_slice(&clock.interrupt_time_ticks().to_be_bytes());
    bytes[8..16].copy_from_slice(&clock.system_time_100ns().to_be_bytes());
    bytes[16..20].copy_from_slice(&clock.uptime_millis().to_be_bytes());
    processes.write_shared_kernel_bytes(KE_TIMESTAMP_BUNDLE_ADDRESS, &bytes)
}

fn run_kernel_clock_ticks(
    processes: &ProcessTable,
    clock: &KernelClock,
    scheduler: &GuestScheduler,
    guest_objects: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    ticks_until_decay: &mut u8,
    elapsed_ticks: u64,
) {
    let _ = write_ke_timestamp_bundle(processes, clock);
    let total_ticks = u64::from(*ticks_until_decay).saturating_add(elapsed_ticks);
    *ticks_until_decay = (total_ticks % 20) as u8;
    if total_ticks >= 20 {
        // A host scheduling pause is not guest CPU time. Apply at most one
        // decay to threads that actually ran since the previous boundary.
        for thread_id in scheduler.take_recently_running_threads() {
            if scheduler.decay_priority(thread_id).is_ok() {
                let _ = sync_guest_thread_state_for(processes, scheduler, guest_objects, thread_id);
            }
        }
    }
}

#[cfg(test)]
fn run_kernel_clock_tick(
    processes: &ProcessTable,
    clock: &KernelClock,
    scheduler: &GuestScheduler,
    guest_objects: &Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    ticks_until_decay: &mut u8,
) {
    run_kernel_clock_ticks(
        processes,
        clock,
        scheduler,
        guest_objects,
        ticks_until_decay,
        1,
    );
}

struct KernelClockWorker {
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl KernelClockWorker {
    fn spawn(
        processes: ProcessTable,
        clock: Arc<KernelClock>,
        scheduler: GuestScheduler,
        guest_objects: Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    ) -> Result<Arc<Self>, KernelError> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::Builder::new()
            .name("xenia-kernel-clock".to_owned())
            .spawn(move || {
                let mut ticks_until_decay = 0;
                let tick_period = Duration::from_millis(1);
                let mut next_tick = Instant::now() + tick_period;
                while !thread_stop.load(Ordering::Acquire) {
                    let now = Instant::now();
                    if now < next_tick {
                        std::thread::sleep(next_tick.saturating_duration_since(now));
                        continue;
                    }
                    // Account for missed host wake-ups without pretending
                    // that the guest thread consumed CPU while paused.
                    if clock.virtual_enabled.load(Ordering::Acquire) {
                        // Guest time drives everything in deterministic mode; the
                        // host-paced decay and timestamp refresh would reintroduce it.
                        next_tick = now + tick_period;
                        continue;
                    }
                    let elapsed_ticks = now
                        .saturating_duration_since(next_tick)
                        .as_millis()
                        .saturating_add(1)
                        .min(u64::MAX as u128) as u64;
                    run_kernel_clock_ticks(
                        &processes,
                        &clock,
                        &scheduler,
                        &guest_objects,
                        &mut ticks_until_decay,
                        elapsed_ticks,
                    );
                    let elapsed = Duration::from_millis(elapsed_ticks);
                    next_tick = next_tick
                        .checked_add(elapsed)
                        .unwrap_or_else(|| now + tick_period);
                }
            })
            .map_err(|_| KernelError::ThreadCreationFailed)?;
        Ok(Arc::new(Self {
            stop,
            thread: Mutex::new(Some(thread)),
        }))
    }
}

impl Drop for KernelClockWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let thread = self.thread.lock().ok().and_then(|mut handle| handle.take());
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

/// A parked command-processor wait is polled once per this many guest quanta. Real hardware
/// polls continuously; the interval leaves the CPU threads time to observe intermediate
/// scratch values (the D3D handshake relies on that) without a wall-clock dependency.
const COMMAND_PROCESSOR_POLL_QUANTA: u64 = 32;

/// System modules a title can ask `XexLoadImage` for, with the opaque handles it gets back.
const SYSTEM_MODULE_HANDLES: [(&str, u32); 2] =
    [("xam.xex", 0xF801_0001), ("xboxkrnl.exe", 0xF801_0002)];
const STATUS_NO_SUCH_FILE_ERROR: NtStatus = 0xC000_000Fu32 as i32;
const STATUS_DRIVER_ENTRYPOINT_NOT_FOUND: NtStatus = 0xC000_0139u32 as i32;
const STATUS_INVALID_HANDLE_VALUE: NtStatus = 0xC000_0008u32 as i32;

/// Executable stubs `XexGetProcedureAddress` hands out: `sc; blr` in kernel memory, one per
/// export, resolved by program counter like the thunks of the static import table.
#[derive(Default)]
struct DynamicThunks {
    by_export: HashMap<(&'static str, u16), u32>,
    by_pc: HashMap<u32, (String, u16, u32, bool)>,
}

/// The emulated network stack is offline: no host sockets exist. This holds the last WSA error
/// (Canary keeps it per guest thread; one value is enough while no socket call can succeed), the
/// XNetStartup parameters `XNetGetOpt(1)` returns, and the state of the `XNetRandom` generator.
#[derive(Default)]
struct NetState {
    last_error: u32,
    startup_params: Vec<u8>,
    random: u64,
}

const WSAENOTSOCK: u32 = 10038;
const WSAEINVAL: u32 = 10022;
const WSAEMSGSIZE: u32 = 10040;
const WSAENETDOWN: u32 = 10050;
const XNET_STARTUP_PARAMS_SIZE: usize = 0xC;

/// What the host's syscall resolver needs for a dynamic thunk.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DynamicThunkTarget {
    pub library_name: String,
    pub ordinal: u16,
    pub syscall_id: u32,
    pub implemented: bool,
}

#[derive(Clone)]
pub struct KernelRuntime {
    clock: Arc<KernelClock>,
    _clock_worker: Arc<KernelClockWorker>,
    callback_frames: Arc<Mutex<HashMap<ThreadId, Vec<GuestCallbackFrame>>>>,
    io_apc_slots: Arc<Mutex<IoApcSlots>>,
    dynamic_thunks: Arc<Mutex<DynamicThunks>>,
    net_state: Arc<Mutex<NetState>>,
    pending_terminations: Arc<Mutex<HashMap<ThreadId, PendingThreadTermination>>>,
    pending_process_terminations: Arc<Mutex<HashMap<u32, NtStatus>>>,
    pending_graphics_interrupts: Arc<Mutex<VecDeque<PendingGraphicsInterrupt>>>,
    command_processor_poll_quanta: Arc<AtomicU64>,
    /// Optional-header table of the title XEX, read by RtlImageXexHeaderField.
    title_xex_headers: Arc<Mutex<Vec<crate::xex::XexOptionalHeader>>>,
    /// Guest time (Xenon time-base ticks) spent sleeping in KeDelayExecutionThread
    /// that the executing interpreter has not yet been credited with.
    time_base_credit: Arc<AtomicU64>,
    /// Guest time: instructions retired by every guest thread plus the time-base
    /// ticks credited to sleeps. Drives the interrupts when `deterministic_interrupts` is set.
    guest_ticks: Arc<AtomicU64>,
    deterministic_interrupts: Arc<AtomicBool>,
    /// Last half-frame (1/120 s) of the kernel clock for which a display
    /// interrupt was raised.
    display_interrupt_half_frame: Arc<AtomicU64>,
    display_interrupts_enabled: Arc<AtomicBool>,
    audio_callbacks_enabled: Arc<AtomicBool>,
    /// Injected controller 0: (packet number, button mask). `None` = absent.
    gamepad: Arc<Mutex<crate::input::Gamepad>>,
    audio: Arc<Mutex<crate::apu::AudioDriver>>,
    user_profile: Arc<Mutex<Option<UserProfile>>>,
    execution_info_address: Arc<Mutex<Option<u32>>>,
    device_enumerators: Arc<Mutex<HashMap<u32, usize>>>,
    content_enumerators: Arc<Mutex<HashMap<u32, std::collections::VecDeque<Vec<u8>>>>>,
    /// Keep a runnable thread on its hardware thread across quanta instead of yielding it.
    sticky_cpu: Arc<AtomicBool>,
    cooperative: CooperativeWaits,
    pub objects: ObjectTable,
    pub processes: ProcessTable,
    pub scheduler: GuestScheduler,
    pub modules: KernelModuleRegistry,
    pub exports: KernelExportTable,
    guest_objects: Arc<Mutex<HashMap<Handle, GuestObjectBinding>>>,
    process_type: Arc<Mutex<u32>>,
    tls_allocator: Arc<Mutex<KernelTlsAllocator>>,
    irql_by_thread: Arc<Mutex<HashMap<ThreadId, u8>>>,
    kpcr_by_thread: Arc<Mutex<HashMap<ThreadId, GuestAddress>>>,
    kpcr_by_processor: Arc<Mutex<HashMap<u8, GuestAddress>>>,
    pool_allocations: Arc<Mutex<HashMap<u32, KernelPoolAllocation>>>,
    physical_allocations: Arc<Mutex<HashMap<(u32, u32), u32>>>,
    next_thread_id: Arc<AtomicU32>,
    vfs: GuestVfs,
    gpu: GuestGpuState,
}

fn guest_ppc_pointer(pointer: u64) -> Result<u32, NtStatus> {
    let address = pointer as u32;
    if pointer != u64::from(address) && pointer != (address as i32 as i64 as u64) {
        return Err(STATUS_INVALID_PARAMETER);
    }
    Ok(address)
}

fn critical_section_address(arguments: &[u64]) -> Result<GuestAddress, NtStatus> {
    let pointer = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)?;
    let address = guest_ppc_pointer(pointer)?;
    if address == 0 || address & 3 != 0 {
        return Err(STATUS_INVALID_PARAMETER);
    }
    Ok(GuestAddress(address))
}

/// XSDK uses the eight-byte big-endian Xbox ANSI_STRING and twelve-byte
/// OBJECT_ATTRIBUTES structures rather than the host OS's native structs.
fn read_guest_file_name(
    processes: &ProcessTable,
    process_id: u32,
    attributes_address: u32,
) -> Result<String, NtStatus> {
    if attributes_address == 0 {
        return Err(STATUS_INVALID_PARAMETER);
    }
    let attributes = processes
        .read_guest_bytes(process_id, GuestAddress(attributes_address), 12)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let root_directory = u32::from_be_bytes(attributes[0..4].try_into().unwrap());
    // 0xFFFFFFFD is OB_DOS_DEVICES (the Xbox virtual path root).
    if root_directory != 0 && root_directory != 0xFFFF_FFFD {
        return Err(0xC000_003Au32 as i32); // STATUS_OBJECT_PATH_NOT_FOUND
    }
    let string_address = u32::from_be_bytes(attributes[4..8].try_into().unwrap());
    if string_address == 0 {
        return Err(STATUS_INVALID_PARAMETER);
    }
    let string_header = processes
        .read_guest_bytes(process_id, GuestAddress(string_address), 8)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let length = u16::from_be_bytes(string_header[0..2].try_into().unwrap()) as usize;
    let capacity = u16::from_be_bytes(string_header[2..4].try_into().unwrap()) as usize;
    let string_pointer = u32::from_be_bytes(string_header[4..8].try_into().unwrap());
    if length == 0 || length > capacity || length > 1024 || string_pointer == 0 {
        return Err(STATUS_INVALID_PARAMETER);
    }
    let name = processes
        .read_guest_bytes(process_id, GuestAddress(string_pointer), length)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    String::from_utf8(name).map_err(|_| 0xC000_0033u32 as i32)
}

/// Reads a guest ANSI_STRING (`{u16 length, u16 capacity, u32 buffer}`).
fn read_guest_ansi_string(
    processes: &ProcessTable,
    process_id: u32,
    address: u32,
) -> Result<Option<String>, NtStatus> {
    let header = processes
        .read_guest_bytes(process_id, GuestAddress(address), 8)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let length = u16::from_be_bytes([header[0], header[1]]) as usize;
    let buffer = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
    if length == 0 || buffer == 0 || length > 260 {
        return Ok(None);
    }
    let bytes = processes
        .read_guest_bytes(process_id, GuestAddress(buffer), length)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| 0xC000_0033_u32 as i32)
}

/// NtReadFile/NtWriteFile ByteOffset: a null pointer or -1 means "use the
/// handle position"; anything else is an explicit big-endian file offset.
fn read_file_byte_offset(
    processes: &ProcessTable,
    process_id: u32,
    pointer: u32,
) -> Result<Option<u64>, NtStatus> {
    if pointer == 0 {
        return Ok(None);
    }
    let bytes = processes
        .read_guest_bytes(process_id, GuestAddress(pointer), 8)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let value = i64::from_be_bytes(bytes.try_into().map_err(|_| STATUS_INVALID_PARAMETER)?);
    Ok(u64::try_from(value).ok())
}

/// A signed-in local profile for user 0.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UserProfile {
    pub gamertag: String,
    pub xuid: u64,
}

const X_E_NO_SUCH_USER: u64 = 0x8007_0525;
const X_E_INVALIDARG: u64 = 0x8007_0057;
const STATUS_INSUFFICIENT_RESOURCES_FOR_AUDIO: NtStatus = 0xC000_009Au32 as i32;
const ERROR_IO_PENDING: u64 = 0x3E5;
const ERROR_IO_INCOMPLETE: u64 = 0x3E4;
const ERROR_FUNCTION_FAILED: u32 = 0x65B;
const XAM_OVERLAPPED_SIZE: usize = 0x1C;

/// Writes an `XAM_OVERLAPPED` result (result, length, extended error) and signals
/// its event, as XAM does when an asynchronous call finishes.
fn complete_xam_overlapped(
    processes: &ProcessTable,
    objects: &ObjectTable,
    process_id: u32,
    overlapped: u32,
    result: u32,
    length: u32,
    extended_error: u32,
) -> Result<(), NtStatus> {
    let current = processes
        .read_guest_bytes(process_id, GuestAddress(overlapped), XAM_OVERLAPPED_SIZE)
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    let event = u32::from_be_bytes([current[12], current[13], current[14], current[15]]);
    processes
        .write_guest_bytes(process_id, GuestAddress(overlapped), &result.to_be_bytes())
        .and_then(|()| {
            processes.write_guest_bytes(
                process_id,
                GuestAddress(overlapped + 4),
                &length.to_be_bytes(),
            )
        })
        .and_then(|()| {
            processes.write_guest_bytes(
                process_id,
                GuestAddress(overlapped + 0x18),
                &extended_error.to_be_bytes(),
            )
        })
        .map_err(|_| STATUS_INVALID_PARAMETER)?;
    if event != 0 {
        objects.set_event(event).map_err(kernel_error_status)?;
    }
    Ok(())
}

/// Reads a NUL-terminated ASCII string of at most `limit` bytes.
fn read_guest_c_string(
    processes: &ProcessTable,
    process_id: u32,
    address: u32,
    limit: usize,
) -> Result<String, NtStatus> {
    let mut bytes = Vec::new();
    for offset in 0..=limit as u32 {
        let byte = processes
            .read_guest_bytes(process_id, GuestAddress(address + offset), 1)
            .map_err(|_| STATUS_INVALID_PARAMETER)?[0];
        if byte == 0 {
            return String::from_utf8(bytes).map_err(|_| STATUS_INVALID_PARAMETER);
        }
        bytes.push(byte);
    }
    Err(STATUS_INVALID_PARAMETER)
}

const HDD_DEVICE_ID: u32 = 1;
const HDD_DEVICE_TYPE: u32 = 1;
const HDD_TOTAL_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const HDD_NAME: &str = "Hard Drive";
const CONTENT_DEVICE_DATA_SIZE: usize = 80;
const ERROR_NO_MORE_ITEMS: u64 = 0x103;
const ERROR_NO_MORE_FILES: u64 = 0x12;
/// XCONTENT_DATA: device, type, 256-byte display name, 42-byte file name, 2 padding.
const CONTENT_ITEM_SIZE: usize = 308;
const ERROR_DEVICE_NOT_CONNECTED: u64 = 0x48F;

/// CONTENT_DEVICE_DATA for the one virtual hard disk: id, type, total, free,
/// then a 28-character UTF-16 name, all big-endian.
fn hdd_device_data() -> [u8; CONTENT_DEVICE_DATA_SIZE] {
    let mut out = [0_u8; CONTENT_DEVICE_DATA_SIZE];
    out[0..4].copy_from_slice(&HDD_DEVICE_ID.to_be_bytes());
    out[4..8].copy_from_slice(&HDD_DEVICE_TYPE.to_be_bytes());
    out[8..16].copy_from_slice(&HDD_TOTAL_BYTES.to_be_bytes());
    out[16..24].copy_from_slice(&HDD_TOTAL_BYTES.to_be_bytes());
    for (index, unit) in HDD_NAME.encode_utf16().take(27).enumerate() {
        out[24 + index * 2..26 + index * 2].copy_from_slice(&unit.to_be_bytes());
    }
    out
}

const FILE_DIRECTORY_INFORMATION: u32 = 1;
const FILE_DIRECTORY_INFORMATION_HEADER: usize = 64;
const FILE_STANDARD_INFORMATION: u32 = 5;
const FILE_POSITION_INFORMATION: u32 = 14;
const FILE_END_OF_FILE_INFORMATION: u32 = 20;
const FILE_NETWORK_OPEN_INFORMATION: u32 = 34;

fn write_file_io_status(
    processes: &ProcessTable,
    process_id: u32,
    address: u32,
    status: NtStatus,
    information: u32,
) -> Result<(), NtStatus> {
    if address == 0 {
        return Err(STATUS_INVALID_PARAMETER);
    }
    let mut bytes = [0_u8; 8];
    bytes[..4].copy_from_slice(&status.to_be_bytes());
    bytes[4..].copy_from_slice(&information.to_be_bytes());
    processes
        .write_guest_bytes(process_id, GuestAddress(address), &bytes)
        .map_err(|_| STATUS_INVALID_PARAMETER)
}

impl KernelRuntime {
    pub fn new() -> Result<Self, KernelError> {
        Self::with_tick_frequency(DEFAULT_GUEST_TICK_FREQUENCY)
    }

    /// Creates a runtime using the host clock frequency exposed to the guest.
    /// The frequency is shared by KeQueryInterruptTime and
    /// KeQueryPerformanceFrequency, matching the reference clock contract.
    pub fn with_tick_frequency(tick_frequency: u64) -> Result<Self, KernelError> {
        Self::with_clock_config(tick_frequency, 1, 1)
    }

    /// Creates a runtime with an explicit guest clock frequency and time scalar.
    /// The scalar is represented as a rational number to keep timer arithmetic
    /// deterministic and avoid floating-point drift.
    pub fn with_clock_config(
        tick_frequency: u64,
        time_scale_numerator: u32,
        time_scale_denominator: u32,
    ) -> Result<Self, KernelError> {
        let clock = Arc::new(KernelClock::new(
            tick_frequency,
            time_scale_numerator,
            time_scale_denominator,
        )?);
        let virtual_ticks = clock.virtual_ticks.clone();
        let virtual_ticks_for_waits = clock.virtual_ticks.clone();
        let virtual_enabled = clock.virtual_enabled.clone();
        let processes = ProcessTable::with_clock(clock.clone());
        let processes_gpu = processes.gpu_state();
        processes_gpu.initialize_xsdk_display_profile();
        processes.map_shared_kernel_memory_at(
            KE_TIMESTAMP_BUNDLE_ADDRESS,
            KE_TIMESTAMP_BUNDLE_SIZE,
            MemoryPermissions::READ_WRITE,
        )?;
        write_ke_timestamp_bundle(&processes, &clock)?;
        // The XMA (audio decoder) register block. The SDK's XMA library pokes it directly, so
        // it has to be mapped. This is a plain read/write stub: writes stick and reads return
        // them. It decodes nothing; a title that polls the hardware for completion will see
        // its own writes.
        processes.map_shared_kernel_memory_at(
            XMA_REGISTER_BASE,
            XMA_REGISTER_SIZE,
            MemoryPermissions::READ_WRITE,
        )?;
        let scheduler = GuestScheduler::new();
        let guest_objects = Arc::new(Mutex::new(HashMap::new()));
        let clock_worker = KernelClockWorker::spawn(
            processes.clone(),
            clock.clone(),
            scheduler.clone(),
            guest_objects.clone(),
        )?;
        let modules = KernelModuleRegistry::new();
        modules.register_reference_catalog()?;
        let runtime = Self {
            clock,
            _clock_worker: clock_worker,
            callback_frames: Arc::new(Mutex::new(HashMap::new())),
            io_apc_slots: Arc::new(Mutex::new(IoApcSlots::default())),
            dynamic_thunks: Arc::new(Mutex::new(DynamicThunks::default())),
            net_state: Arc::new(Mutex::new(NetState::default())),
            pending_terminations: Arc::new(Mutex::new(HashMap::new())),
            pending_process_terminations: Arc::new(Mutex::new(HashMap::new())),
            pending_graphics_interrupts: Arc::new(Mutex::new(VecDeque::new())),
            command_processor_poll_quanta: Arc::new(AtomicU64::new(0)),
            title_xex_headers: Arc::new(Mutex::new(Vec::new())),
            time_base_credit: Arc::new(AtomicU64::new(0)),
            guest_ticks: virtual_ticks,
            deterministic_interrupts: virtual_enabled,
            display_interrupt_half_frame: Arc::new(AtomicU64::new(0)),
            display_interrupts_enabled: Arc::new(AtomicBool::new(false)),
            audio_callbacks_enabled: Arc::new(AtomicBool::new(false)),
            gamepad: Arc::new(Mutex::new(crate::input::Gamepad::default())),
            audio: Arc::new(Mutex::new(crate::apu::AudioDriver::default())),
            user_profile: Arc::new(Mutex::new(None)),
            execution_info_address: Arc::new(Mutex::new(None)),
            device_enumerators: Arc::new(Mutex::new(HashMap::new())),
            content_enumerators: Arc::new(Mutex::new(HashMap::new())),
            sticky_cpu: Arc::new(AtomicBool::new(false)),
            cooperative: CooperativeWaits {
                ticks: virtual_ticks_for_waits,
                ..CooperativeWaits::default()
            },
            objects: ObjectTable::new(),
            processes,
            scheduler,
            modules,
            exports: KernelExportTable::default(),
            guest_objects,
            process_type: Arc::new(Mutex::new(0)),
            tls_allocator: Arc::new(Mutex::new(KernelTlsAllocator::default())),
            irql_by_thread: Arc::new(Mutex::new(HashMap::new())),
            kpcr_by_thread: Arc::new(Mutex::new(HashMap::new())),
            kpcr_by_processor: Arc::new(Mutex::new(HashMap::new())),
            pool_allocations: Arc::new(Mutex::new(HashMap::new())),
            physical_allocations: Arc::new(Mutex::new(HashMap::new())),
            next_thread_id: Arc::new(AtomicU32::new(0x1000)),
            vfs: GuestVfs::default(),
            gpu: processes_gpu,
        };
        runtime.register_default_guest_variable_backings()?;
        runtime.register_default_event_shims()?;
        runtime.register_default_critical_section_shims()?;
        runtime.register_default_memory_shims()?;
        runtime.register_default_physical_memory_shims()?;
        runtime.register_default_pool_shims()?;
        runtime.register_default_crypt_shims()?;
        runtime.register_default_thread_shims()?;
        runtime.register_default_file_shims()?;
        runtime.register_default_xam_shims()?;
        runtime.register_default_video_query_shims()?;
        runtime.register_default_runtime_support_shims()?;
        Ok(runtime)
    }

    /// Back real process-visible guest memory for the kernel variable exports.
    ///
    /// Canary's X_OBJECT_TYPE is seven big-endian u32s: five callbacks,
    /// unknown size/object, and pool tag. The thread type's pool tag is
    /// 'Thre' (0x65726854). Its callback slots remain zero until the
    /// guest object-manager trampoline bridge is implemented; this does
    /// NOT claim callback-level object manager compatibility.
    fn register_default_guest_variable_backings(&self) -> Result<(), KernelError> {
        let object_type = self.processes.allocate_shared_kernel_memory(
            X_OBJECT_TYPE_SIZE,
            4,
            MemoryPermissions::READ_WRITE,
        )?;
        let mut descriptor = [0_u8; X_OBJECT_TYPE_SIZE];
        descriptor[0x18..0x1C].copy_from_slice(&0x6572_6854_u32.to_be_bytes());
        self.processes
            .write_shared_kernel_bytes(object_type, &descriptor)?;
        self.modules.register_variable_address(
            "xboxkrnl.exe",
            EX_THREAD_OBJECT_TYPE_ORDINAL,
            object_type.0,
        )?;

        let command_line = self.processes.allocate_shared_kernel_memory(
            EX_LOADED_COMMAND_LINE_SIZE,
            16,
            MemoryPermissions::READ_WRITE,
        )?;
        let image_name = self.processes.allocate_shared_kernel_memory(
            EX_LOADED_IMAGE_NAME_SIZE,
            16,
            MemoryPermissions::READ_WRITE,
        )?;
        self.modules.register_variable_address(
            "xboxkrnl.exe",
            EX_LOADED_COMMAND_LINE_ORDINAL,
            command_line.0,
        )?;
        self.modules.register_variable_address(
            "xboxkrnl.exe",
            EX_LOADED_IMAGE_NAME_ORDINAL,
            image_name.0,
        )?;
        // Canary xboxkrnl_module.cc maps XboxKrnlVersion to an 8-byte
        // KernelVersion: major=2, minor=0, build=1888, qfe=0 (BE u16).
        let kernel_version = self.processes.allocate_shared_kernel_memory(
            XBOX_KRNL_VERSION_BYTES.len(),
            2,
            MemoryPermissions::READ_WRITE,
        )?;
        self.processes
            .write_shared_kernel_bytes(kernel_version, &XBOX_KRNL_VERSION_BYTES)?;
        self.modules.register_variable_address(
            "xboxkrnl.exe",
            XBOX_KRNL_VERSION_ORDINAL,
            kernel_version.0,
        )?;
        // KeTimeStampBundle is the page the 1 ms clock worker already refreshes.
        self.modules.register_variable_address(
            "xboxkrnl.exe",
            KE_TIME_STAMP_BUNDLE_ORDINAL,
            KE_TIMESTAMP_BUNDLE_ADDRESS.0,
        )?;
        // Data exports a title may import and then only hold or pass along. Each gets its own
        // zeroed, writable block; the third field sets the value where one is known.
        // XboxHardwareInfo (flags, then the CPU count) and VdGpuClockInMHz are NOT verified
        // against a console: the numbers are the ones a 6-thread Xenon at 500 MHz GPU implies.
        let plain_variables: [(u16, usize, &[u8]); 8] = [
            (KE_DEBUG_MONITOR_DATA_ORDINAL, 16, &[]),
            (XBOX_HARDWARE_INFO_ORDINAL, 16, &[0, 0, 0, 0, 6]),
            (XEX_EXECUTABLE_MODULE_HANDLE_ORDINAL, 4, &[]),
            (VD_GLOBAL_DEVICE_ORDINAL, 4, &[]),
            (VD_GLOBAL_XAM_DEVICE_ORDINAL, 4, &[]),
            (VD_GPU_CLOCK_IN_MHZ_ORDINAL, 4, &500_u32.to_be_bytes()),
            (VD_HSIO_CALIBRATION_LOCK_ORDINAL, 4, &[]),
            (KE_CERT_MONITOR_DATA_ORDINAL, 16, &[]),
        ];
        for (ordinal, size, initial) in plain_variables {
            let block = self.processes.allocate_shared_kernel_memory(
                size,
                16,
                MemoryPermissions::READ_WRITE,
            )?;
            if !initial.is_empty() {
                self.processes.write_shared_kernel_bytes(block, initial)?;
            }
            self.modules
                .register_variable_address("xboxkrnl.exe", ordinal, block.0)?;
        }
        // The other object types and the three dispatcher-event variables Canary exports. A title
        // may import them to pass to ObReferenceObjectByHandle or to wait on; each gets a zeroed
        // block (an object-type descriptor, or a 16-byte event header). Their pool tags are NOT
        // verified against a console, and nothing here makes a wait on the events succeed.
        for (name, size) in [
            ("ExEventObjectType", X_OBJECT_TYPE_SIZE),
            ("ExMutantObjectType", X_OBJECT_TYPE_SIZE),
            ("ExSemaphoreObjectType", X_OBJECT_TYPE_SIZE),
            ("ExTimerObjectType", X_OBJECT_TYPE_SIZE),
            ("IoCompletionObjectType", X_OBJECT_TYPE_SIZE),
            ("IoDeviceObjectType", X_OBJECT_TYPE_SIZE),
            ("IoFileObjectType", X_OBJECT_TYPE_SIZE),
            ("ObDirectoryObjectType", X_OBJECT_TYPE_SIZE),
            ("ObSymbolicLinkObjectType", X_OBJECT_TYPE_SIZE),
            ("UsbdBootEnumerationDoneEvent", 16),
            ("UsbdDriverLoadRequiredEvent", 16),
            ("StfsDeviceErrorEvent", 16),
        ] {
            let ordinal = crate::kernel_exports::XBOXKRNL_EXPORTS
                .iter()
                .find(|export| export.name == name)
                .expect("exported variable name")
                .ordinal;
            let block = self.processes.allocate_shared_kernel_memory(
                size,
                16,
                MemoryPermissions::READ_WRITE,
            )?;
            self.modules
                .register_variable_address("xboxkrnl.exe", ordinal, block.0)?;
        }
        self.set_loaded_title_identity("default.xex")?;
        Ok(())
    }

    /// Installs a file at a virtual Xbox path such as `game:\\data.bin`.
    /// The caller provides the bytes; the VFS never reads the host.
    pub fn mount_guest_virtual_file(&self, guest_path: &str, bytes: Vec<u8>) -> Result<(), i32> {
        self.vfs.mount_file(guest_path, bytes)
    }

    /// The packages and files below the content root, for the host to keep.
    pub fn guest_content_snapshot(&self) -> crate::vfs::ContentSnapshot {
        self.vfs.content_snapshot()
    }

    /// Loads packages and files saved by an earlier run into the guest VFS.
    pub fn restore_guest_content(&self, snapshot: &crate::vfs::ContentSnapshot) -> Result<(), i32> {
        self.vfs.restore_content(snapshot)
    }

    /// Returns a diagnostic copy of a guest-created virtual file. The VFS
    /// rejects host paths and never accesses a host filesystem.
    pub fn snapshot_guest_virtual_file(&self, guest_path: &str) -> Option<Vec<u8>> {
        self.vfs.snapshot_file(guest_path)
    }

    /// Updates the bytes exposed to the guest by ExLoadedCommandLine and
    /// ExLoadedImageName. Both buffers are NUL-terminated and are distinctly
    /// backed (no overlapping or dangling guest virtual addresses).
    pub fn set_loaded_title_identity(&self, image_path: &str) -> Result<(), KernelError> {
        if image_path.is_empty()
            || image_path.as_bytes().contains(&0)
            || image_path.len() >= EX_LOADED_IMAGE_NAME_SIZE
        {
            return Err(KernelError::InvalidParameter);
        }
        let file_name = image_path
            .rsplit(['/', char::from(92)])
            .next()
            .filter(|part| !part.is_empty())
            .ok_or(KernelError::InvalidParameter)?;
        let command = format!("{}{}{}", '"', file_name, '"');
        if command.len() >= EX_LOADED_COMMAND_LINE_SIZE {
            return Err(KernelError::InvalidParameter);
        }
        let mut command_bytes = [0_u8; EX_LOADED_COMMAND_LINE_SIZE];
        command_bytes[..command.len()].copy_from_slice(command.as_bytes());
        let mut image_bytes = [0_u8; EX_LOADED_IMAGE_NAME_SIZE];
        image_bytes[..image_path.len()].copy_from_slice(image_path.as_bytes());
        let command_address = self
            .modules
            .resolve_variable_address("xboxkrnl.exe", EX_LOADED_COMMAND_LINE_ORDINAL)?;
        let image_address = self
            .modules
            .resolve_variable_address("xboxkrnl.exe", EX_LOADED_IMAGE_NAME_ORDINAL)?;
        self.processes
            .write_shared_kernel_bytes(GuestAddress(command_address), &command_bytes)?;
        self.processes
            .write_shared_kernel_bytes(GuestAddress(image_address), &image_bytes)
    }

    /// Turns the CPU masks of executed PM4_INTERRUPT packets into graphics-interrupt callbacks
    /// (source 1), one per CPU bit like Canary's `DispatchInterruptCallback(1, n)`.
    fn raise_command_processor_interrupts(&self) -> Result<(), KernelError> {
        for mask in self.gpu.take_pending_interrupts() {
            for cpu in 0..u32::from(XENON_HARDWARE_THREADS) {
                if mask & (1 << cpu) != 0 {
                    self.queue_graphics_interrupt(1, cpu)?;
                }
            }
        }
        Ok(())
    }

    /// Raises the display graphics interrupt twice per 60 Hz frame while the
    /// explicit display profile is active and the guest has registered a
    /// callback. Only the first call of each frame has the vblank status bit
    /// (as the XSDK's on_interrupt expects). At most one is pending at a time,
    /// so a slow guest sees fewer interrupts instead of a growing backlog.
    fn raise_display_interrupt(&self, hardware_thread: u8) -> Result<(), KernelError> {
        if !self.display_interrupts_enabled.load(Ordering::Acquire) {
            return Ok(());
        }
        if !self.gpu.display_profile_enabled() {
            // No XSDK display profile: a plain title. Canary's vblank thread marks the
            // counter and dispatches callback(source 0, cpu 2) once per 60 Hz frame; the
            // D3D interrupt handler flushes its deferred ring submissions from there.
            let frame = (self.interrupt_clock_ticks() as u128 * 60
                / self.clock.tick_frequency as u128) as u64;
            if frame <= self.display_interrupt_half_frame.load(Ordering::Acquire) {
                return Ok(());
            }
            let backlog = self
                .pending_graphics_interrupts
                .lock()
                .map_err(|_| KernelError::InvalidParameter)?
                .len();
            if backlog > 0 {
                return Ok(());
            }
            self.gpu.set_vblank_counter(frame as u32);
            if self.queue_graphics_interrupt(0, 2)? {
                self.display_interrupt_half_frame
                    .store(frame, Ordering::Release);
            }
            return Ok(());
        }
        let half_frame =
            (self.interrupt_clock_ticks() as u128 * 120 / self.clock.tick_frequency as u128) as u64;
        if half_frame <= self.display_interrupt_half_frame.load(Ordering::Acquire) {
            return Ok(());
        }
        let backlog = self
            .pending_graphics_interrupts
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .len();
        if backlog > 0 {
            return Ok(());
        }
        self.gpu.set_vblank_counter((half_frame / 2) as u32);
        self.gpu.set_vblank_interrupt_status(half_frame % 2 == 0);
        if self.queue_graphics_interrupt(0, u32::from(hardware_thread))? {
            self.display_interrupt_half_frame
                .store(half_frame, Ordering::Release);
        }
        Ok(())
    }

    /// The export a dynamic thunk (from `XexGetProcedureAddress`) at `pc` stands for.
    pub fn dynamic_thunk_target(&self, pc: u32) -> Option<DynamicThunkTarget> {
        let thunks = self.dynamic_thunks.lock().ok()?;
        thunks
            .by_pc
            .get(&pc)
            .map(
                |(library, ordinal, syscall_id, implemented)| DynamicThunkTarget {
                    library_name: library.clone(),
                    ordinal: *ordinal,
                    syscall_id: *syscall_id,
                    implemented: *implemented,
                },
            )
    }

    /// Diagnostic: guest `mftb` advances `step` ticks per controller poll (see the input module).
    pub fn enable_gamepad_poll_clock(&self, step: u64) {
        self.gamepad
            .lock()
            .expect("gamepad poisoned")
            .enable_poll_clock(step);
    }

    /// Connects controller 0 and drives it from a diagnostic script indexed by poll count.
    pub fn set_gamepad_poll_script(&self, script: crate::input::PollScript) {
        self.gamepad
            .lock()
            .expect("gamepad poisoned")
            .set_poll_script(script);
    }

    /// Connects controller 0 with the given button mask (`None` disconnects it).
    pub fn set_gamepad_buttons(&self, buttons: Option<u16>) {
        match buttons {
            None => self.gamepad.lock().expect("gamepad poisoned").disconnect(),
            Some(buttons) => self.set_gamepad_input(crate::input::PadInput {
                buttons,
                ..Default::default()
            }),
        }
    }

    /// Connects controller 0 if needed and applies the full input. The packet
    /// number advances whenever anything changes, as on hardware.
    pub fn set_gamepad_input(&self, input: crate::input::PadInput) {
        self.gamepad.lock().expect("gamepad poisoned").update(input);
    }

    /// The last vibration (left, right motor) the guest set on controller 0.
    pub fn gamepad_vibration(&self) -> (u16, u16) {
        self.gamepad.lock().expect("gamepad poisoned").vibration()
    }

    /// Publishes the running title's XEX execution info at a shared kernel
    /// address that `XamGetExecutionId` hands to the guest.
    pub fn set_execution_info(
        &self,
        info: crate::loader::XexExecutionInfo,
    ) -> Result<(), KernelError> {
        let mut address = self
            .execution_info_address
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?;
        let target = match *address {
            Some(existing) => GuestAddress(existing),
            None => self.processes.allocate_shared_kernel_memory(
                crate::loader::XEX_EXECUTION_INFO_SIZE,
                16,
                MemoryPermissions::READ_WRITE,
            )?,
        };
        self.processes
            .write_shared_kernel_bytes(target, &info.to_guest_bytes())?;
        *address = Some(target.0);
        Ok(())
    }

    /// Signs user 0 in with a local profile (`None` signs out). Without a
    /// profile the guest sees an unsigned user, as on a console with no profile.
    pub fn set_user_profile(&self, profile: Option<UserProfile>) {
        *self.user_profile.lock().expect("profile poisoned") = profile;
    }

    /// Drains the audio frames the guest submitted (256 samples x 6 channels,
    /// interleaved f32).
    pub fn take_audio_frames(&self) -> Vec<Vec<f32>> {
        self.audio.lock().expect("audio poisoned").take_frames()
    }

    /// Frames submitted so far and frames dropped because nobody drained them.
    pub fn audio_frame_counts(&self) -> (u64, u64) {
        let audio = self.audio.lock().expect("audio poisoned");
        (audio.submitted_frames(), audio.dropped_frames())
    }

    /// Makes the display and audio interrupts follow guest time (instructions
    /// retired plus credited sleeps, in time-base ticks) instead of the host
    /// clock, so they land at the same guest points on any machine.
    /// Pins a runnable guest thread to the hardware thread it runs on: with several
    /// threads and several hardware threads this models threads that run side by side,
    /// so a high-priority spinner cannot starve the rest. Off by default.
    pub fn set_sticky_cpu_assignment(&self, enabled: bool) {
        self.sticky_cpu.store(enabled, Ordering::Release);
    }

    /// Makes guest waits non-blocking for the host: a thread that would block asks to retry
    /// its system call and yields, and timeouts count guest ticks. Off by default; the
    /// host-blocking waits remain for callers that rely on them.
    pub fn set_cooperative_waits(&self, enabled: bool) {
        self.cooperative.enabled.store(enabled, Ordering::Release);
    }

    pub fn set_deterministic_interrupts(&self, enabled: bool) {
        self.deterministic_interrupts
            .store(enabled, Ordering::Release);
    }

    /// Interrupt time in the clock's tick units: host time, or guest time when deterministic.
    fn interrupt_clock_ticks(&self) -> u64 {
        self.clock.interrupt_time_ticks()
    }

    /// Opt in to the timed audio frame requests (the registered client
    /// callbacks, 187.5 times a second each, delivered like the display interrupt).
    pub fn set_audio_callbacks_enabled(&self, enabled: bool) {
        self.audio_callbacks_enabled
            .store(enabled, Ordering::Release);
    }

    /// Queues the callbacks of audio clients whose frame is due. They run as
    /// DPC-level guest calls on the running hardware thread (the console uses
    /// a dedicated one); at most one request is outstanding at a time.
    fn raise_audio_callbacks(&self, hardware_thread: u8) -> Result<(), KernelError> {
        if !self.audio_callbacks_enabled.load(Ordering::Acquire) {
            return Ok(());
        }
        let backlog = self
            .pending_graphics_interrupts
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .len();
        if backlog > 0 {
            return Ok(());
        }
        let due = self
            .audio
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .due_clients(self.interrupt_clock_ticks(), self.clock.tick_frequency);
        let mut pending = self
            .pending_graphics_interrupts
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?;
        for client in due.into_iter().take(1) {
            pending.push_back(PendingGraphicsInterrupt {
                process_id: client.process_id,
                callback: client.callback,
                user_data: 0,
                source: client.context_address,
                target_cpu: hardware_thread,
            });
        }
        Ok(())
    }

    /// Opt in to the timed display (vblank) graphics interrupt. Off by default
    /// until the frames it lets the guest submit beyond the first are modelled.
    pub fn set_display_interrupts_enabled(&self, enabled: bool) {
        self.display_interrupts_enabled
            .store(enabled, Ordering::Release);
    }

    fn refresh_ke_timestamp_bundle(&self) -> Result<(), KernelError> {
        write_ke_timestamp_bundle(&self.processes, &self.clock)
    }

    fn register_default_thread_shims(&self) -> Result<(), KernelError> {
        const CREATE_SUSPENDED: u32 = 0x0000_0001;
        const SYSTEM_THREAD: u32 = 0x0000_0002;
        const TLS_STATIC: u32 = 0x0000_0008;
        const PRIORITY_CLASS_1: u32 = 0x0000_0020;
        const PRIORITY_CLASS_2: u32 = 0x0000_0040;
        const RETURN_KTHREAD_PTR: u32 = 0x0000_0080;
        const TITLE_EXECUTION_THREAD: u32 = 0x0000_0100;
        const HIDDEN: u32 = 0x0000_0400;
        const AFFINITY_FLAGS: u32 = 0x3F00_0000;
        const SUPPORTED_FLAGS: u32 = CREATE_SUSPENDED
            | SYSTEM_THREAD
            | TLS_STATIC
            | PRIORITY_CLASS_1
            | PRIORITY_CLASS_2
            | RETURN_KTHREAD_PTR
            | TITLE_EXECUTION_THREAD
            | HIDDEN
            | AFFINITY_FLAGS;

        let processes = self.processes.clone();
        let scheduler = self.scheduler.clone();
        let guest_objects = self.guest_objects.clone();
        let objects = self.objects.clone();
        let next_thread_id = self.next_thread_id.clone();
        let create_thread: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 7 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle_pointer = GuestAddress(arguments[0] as u32);
            let requested_stack_size = arguments[1] as u32;
            let thread_id_pointer = GuestAddress(arguments[2] as u32);
            let start_address = arguments[4] as u32;
            let start_context = arguments[5] as u32;
            let flags = arguments[6] as u32;
            if start_address == 0
                || flags & !SUPPORTED_FLAGS != 0
                || flags & SYSTEM_THREAD != 0
                || flags & PRIORITY_CLASS_1 != 0 && flags & PRIORITY_CLASS_2 != 0
            {
                return Err(if flags & SYSTEM_THREAD != 0 {
                    STATUS_NOT_SUPPORTED
                } else {
                    STATUS_INVALID_PARAMETER
                });
            }
            let start_region = processes
                .query_memory(context.process_id, GuestAddress(start_address))
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if !start_region.permissions.execute {
                return Err(STATUS_ACCESS_DENIED);
            }
            for pointer in [handle_pointer, thread_id_pointer] {
                if pointer.0 != 0 {
                    let previous = processes
                        .read_guest_bytes(context.process_id, pointer, 4)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    processes
                        .write_guest_bytes(context.process_id, pointer, &previous)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
            }
            if handle_pointer.0 != 0
                && thread_id_pointer.0 != 0
                && (handle_pointer.0 as u64) < thread_id_pointer.0 as u64 + 4
                && (thread_id_pointer.0 as u64) < handle_pointer.0 as u64 + 4
            {
                return Err(STATUS_INVALID_PARAMETER);
            }

            let requested_stack_size = if requested_stack_size == 0 {
                0x1_0000
            } else {
                requested_stack_size.max(0x4000)
            };
            let stack_size = requested_stack_size
                .checked_add(0xFFF)
                .map(|size| size & !0xFFF)
                .filter(|size| *size <= 0x0400_0000)
                .ok_or(STATUS_INVALID_PARAMETER)?;
            let stack_base = processes
                .allocate_memory(
                    context.process_id,
                    None,
                    stack_size as usize,
                    0x1000,
                    MemoryPermissions::READ_WRITE,
                )
                .map_err(|_| STATUS_NO_MEMORY)?;
            let kthread_address = match processes.allocate_memory(
                context.process_id,
                None,
                GUEST_KTHREAD_SIZE,
                0x1000,
                MemoryPermissions::READ_WRITE,
            ) {
                Ok(address) => address,
                Err(_) => {
                    let _ = processes.unmap_memory(context.process_id, stack_base);
                    return Err(STATUS_NO_MEMORY);
                }
            };

            let thread_id = next_thread_id.fetch_add(1, Ordering::Relaxed);
            if thread_id == 0 || thread_id == u32::MAX {
                let _ = processes.unmap_memory(context.process_id, kthread_address);
                let _ = processes.unmap_memory(context.process_id, stack_base);
                return Err(STATUS_NO_MEMORY);
            }
            let mut affinity_mask = 0u32;
            for cpu in 0..6u32 {
                if flags & (1 << (24 + cpu)) != 0 {
                    affinity_mask |= 1 << cpu;
                }
            }
            if affinity_mask == 0 {
                affinity_mask = 0x3F;
            }
            let priority = if flags & PRIORITY_CLASS_2 != 0 {
                10
            } else if flags & PRIORITY_CLASS_1 != 0 {
                9
            } else {
                8
            };
            let mut thread = match GuestThread::new(
                thread_id,
                stack_base.0,
                stack_size,
                start_address,
                start_context,
                priority,
                affinity_mask,
            ) {
                Ok(thread) => thread,
                Err(error) => {
                    let _ = processes.unmap_memory(context.process_id, kthread_address);
                    let _ = processes.unmap_memory(context.process_id, stack_base);
                    return Err(kernel_error_status(error));
                }
            };
            thread.context.lr = u64::from(THREAD_EXIT_TRAMPOLINE);
            let startup = arguments[3] as u32;
            if startup != 0 {
                // With an XAPI startup routine the thread begins there and is handed the
                // real entry point and its context.
                thread.context.pc = startup;
                thread.context.gpr[3] = u64::from(start_address);
                thread.context.gpr[4] = u64::from(start_context);
            }
            if flags & CREATE_SUSPENDED != 0 {
                thread.state = GuestThreadState::Suspended;
                thread.suspend_count = 1;
            }
            let mut guest_thread = GuestKThread::default();
            guest_thread.set_dispatcher_header(
                initialized_dispatcher_header(kthread_address, GuestObjectType::Thread as u8, 0)
                    .map_err(kernel_error_status)?,
            );
            guest_thread.set_stack_base(stack_base.0 + stack_size);
            guest_thread.set_stack_limit(stack_base.0);
            guest_thread.set_thread_state(if flags & CREATE_SUSPENDED != 0 {
                GuestKThreadState::Waiting
            } else {
                GuestKThreadState::Initialized
            });
            guest_thread.set_suspend_count(u8::from(flags & CREATE_SUSPENDED != 0));
            guest_thread.set_priority(priority as u8);
            guest_thread.set_base_priority(priority as u8);
            guest_thread.set_base_priority_copy(priority as u8);
            guest_thread.set_max_dynamic_priority(17);
            guest_thread.set_thread_id(thread_id);
            guest_thread.set_start_address(start_address);
            if processes
                .write_guest_bytes(context.process_id, kthread_address, &guest_thread.encode())
                .is_err()
            {
                let _ = processes.unmap_memory(context.process_id, kthread_address);
                let _ = processes.unmap_memory(context.process_id, stack_base);
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle = match objects.create_thread_object(false, None) {
                Ok(handle) => handle,
                Err(error) => {
                    let _ = processes.unmap_memory(context.process_id, kthread_address);
                    let _ = processes.unmap_memory(context.process_id, stack_base);
                    return Err(kernel_error_status(error));
                }
            };
            if let Err(error) = processes.attach_thread(context.process_id, thread_id) {
                let _ = objects.close(handle);
                let _ = processes.unmap_memory(context.process_id, kthread_address);
                let _ = processes.unmap_memory(context.process_id, stack_base);
                return Err(kernel_error_status(error));
            }
            if let Err(error) = scheduler.register_thread(thread) {
                let _ = processes.detach_thread(context.process_id, thread_id);
                let _ = objects.close(handle);
                let _ = processes.unmap_memory(context.process_id, kthread_address);
                let _ = processes.unmap_memory(context.process_id, stack_base);
                return Err(kernel_error_status(error));
            }
            guest_objects
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .insert(
                    handle,
                    GuestObjectBinding {
                        process_id: context.process_id,
                        address: kthread_address,
                        thread_id: Some(thread_id),
                    },
                );
            if flags & CREATE_SUSPENDED == 0 {
                scheduler
                    .make_ready(thread_id)
                    .map_err(kernel_error_status)?;
            }
            sync_guest_thread_state_for(&processes, &scheduler, &guest_objects, thread_id)
                .map_err(kernel_error_status)?;
            let returned_handle = if flags & RETURN_KTHREAD_PTR != 0 {
                kthread_address.0
            } else {
                handle
            };
            if handle_pointer.0 != 0 {
                processes
                    .write_guest_bytes(
                        context.process_id,
                        handle_pointer,
                        &returned_handle.to_be_bytes(),
                    )
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            }
            if thread_id_pointer.0 != 0 {
                processes
                    .write_guest_bytes(
                        context.process_id,
                        thread_id_pointer,
                        &thread_id.to_be_bytes(),
                    )
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            }
            let _ignored_creation_flags = flags & (TLS_STATIC | TITLE_EXECUTION_THREAD | HIDDEN);
            let _xapi_thread_startup = arguments[3] as u32;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("ExCreateThread".to_owned()),
            create_thread,
        )?;

        let processes = self.processes.clone();
        let scheduler = self.scheduler.clone();
        let guest_objects = self.guest_objects.clone();
        let objects = self.objects.clone();
        let callback_frames = self.callback_frames.clone();
        let pending_terminations = self.pending_terminations.clone();
        let irql_by_thread = self.irql_by_thread.clone();
        let kpcr_by_thread = self.kpcr_by_thread.clone();
        let terminate_thread: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.is_empty() {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let status = arguments[0] as u32 as i32;
            let (handle, binding) = guest_objects
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .iter()
                .find(|(_, binding)| {
                    binding.process_id == context.process_id
                        && binding.thread_id == Some(context.thread_id)
                })
                .map(|(handle, binding)| (*handle, *binding))
                .ok_or(STATUS_INVALID_PARAMETER)?;
            let queued_apcs = scheduler
                .queued_apcs(context.thread_id)
                .map_err(kernel_error_status)?;
            let callback_active = callback_frames
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .get(&context.thread_id)
                .is_some_and(|frames| !frames.is_empty());
            let queued_rundown = queued_apcs.iter().any(|apc| apc.rundown_routine != 0);
            let already_pending = pending_terminations
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .contains_key(&context.thread_id);
            if already_pending || callback_active || queued_rundown {
                if !already_pending {
                    for apc in &queued_apcs {
                        let bytes = processes
                            .read_guest_bytes(
                                context.process_id,
                                GuestAddress(apc.apc_address),
                                crate::kernel_abi::GUEST_APC_SIZE,
                            )
                            .map_err(|_| STATUS_INVALID_PARAMETER)?;
                        let guest_apc =
                            GuestApc::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
                        if guest_apc.object_type != GuestObjectType::Apc as u16
                            || guest_apc.enqueued == 0
                            || guest_apc.thread != binding.address.0
                        {
                            return Err(STATUS_INVALID_PARAMETER);
                        }
                    }
                    pending_terminations
                        .lock()
                        .map_err(|_| STATUS_NOT_SUPPORTED)?
                        .insert(
                            context.thread_id,
                            PendingThreadTermination {
                                status,
                                rundown_apcs: queued_apcs.into(),
                                active_rundown: false,
                            },
                        );
                }
                if let Err(error) = scheduler.make_runnable_for_termination(context.thread_id) {
                    pending_terminations
                        .lock()
                        .map_err(|_| STATUS_NOT_SUPPORTED)?
                        .remove(&context.thread_id);
                    return Err(kernel_error_status(error));
                }
                if let Err(error) = sync_guest_thread_state_for(
                    &processes,
                    &scheduler,
                    &guest_objects,
                    context.thread_id,
                ) {
                    pending_terminations
                        .lock()
                        .map_err(|_| STATUS_NOT_SUPPORTED)?
                        .remove(&context.thread_id);
                    return Err(kernel_error_status(error));
                }
                objects.notify_waiters();
                return Ok(0);
            }
            let kpcr_address = kpcr_by_thread
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .get(&context.thread_id)
                .copied();
            if let Some(kpcr_address) = kpcr_address {
                let bytes = processes
                    .read_guest_bytes(
                        binding.process_id,
                        kpcr_address,
                        crate::kernel_abi::GUEST_KPCR_SIZE,
                    )
                    .map_err(kernel_error_status)?;
                let mut kpcr = GuestKpcr::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
                if kpcr.current_thread() == binding.address.0 {
                    kpcr.set_current_thread(0);
                    kpcr.set_current_irql(0);
                    kpcr.set_dpc_active(0);
                    let prcb_address = GuestAddress(kpcr.prcb_pointer());
                    let prcb_bytes = processes
                        .read_guest_bytes(
                            binding.process_id,
                            prcb_address,
                            crate::kernel_abi::GUEST_KPRCB_SIZE,
                        )
                        .map_err(kernel_error_status)?;
                    let mut prcb = crate::kernel_abi::GuestKprcb::decode(&prcb_bytes)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    prcb.set_current_thread(0);
                    prcb.set_dpc_active(0);
                    processes
                        .write_guest_bytes(binding.process_id, kpcr_address, &kpcr.encode())
                        .map_err(kernel_error_status)?;
                    processes
                        .write_guest_bytes(binding.process_id, prcb_address, &prcb.encode())
                        .map_err(kernel_error_status)?;
                }
            }
            terminate_guest_thread_for_runtime(
                &objects,
                &processes,
                &scheduler,
                &guest_objects,
                context.thread_id,
                status,
            )
            .map_err(kernel_error_status)?;
            objects.notify_waiters();
            callback_frames
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .remove(&context.thread_id);
            irql_by_thread
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .remove(&context.thread_id);
            kpcr_by_thread
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .remove(&context.thread_id);
            let _ = handle;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("ExTerminateThread".to_owned()),
            terminate_thread,
        )?;
        Ok(())
    }

    /// XeCryptRandom(PVOID buffer, DWORD size) writes opaque pseudo-random
    /// bytes to the calling process. Canary uses a random-device-seeded
    /// Mersenne Twister; we use a fresh host-randomized hasher instead of
    /// exposing deterministic emulator state as a random seed. This is not
    /// a cryptographically certified random-number generator.
    fn register_default_crypt_shims(&self) -> Result<(), KernelError> {
        let processes = self.processes.clone();
        let xecrypt_random: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = arguments[0] as u32;
            let size = arguments[1] as u32 as usize;
            if size == 0 {
                return Ok(0);
            }
            // Reject wrapping pointers and unreasonable allocations from
            // corrupted guest arguments before allocating host memory.
            const MAX_RANDOM_BYTES_PER_CALL: usize = 16 * 1024 * 1024;
            if address == 0
                || size > MAX_RANDOM_BYTES_PER_CALL
                || address.checked_add(size as u32 - 1).is_none()
            {
                return Err(STATUS_INVALID_PARAMETER);
            }

            let random_source = std::collections::hash_map::RandomState::new();
            let mut output = vec![0_u8; size];
            for (index, chunk) in output.chunks_mut(8).enumerate() {
                let block = random_source.hash_one(index).to_ne_bytes();
                chunk.copy_from_slice(&block[..chunk.len()]);
            }
            processes
                .write_guest_bytes(context.process_id, GuestAddress(address), &output)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            // The export has a void return type in the Xbox kernel ABI.
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("XeCryptRandom".to_owned()),
            xecrypt_random,
        )?;
        Ok(())
    }

    fn register_default_pool_shims(&self) -> Result<(), KernelError> {
        let processes = self.processes.clone();
        let allocations = self.pool_allocations.clone();
        let allocate_pool: ContextualKernelCall = Arc::new(move |_context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let pool_type = arguments[0] as u32;
            let requested_size = arguments[1] as u32;
            let tag = arguments.get(2).copied().unwrap_or(0) as u32;
            // Xbox 360's classic pool types occupy 0..=6. Session and
            // executable pool variants are deliberately not advertised yet.
            if pool_type > 6 || requested_size == 0 || (requested_size as i32) < 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let size = (requested_size as usize)
                .checked_add(15)
                .map(|value| value & !15)
                .ok_or(STATUS_INVALID_PARAMETER)?;
            let address = processes
                .allocate_shared_kernel_memory(size, 16, MemoryPermissions::READ_WRITE)
                .map_err(|_| STATUS_NO_MEMORY)?;
            let mut table = allocations.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
            if table
                .insert(
                    address.0,
                    KernelPoolAllocation {
                        size,
                        pool_type,
                        tag,
                    },
                )
                .is_some()
            {
                let _ = processes.unmap_shared_kernel_memory(address);
                return Err(STATUS_NOT_SUPPORTED);
            }
            Ok(address.0 as u64)
        });
        for name in [
            "ExAllocatePool",
            "ExAllocatePoolWithTag",
            "ExAllocatePoolTypeWithTag",
        ] {
            self.exports.bind_contextual_export(
                &self.modules,
                "xboxkrnl.exe",
                &KernelImportSymbol::Name(name.to_owned()),
                allocate_pool.clone(),
            )?;
        }

        let processes = self.processes.clone();
        let allocations = self.pool_allocations.clone();
        let free_pool: ContextualKernelCall = Arc::new(move |_context, arguments| {
            let Some(address) = arguments.first().map(|value| *value as u32) else {
                return Err(STATUS_INVALID_PARAMETER);
            };
            if address == 0 {
                return Ok(0);
            }
            let allocation = allocations
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .get(&address)
                .copied()
                .ok_or(STATUS_INVALID_PARAMETER)?;
            processes
                .unmap_shared_kernel_memory(GuestAddress(address))
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            allocations
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .remove(&address);
            let _ = allocation;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("ExFreePool".to_owned()),
            free_pool,
        )?;

        let allocations = self.pool_allocations.clone();
        let query_pool: ContextualKernelCall = Arc::new(move |_context, arguments| {
            let Some(address) = arguments.first().map(|value| *value as u32) else {
                return Err(STATUS_INVALID_PARAMETER);
            };
            let table = allocations.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
            let allocation = table.get(&address).ok_or(STATUS_INVALID_PARAMETER)?;
            let _pool_metadata = (allocation.pool_type, allocation.tag);
            Ok(allocation.size as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("ExQueryPoolBlockSize".to_owned()),
            query_pool,
        )?;
        Ok(())
    }

    /// Provides CPU-visible allocations in an isolated guest physical
    /// address window. GPU/MMIO aliases and cache-coherency are not modeled.
    fn register_default_physical_memory_shims(&self) -> Result<(), KernelError> {
        let processes = self.processes.clone();
        let allocations = self.physical_allocations.clone();
        let allocate: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 6 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let size = arguments[1] as u32;
            let protect = arguments[2] as u32;
            let min_range = arguments[3] as u32;
            let max_range = arguments[4] as u32;
            let requested_alignment = arguments[5] as u32;
            // The initial heap accepts only unrestricted physical ranges.
            // Unsupported requests fail without exposing host memory.
            if size == 0
                || size > 128 * 1024 * 1024
                || protect & 0x6 == 0
                || min_range != 0
                || max_range != u32::MAX
            {
                return Ok(0);
            }
            // X_MEM_LARGE_PAGES is 64 KiB; X_MEM_16MB_PAGES is 16 MiB.
            let page_size: u32 = if protect & 0x1000_0000 != 0 {
                0x0100_0000
            } else if protect & 0x2000_0000 != 0 {
                0x10000
            } else {
                0x1000
            };
            let Some(adjusted_size) = size
                .checked_add(page_size - 1)
                .map(|value| value & !(page_size - 1))
            else {
                return Ok(0);
            };
            let alignment = requested_alignment.max(page_size);
            if !alignment.is_power_of_two() || alignment > 0x0100_0000 {
                return Ok(0);
            }
            let permissions = if protect & 4 != 0 {
                MemoryPermissions::READ_WRITE
            } else {
                MemoryPermissions::READ_ONLY
            };
            let result = processes.with_address_space_mut(context.process_id, |space| {
                space.map_first_fit(
                    adjusted_size as usize,
                    alignment,
                    GuestAddress(0xA000_0000),
                    0xB000_0000,
                    permissions,
                )
            });
            let Ok(Ok(address)) = result else {
                return Ok(0);
            };
            allocations
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .insert((context.process_id, address.0), protect);
            Ok(address.0 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("MmAllocatePhysicalMemoryEx".to_owned()),
            allocate.clone(),
        )?;
        let simple_allocate: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 3 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            allocate(
                context,
                &[
                    arguments[0],
                    arguments[1],
                    arguments[2],
                    0,
                    u32::MAX as u64,
                    0,
                ],
            )
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("MmAllocatePhysicalMemory".to_owned()),
            simple_allocate,
        )?;

        let processes = self.processes.clone();
        let allocations = self.physical_allocations.clone();
        let free: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = arguments[1] as u32;
            let mut guard = allocations.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
            if guard.remove(&(context.process_id, address)).is_some() {
                processes
                    .unmap_memory(context.process_id, GuestAddress(address))
                    .map_err(kernel_error_status)?;
            }
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("MmFreePhysicalMemory".to_owned()),
            free,
        )?;

        let processes = self.processes.clone();
        let allocations = self.physical_allocations.clone();
        let get_physical_address: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            if !(0xA000_0000..0xB000_0000).contains(&address) {
                return Ok(0);
            }
            let Ok(region) = processes.query_memory(context.process_id, GuestAddress(address))
            else {
                return Ok(0);
            };
            if !allocations
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .contains_key(&(context.process_id, region.base.0))
            {
                return Ok(0);
            }
            // Xenia's PhysicalHeap maps 0xA0000000 + offset to physical
            // address 'offset'. The actual GPU-visible alias remains future work.
            Ok(address.wrapping_sub(0xA000_0000) as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("MmGetPhysicalAddress".to_owned()),
            get_physical_address,
        )?;

        let processes = self.processes.clone();
        let allocations = self.physical_allocations.clone();
        let query_size: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            if !allocations
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .contains_key(&(context.process_id, address))
            {
                return Ok(0);
            }
            Ok(processes
                .query_memory(context.process_id, GuestAddress(address))
                .map(|region| region.size as u64)
                .unwrap_or(0))
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("MmQueryAllocationSize".to_owned()),
            query_size,
        )?;

        let allocations = self.physical_allocations.clone();
        let query_protect: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            Ok(allocations
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .get(&(context.process_id, address))
                .copied()
                .unwrap_or(0) as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("MmQueryAddressProtect".to_owned()),
            query_protect,
        )?;
        Ok(())
    }

    /// Minimal isolated Xbox NT I/O layer. Guest paths are validated and
    /// resolved in-memory; no host path or writable directory is implicitly
    /// exposed. The current syscall window supplies eight GPR parameters,
    /// so extended NT file options still require typed stack-argument support.
    /// Expose the guest-visible GPU state for a future backend-neutral
    /// command processor. Reading this state does not render any frames.
    pub fn guest_gpu_state(&self) -> GuestGpuState {
        self.gpu.clone()
    }

    /// Canary-compatible video identity and engine-query exports. These
    /// intentionally provide no GPU rendering: command processor, shader
    /// translation and ring-buffer execution remain separate dependencies.
    fn register_default_video_query_shims(&self) -> Result<(), KernelError> {
        for (name, result) in [
            ("VdInitializeEngines", 1_u64),
            ("VdShutdownEngines", 0),
            ("VdGetGraphicsAsicID", 0x11),
            ("VdEnableDisableClockGating", 0),
            ("VdSetSystemCommandBufferGpuIdentifierAddress", 0),
        ] {
            let gpu = self.gpu.clone();
            let call: ContextualKernelCall = Arc::new(move |_context, _arguments| {
                match name {
                    "VdInitializeEngines" => gpu.acquire_command_processor(),
                    "VdShutdownEngines" => gpu.release_command_processor(),
                    _ => {}
                }
                Ok(result)
            });
            self.exports.bind_contextual_export(
                &self.modules,
                "xboxkrnl.exe",
                &KernelImportSymbol::Name(name.to_owned()),
                call,
            )?;
        }

        // XSDK's observed console mode at title entry: progressive 1920x1080,
        // widescreen/high-definition, 59.94 Hz, video standard 1. This explicit
        // compatibility profile is not a reproduction of the proprietary boot.
        let processes = self.processes.clone();
        let query_video_mode: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            if address == 0 || address & 3 != 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let fields = [
                1920_u32,
                1080,
                0,
                1,
                1,
                59.94_f32.to_bits(),
                1,
                0x94,
                1,
                0,
                0,
                0,
            ];
            let mut bytes = [0_u8; 48];
            for (index, value) in fields.into_iter().enumerate() {
                bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_be_bytes());
            }
            processes
                .write_guest_bytes(context.process_id, GuestAddress(address), &bytes)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("VdQueryVideoMode".to_owned()),
            query_video_mode,
        )?;

        // Canary's VdCallGraphicsNotificationRoutines accepts the display event
        // (1), ignores its opaque scaling payload, and returns success. XSDK
        // uses this notification while opening its front buffers; it does not
        // program scanout or execute GPU work.
        let display_notification: ContextualKernelCall = Arc::new(move |_context, arguments| {
            if arguments.len() < 2 || arguments[0] as u32 != 1 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("VdCallGraphicsNotificationRoutines".to_owned()),
            display_notification,
        )?;

        // Matches the Canary stub: a 0x94-byte system command header
        // initialized with the sentinel identifier 0xBEEF0000 and a
        // secondary identifier at p1. No graphics commands are executed.
        let processes = self.processes.clone();
        let system_command_buffer: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let first = arguments[0] as u32;
            let second = arguments[1] as u32;
            if first == 0 || second == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            processes
                .write_guest_bytes(context.process_id, GuestAddress(first), &[0; 0x94])
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            processes
                .write_memory(context.process_id, GuestAddress(first), 0xBEEF_0000)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            processes
                .write_memory(context.process_id, GuestAddress(second), 0xBEEF_0001)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("VdGetSystemCommandBuffer".to_owned()),
            system_command_buffer,
        )?;

        let processes = self.processes.clone();
        let gpu = self.gpu.clone();
        let initialize_ring: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let physical = arguments[0] as u32;
            let log2 = arguments[1] as u32;
            if !(12..=24).contains(&log2) {
                return Err(STATUS_INVALID_PARAMETER);
            }
            // Canary's command processor stores the base as a 32-bit
            // physical address and sizes it in 8-byte units.
            let size_bytes = 1_u32 << (log2 + 3);
            if physical & 3 != 0
                || physical
                    .checked_add(size_bytes)
                    .is_none_or(|end| end > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE)
            {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let guest_address = crate::physical_memory::gpu_physical_to_guest_address(physical)
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .0;
            let region = processes
                .query_memory(context.process_id, GuestAddress(guest_address))
                .map_err(|_| STATUS_MEMORY_NOT_ALLOCATED)?;
            let ring_end = u64::from(guest_address) + u64::from(size_bytes);
            let region_end = u64::from(region.base.0) + region.size as u64;
            if ring_end > region_end || !region.permissions.read || !region.permissions.write {
                return Err(STATUS_INVALID_PARAMETER);
            }

            // Canary CommandProcessor::InitializeRingBuffer clears the full
            // primary ring after resetting its pointers. Do the same only
            // after the complete physical range and mapping have been checked.
            const ZERO_CHUNK_BYTES: usize = 64 * 1024;
            let zeroes = [0_u8; ZERO_CHUNK_BYTES];
            let mut offset = 0_u32;
            while offset < size_bytes {
                let count = (size_bytes - offset).min(ZERO_CHUNK_BYTES as u32) as usize;
                processes
                    .write_guest_bytes(
                        context.process_id,
                        GuestAddress(guest_address + offset),
                        &zeroes[..count],
                    )
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                offset += count as u32;
            }

            gpu.initialize_ring(physical, log2)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("VdInitializeRingBuffer".to_owned()),
            initialize_ring,
        )?;

        let gpu = self.gpu.clone();
        let processes = self.processes.clone();
        let register_writeback: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let physical_address = arguments[0] as u32;
            let block_size_log2 = arguments[1] as u32;
            let guest_address =
                crate::physical_memory::gpu_physical_to_guest_address(physical_address)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let region = processes
                .query_memory(context.process_id, guest_address)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let writeback_end = u64::from(guest_address.0) + 4;
            let region_end = u64::from(region.base.0) + region.size as u64;
            if writeback_end > region_end || !region.permissions.write {
                return Err(STATUS_INVALID_PARAMETER);
            }
            // Registration is not a GPU completion event. Do not initialize
            // or overwrite the guest word here; RPTR is published only after
            // the command processor has actually retired guest work.
            gpu.enable_read_pointer_writeback(physical_address, block_size_log2)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("VdEnableRingBufferRPtrWriteBack".to_owned()),
            register_writeback,
        )?;

        let gpu = self.gpu.clone();
        let processes = self.processes.clone();
        let pending_graphics_interrupts = self.pending_graphics_interrupts.clone();
        let register_interrupt: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let callback = guest_ppc_pointer(arguments[0])?;
            let user_data = guest_ppc_pointer(arguments[1])?;
            if callback != 0 {
                if callback & 3 != 0 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                let region = processes
                    .query_memory(context.process_id, GuestAddress(callback))
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                let callback_end = u64::from(callback) + 4;
                let region_end = u64::from(region.base.0) + region.size as u64;
                if callback_end > region_end {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                if !region.permissions.execute {
                    return Err(STATUS_ACCESS_DENIED);
                }
            }
            // Replacing or unregistering the callback invalidates queued events
            // captured under the previous registration.
            gpu.set_interrupt_callback(context.process_id, callback, user_data);
            pending_graphics_interrupts
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .retain(|event| event.process_id != context.process_id);
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("VdSetGraphicsInterruptCallback".to_owned()),
            register_interrupt,
        )?;

        // Canary's VdSwap builds a 64-DWORD command buffer in the primary
        // ring. It translates the front-buffer texture fetch from the guest
        // CPU alias to the GPU physical aperture and appends the Xenia PM4
        // swap marker. This prepares guest commands; it does not present a
        // frame or claim GPU completion.
        let processes = self.processes.clone();
        let allocations = self.physical_allocations.clone();
        let swap: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 10 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let buffer = guest_ppc_pointer(arguments[0])?;
            let fetch_pointer = guest_ppc_pointer(arguments[1])?;
            let frontbuffer_pointer = guest_ppc_pointer(arguments[5])?;
            let texture_format_pointer = guest_ppc_pointer(arguments[6])?;
            let color_space_pointer = guest_ppc_pointer(arguments[7])?;
            let width_pointer = guest_ppc_pointer(arguments[8])?;
            let height_pointer = guest_ppc_pointer(arguments[9])?;
            let pointers = [
                buffer,
                fetch_pointer,
                frontbuffer_pointer,
                texture_format_pointer,
                color_space_pointer,
                width_pointer,
                height_pointer,
            ];
            if pointers
                .iter()
                .any(|address| *address == 0 || *address & 3 != 0)
            {
                return Err(STATUS_INVALID_PARAMETER);
            }

            let read_u32 = |address: u32| -> Result<u32, NtStatus> {
                let bytes = processes
                    .read_guest_bytes(context.process_id, GuestAddress(address), 4)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(u32::from_be_bytes(
                    bytes.try_into().map_err(|_| STATUS_INVALID_PARAMETER)?,
                ))
            };
            let fetch_bytes = processes
                .read_guest_bytes(context.process_id, GuestAddress(fetch_pointer), 24)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut fetch = [0_u32; 6];
            for (index, word) in fetch.iter_mut().enumerate() {
                let start = index * 4;
                *word = u32::from_be_bytes(
                    fetch_bytes[start..start + 4]
                        .try_into()
                        .expect("four-byte texture fetch word"),
                );
            }
            // FetchConstantType::kTexture.
            if fetch[0] & 0x3 != 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }

            let frontbuffer_virtual = read_u32(frontbuffer_pointer)?;
            let texture_format = read_u32(texture_format_pointer)?;
            let color_space = read_u32(color_space_pointer)?;
            let width = read_u32(width_pointer)?;
            let height = read_u32(height_pointer)?;
            if !matches!(texture_format, 6 | 54) || color_space != 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            if width == 0
                || height == 0
                || width != (fetch[2] & 0x1FFF) + 1
                || height != ((fetch[2] >> 13) & 0x1FFF) + 1
            {
                return Err(STATUS_INVALID_PARAMETER);
            }

            let fetch_virtual_base = ((fetch[1] >> 12) & 0x000F_FFFF) << 12;
            if frontbuffer_virtual != fetch_virtual_base
                || !(0xA000_0000..0xB000_0000).contains(&frontbuffer_virtual)
            {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let frontbuffer_region = processes
                .query_memory(context.process_id, GuestAddress(frontbuffer_virtual))
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if !frontbuffer_region.permissions.read
                || !allocations
                    .lock()
                    .map_err(|_| STATUS_NOT_SUPPORTED)?
                    .contains_key(&(context.process_id, frontbuffer_region.base.0))
            {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let physical_address = frontbuffer_virtual - 0xA000_0000;
            if physical_address >= crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE
                || physical_address & 0xFFF != 0
            {
                return Err(STATUS_INVALID_PARAMETER);
            }

            // Canary writes the 64 dwords wherever the title points: the primary ring or, as
            // D3D does here, space it reserved inside an indirect buffer. Both are GPU-visible
            // guest memory, so require the physical alias and a writable region.
            let buffer_end = u64::from(buffer) + 64 * 4;
            if buffer & 3 != 0 || buffer < 0xA000_0000 || buffer_end > 0xB000_0000 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let buffer_region = processes
                .query_memory(context.process_id, GuestAddress(buffer))
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let buffer_region_end = u64::from(buffer_region.base.0) + buffer_region.size as u64;
            if buffer_end > buffer_region_end || !buffer_region.permissions.write {
                return Err(STATUS_INVALID_PARAMETER);
            }

            // Replace only the virtual base field with the physical texture
            // page. All remaining fetch metadata is preserved bit-for-bit.
            fetch[1] = (fetch[1] & 0xFFF) | ((physical_address >> 12) << 12);
            let mut words = [0x8000_0000_u32; 64];
            words[0] = (5 << 16) | 0x4800; // Type-0: six texture-fetch DWORDs.
            words[1..7].copy_from_slice(&fetch);
            words[7] = 0xC003_6400; // Type-3 PM4_XE_SWAP, four payload DWORDs.
            words[8] = u32::from_be_bytes(*b"SWAP");
            words[9] = physical_address;
            words[10] = width;
            words[11] = height;

            let mut output = Vec::with_capacity(64 * 4);
            for word in words {
                output.extend_from_slice(&word.to_be_bytes());
            }
            processes
                .write_guest_bytes(context.process_id, GuestAddress(buffer), &output)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("VdSwap".to_owned()),
            swap,
        )?;
        Ok(())
    }

    /// Guest XAM bootstrap services. The default virtual console runs in UTC
    /// until a title-specific timezone configuration service is connected.
    /// This API writes the full 172-byte Xbox TIME_ZONE_INFORMATION layout
    /// with big-endian UTF-16 names and no daylight transition rules.
    fn register_default_xam_shims(&self) -> Result<(), KernelError> {
        let processes = self.processes.clone();
        let timezone: ContextualKernelCall = Arc::new(move |context, arguments| {
            let pointer = guest_ppc_pointer(*arguments.first().ok_or(STATUS_INVALID_PARAMETER)?)?;
            if pointer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let mut info = [0_u8; 172];
            for (offset, name) in [(4_usize, "UTC"), (88_usize, "UTC")] {
                for (index, character) in name.encode_utf16().enumerate() {
                    let at = offset + index * 2;
                    info[at..at + 2].copy_from_slice(&character.to_be_bytes());
                }
            }
            processes
                .write_guest_bytes(context.process_id, GuestAddress(pointer), &info)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            // TIME_ZONE_ID_UNKNOWN: no daylight changes; bias is zero.
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("GetTimeZoneInformation".to_owned()),
            timezone,
        )?;

        let processes = self.processes.clone();
        let launch_size: ContextualKernelCall = Arc::new(move |context, arguments| {
            let pointer = guest_ppc_pointer(*arguments.first().ok_or(STATUS_INVALID_PARAMETER)?)?;
            if pointer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            processes
                .write_memory(context.process_id, GuestAddress(pointer), 0)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            // No launch data has been configured for this title. XAM
            // returns Win32 ERROR_NOT_FOUND (0x490), not an NTSTATUS.
            Ok(0x490)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamLoaderGetLaunchDataSize".to_owned()),
            launch_size,
        )?;

        let launch_data: ContextualKernelCall = Arc::new(move |_context, _arguments| {
            // A title launched directly (rather than by another title) has
            // no XAM launch data, matching Canary's initial loader state.
            Ok(0x490)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamLoaderGetLaunchData".to_owned()),
            launch_data,
        )?;

        // Canary's cvar default (`avpack`): 8 is HDMI; titles treat anything but 3/4/6/8 as PAL.
        let av_pack: ContextualKernelCall = Arc::new(move |_context, _arguments| Ok(8));
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XGetAVPack".to_owned()),
            av_pack,
        )?;
        // xeXGetGameRegion() indexed by the default xconfig country (103, the same value
        // ExGetXConfigSetting reports): table[103] = 0x00FF in Canary's xam_locale.cc.
        let game_region: ContextualKernelCall = Arc::new(move |_context, _arguments| Ok(0x00FF));
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XGetGameRegion".to_owned()),
            game_region,
        )?;

        // RtlMultiByteToUnicodeN / RtlUnicodeToMultiByteN follow Canary's xboxkrnl_rtl.cc: a
        // plain Latin-1 widening and a narrowing that substitutes '?' above 0xFF. Neither
        // reads or writes past the shorter of the two buffers.
        let processes = self.processes.clone();
        let multibyte_to_unicode: ContextualKernelCall = Arc::new(move |context, arguments| {
            let [destination, destination_len, written, source, source_len] =
                [0, 1, 2, 3, 4].map(|index| arguments.get(index).copied().unwrap_or(0) as u32);
            let copy_len = (destination_len >> 1).min(source_len);
            let bytes = processes
                .read_guest_bytes(context.process_id, GuestAddress(source), copy_len as usize)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let wide = bytes
                .iter()
                .flat_map(|byte| [0, *byte])
                .collect::<Vec<u8>>();
            processes
                .write_guest_bytes(context.process_id, GuestAddress(destination), &wide)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if written != 0 {
                processes
                    .write_memory(context.process_id, GuestAddress(written), copy_len << 1)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            }
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("RtlMultiByteToUnicodeN".to_owned()),
            multibyte_to_unicode,
        )?;
        let processes = self.processes.clone();
        let unicode_to_multibyte: ContextualKernelCall = Arc::new(move |context, arguments| {
            let [destination, destination_len, written, source, source_len] =
                [0, 1, 2, 3, 4].map(|index| arguments.get(index).copied().unwrap_or(0) as u32);
            let copy_len = (source_len >> 1).min(destination_len);
            let wide = processes
                .read_guest_bytes(
                    context.process_id,
                    GuestAddress(source),
                    copy_len as usize * 2,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let narrow = wide
                .chunks_exact(2)
                .map(|pair| {
                    let unit = u16::from_be_bytes([pair[0], pair[1]]);
                    if unit < 256 { unit as u8 } else { b'?' }
                })
                .collect::<Vec<u8>>();
            processes
                .write_guest_bytes(context.process_id, GuestAddress(destination), &narrow)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if written != 0 {
                processes
                    .write_memory(context.process_id, GuestAddress(written), copy_len)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            }
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("RtlUnicodeToMultiByteN".to_owned()),
            unicode_to_multibyte,
        )?;

        // No host controller provider is connected to this runtime. Match Xenia's
        // XamInputGetState behavior for an absent controller instead of inventing
        // neutral input as a successful controller state.
        let gamepad = self.gamepad.clone();
        let input_processes = self.processes.clone();
        let input_get_state: ContextualKernelCall = Arc::new(move |context, arguments| {
            let mut pad = gamepad.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            let state = pad.poll_state();
            drop(pad);
            let (Some((packet, input)), Some(0)) = (state, arguments.first().copied()) else {
                return Ok(u64::from(crate::input::ERROR_DEVICE_NOT_CONNECTED));
            };
            let state_pointer = arguments.get(2).copied().unwrap_or(0) as u32;
            if state_pointer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            input_processes
                .write_guest_bytes(
                    context.process_id,
                    GuestAddress(state_pointer),
                    &crate::input::encode_state(packet, &input),
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamInputGetState".to_owned()),
            input_get_state,
        )?;

        let gamepad = self.gamepad.clone();
        let input_processes = self.processes.clone();
        let input_get_capabilities: ContextualKernelCall = Arc::new(move |context, arguments| {
            let connected = gamepad
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .is_connected();
            if !connected || arguments.first().copied() != Some(0) {
                return Ok(u64::from(crate::input::ERROR_DEVICE_NOT_CONNECTED));
            }
            let pointer = arguments.get(2).copied().unwrap_or(0) as u32;
            if pointer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            input_processes
                .write_guest_bytes(
                    context.process_id,
                    GuestAddress(pointer),
                    &crate::input::encode_capabilities(),
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamInputGetCapabilities".to_owned()),
            input_get_capabilities,
        )?;

        let gamepad = self.gamepad.clone();
        let input_processes = self.processes.clone();
        let input_set_state: ContextualKernelCall = Arc::new(move |context, arguments| {
            let mut pad = gamepad.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            if !pad.is_connected() || arguments.first().copied() != Some(0) {
                return Ok(u64::from(crate::input::ERROR_DEVICE_NOT_CONNECTED));
            }
            let pointer = arguments.get(1).copied().unwrap_or(0) as u32;
            if pointer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let bytes = input_processes
                .read_guest_bytes(context.process_id, GuestAddress(pointer), 4)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            pad.set_vibration(
                u16::from_be_bytes([bytes[0], bytes[1]]),
                u16::from_be_bytes([bytes[2], bytes[3]]),
            );
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamInputSetState".to_owned()),
            input_set_state,
        )?;

        let gamepad = self.gamepad.clone();
        let input_processes = self.processes.clone();
        let input_get_keystroke: ContextualKernelCall = Arc::new(move |context, arguments| {
            // (dwUserIndex, dwFlags, pKeystroke); 0xFF means any user.
            let user = arguments.first().copied().unwrap_or(0) as u32;
            let pointer = arguments.get(2).copied().unwrap_or(0) as u32;
            let mut pad = gamepad.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            if !pad.is_connected() || !(user == 0 || user == 0xFF) {
                return Ok(u64::from(crate::input::ERROR_DEVICE_NOT_CONNECTED));
            }
            if pointer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let Some(keystroke) = pad.next_keystroke() else {
                return Ok(u64::from(crate::input::ERROR_EMPTY));
            };
            drop(pad);
            input_processes
                .write_guest_bytes(
                    context.process_id,
                    GuestAddress(pointer),
                    &crate::input::encode_keystroke(keystroke, 0),
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamInputGetKeystroke".to_owned()),
            input_get_keystroke,
        )?;

        let audio = self.audio.clone();
        let audio_processes = self.processes.clone();
        let register_client: ContextualKernelCall = Arc::new(move |context, arguments| {
            let callback = arguments.first().copied().unwrap_or(0) as u32;
            let output = arguments.get(1).copied().unwrap_or(0) as u32;
            if callback == 0 || output == 0 {
                return Ok(crate::apu::X_E_INVALIDARG);
            }
            let words = audio_processes
                .read_guest_bytes(context.process_id, GuestAddress(callback), 8)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let context_address = audio_processes
                .allocate_shared_kernel_memory(16, 16, MemoryPermissions::READ_WRITE)
                .map_err(|_| STATUS_INSUFFICIENT_RESOURCES_FOR_AUDIO)?;
            audio_processes
                .write_shared_kernel_bytes(context_address, &words[4..8])
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let client = crate::apu::AudioClient {
                callback: u32::from_be_bytes([words[0], words[1], words[2], words[3]]),
                argument: u32::from_be_bytes([words[4], words[5], words[6], words[7]]),
                context_address: context_address.0,
                process_id: context.process_id,
            };
            let Some(handle) = audio
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .register(client)
            else {
                let _ = audio_processes.unmap_shared_kernel_memory(context_address);
                return Ok(crate::apu::X_E_FAIL);
            };
            audio_processes
                .write_memory(context.process_id, GuestAddress(output), handle)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(crate::apu::X_E_SUCCESS)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("XAudioRegisterRenderDriverClient".to_owned()),
            register_client,
        )?;

        let audio = self.audio.clone();
        let unregister_processes = self.processes.clone();
        let unregister_client: ContextualKernelCall = Arc::new(move |_, arguments| {
            let handle = arguments.first().copied().unwrap_or(0) as u32;
            let removed = audio
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .unregister(handle);
            if let Some(client) = &removed {
                let _ = unregister_processes
                    .unmap_shared_kernel_memory(GuestAddress(client.context_address));
            }
            Ok(if removed.is_some() {
                crate::apu::X_E_SUCCESS
            } else {
                crate::apu::X_E_INVALIDARG
            })
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("XAudioUnregisterRenderDriverClient".to_owned()),
            unregister_client,
        )?;

        let audio = self.audio.clone();
        let audio_processes = self.processes.clone();
        let submit_frame: ContextualKernelCall = Arc::new(move |context, arguments| {
            let handle = arguments.first().copied().unwrap_or(0) as u32;
            let samples = arguments.get(1).copied().unwrap_or(0) as u32;
            if samples == 0 {
                return Ok(crate::apu::X_E_INVALIDARG);
            }
            let bytes = audio_processes
                .read_guest_bytes(
                    context.process_id,
                    GuestAddress(samples),
                    crate::apu::FRAME_BYTES,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(audio
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .submit(handle, &bytes)
                .map_or_else(|error| error, |()| crate::apu::X_E_SUCCESS))
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("XAudioSubmitRenderDriverFrame".to_owned()),
            submit_frame,
        )?;

        let profile = self.user_profile.clone();
        let signin_state: ContextualKernelCall = Arc::new(move |_, arguments| {
            let user = arguments.first().copied().unwrap_or(0xFF) as u32;
            let signed_in = user == 0
                && profile
                    .lock()
                    .map_err(|_| STATUS_INVALID_PARAMETER)?
                    .is_some();
            // 1 = signed in locally, 0 = not signed in.
            Ok(u64::from(signed_in))
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamUserGetSigninState".to_owned()),
            signin_state,
        )?;

        let profile = self.user_profile.clone();
        let user_processes = self.processes.clone();
        let get_xuid: ContextualKernelCall = Arc::new(move |context, arguments| {
            let user = arguments.first().copied().unwrap_or(0xFF) as u32;
            let type_mask = arguments.get(1).copied().unwrap_or(0) as u32;
            let pointer = arguments.get(2).copied().unwrap_or(0) as u32;
            if pointer == 0 {
                return Ok(X_E_INVALIDARG);
            }
            // On hardware a local profile answers masks that include bit 0
            // (1 and 7) and refuses 2 and 4 (online / guest only).
            let xuid = match &*profile.lock().map_err(|_| STATUS_INVALID_PARAMETER)? {
                Some(profile) if user == 0 && type_mask & 1 != 0 => profile.xuid,
                _ => return Ok(X_E_NO_SUCH_USER),
            };
            user_processes
                .write_guest_bytes(
                    context.process_id,
                    GuestAddress(pointer),
                    &xuid.to_be_bytes(),
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamUserGetXUID".to_owned()),
            get_xuid,
        )?;

        let profile = self.user_profile.clone();
        let user_processes = self.processes.clone();
        let get_name: ContextualKernelCall = Arc::new(move |context, arguments| {
            let user = arguments.first().copied().unwrap_or(0xFF) as u32;
            let pointer = arguments.get(1).copied().unwrap_or(0) as u32;
            let capacity = arguments.get(2).copied().unwrap_or(0) as usize;
            if pointer == 0 || capacity == 0 {
                return Ok(X_E_INVALIDARG);
            }
            let name = match &*profile.lock().map_err(|_| STATUS_INVALID_PARAMETER)? {
                Some(profile) if user == 0 => profile.gamertag.clone(),
                // Hardware answers a plain ERROR_NO_SUCH_USER here, not the HRESULT.
                _ => return Ok(0x525),
            };
            // ASCII, truncated to leave room for the terminating NUL.
            let mut bytes: Vec<u8> = name.bytes().take(capacity - 1).collect();
            bytes.push(0);
            user_processes
                .write_guest_bytes(context.process_id, GuestAddress(pointer), &bytes)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamUserGetName".to_owned()),
            get_name,
        )?;

        let profile = self.user_profile.clone();
        let user_processes = self.processes.clone();
        let get_signin_info: ContextualKernelCall = Arc::new(move |context, arguments| {
            // (user_index, flags, X_USER_SIGNIN_INFO*), 0x28 bytes, as the console wrote them.
            let user = arguments.first().copied().unwrap_or(0xFF) as u32;
            let flags = arguments.get(1).copied().unwrap_or(0) as u32;
            let pointer = arguments.get(2).copied().unwrap_or(0) as u32;
            if pointer == 0 {
                return Ok(X_E_INVALIDARG);
            }
            let profile = profile
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .clone()
                .filter(|_| user == 0);
            let mut info = [0_u8; 0x28];
            info[0x14..0x18].copy_from_slice(&0xFE_u32.to_be_bytes());
            if let Some(profile) = &profile {
                // Flag 1 asks for the online XUID only; a local profile has none.
                if flags != 1 {
                    info[0..8].copy_from_slice(&profile.xuid.to_be_bytes());
                }
                info[0x0C..0x10].copy_from_slice(&1_u32.to_be_bytes());
                for (slot, byte) in info[0x18..0x27].iter_mut().zip(profile.gamertag.bytes()) {
                    *slot = byte;
                }
            }
            user_processes
                .write_guest_bytes(context.process_id, GuestAddress(pointer), &info)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(if profile.is_some() {
                0
            } else {
                X_E_NO_SUCH_USER
            })
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamUserGetSigninInfo".to_owned()),
            get_signin_info,
        )?;

        let speaker_processes = self.processes.clone();
        let get_speaker_config: ContextualKernelCall = Arc::new(move |context, arguments| {
            let pointer = arguments.first().copied().unwrap_or(0) as u32;
            if pointer == 0 {
                return Ok(crate::apu::X_E_INVALIDARG);
            }
            // The console reports 0x00010001 for its default configuration.
            speaker_processes
                .write_memory(context.process_id, GuestAddress(pointer), 0x0001_0001)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("XAudioGetSpeakerConfig".to_owned()),
            get_speaker_config,
        )?;

        let profile = self.user_profile.clone();
        let user_processes = self.processes.clone();
        let check_privilege: ContextualKernelCall = Arc::new(move |context, arguments| {
            let user = arguments.first().copied().unwrap_or(0xFF) as u32;
            let pointer = arguments.get(2).copied().unwrap_or(0) as u32;
            if pointer == 0 {
                return Ok(X_E_INVALIDARG);
            }
            if user != 0
                || profile
                    .lock()
                    .map_err(|_| STATUS_INVALID_PARAMETER)?
                    .is_none()
            {
                return Ok(X_E_NO_SUCH_USER);
            }
            // A local profile holds every privilege; there is no Live account to restrict it.
            user_processes
                .write_guest_bytes(context.process_id, GuestAddress(pointer), &[1])
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamUserCheckPrivilege".to_owned()),
            check_privilege,
        )?;

        let execution_info = self.execution_info_address.clone();
        let execution_processes = self.processes.clone();
        let get_execution_id: ContextualKernelCall = Arc::new(move |context, arguments| {
            let output = arguments.first().copied().unwrap_or(0) as u32;
            if output == 0 {
                return Ok(X_E_INVALIDARG);
            }
            let Some(address) = *execution_info
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
            else {
                return Ok(0x8000_4005); // X_E_FAIL: no title execution info
            };
            execution_processes
                .write_memory(context.process_id, GuestAddress(output), address)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamGetExecutionId".to_owned()),
            get_execution_id,
        )?;

        let vfs = self.vfs.clone();
        let objects = self.objects.clone();
        let profile = self.user_profile.clone();
        let execution_info = self.execution_info_address.clone();
        let content_processes = self.processes.clone();
        let create_ex: ContextualKernelCall = Arc::new(move |context, arguments| {
            // (user, root, XCONTENT_DATA*, flags, disposition*, license_mask*, cache, content_bytes, overlapped*)
            let (user, root, data, flags) = (
                arguments.first().copied().unwrap_or(0) as u32,
                arguments.get(1).copied().unwrap_or(0) as u32,
                arguments.get(2).copied().unwrap_or(0) as u32,
                arguments.get(3).copied().unwrap_or(0) as u32,
            );
            let (disposition_pointer, license_pointer, overlapped) = (
                arguments.get(4).copied().unwrap_or(0) as u32,
                arguments.get(5).copied().unwrap_or(0) as u32,
                arguments.get(8).copied().unwrap_or(0) as u32,
            );
            if root == 0 || data == 0 {
                return Ok(X_E_INVALIDARG);
            }
            let root = read_guest_c_string(&content_processes, context.process_id, root, 32)?;
            let content = content_processes
                .read_guest_bytes(context.process_id, GuestAddress(data), 8 + 256 + 42)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let content_type = u32::from_be_bytes([content[4], content[5], content[6], content[7]]);
            let file_name = content[264..306]
                .iter()
                .take_while(|byte| **byte != 0)
                .map(|byte| char::from(*byte))
                .collect::<String>();
            let signed_in = profile
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .clone();
            // Outcome: (XAM result, extended error, disposition).
            let outcome = (|| {
                // User 0 needs a signed-in profile; 0xFE/0xFF address the title's own area.
                let scope = match (&signed_in, user) {
                    (Some(profile), 0) => profile.xuid,
                    (None, 0) => return (ERROR_FUNCTION_FAILED, 0x8007_0525, 0),
                    _ => 0,
                };
                if root.is_empty()
                    || file_name.is_empty()
                    || file_name.contains(['\\', '/', ':'])
                    || root.contains(['\\', '/', ':'])
                {
                    return (ERROR_FUNCTION_FAILED, 0x8007_0057, 0);
                }
                let title_id = execution_info
                    .lock()
                    .ok()
                    .and_then(|address| *address)
                    .and_then(|address| {
                        content_processes
                            .read_shared_kernel_bytes(GuestAddress(address + 12), 4)
                            .ok()
                    })
                    .map_or(0, |bytes| {
                        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
                    });
                let prefix = format!(
                    "hdd:\\content\\{scope:016x}\\{title_id:08x}\\{content_type:08x}\\{file_name}"
                );
                let existed = vfs.package_exists(&prefix);
                // 1 CREATE_NEW, 2 CREATE_ALWAYS, 3 OPEN_EXISTING, 4 OPEN_ALWAYS, 5 TRUNCATE_EXISTING.
                let (create, truncate) = match flags {
                    1 if existed => return (ERROR_FUNCTION_FAILED, 0x8007_00B7, 0),
                    1 => (true, false),
                    2 => (true, true),
                    3 | 5 if !existed => return (ERROR_FUNCTION_FAILED, 0x8007_0002, 0),
                    3 => (false, false),
                    4 => (!existed, false),
                    5 => (false, true),
                    _ => return (ERROR_FUNCTION_FAILED, 0x8007_0057, 0),
                };
                if vfs.mount_root(&root, &prefix) != Ok(true) {
                    return (ERROR_FUNCTION_FAILED, 0x8007_00B7, 0);
                }
                if (create || truncate) && vfs.create_package(&prefix, truncate).is_err() {
                    vfs.unmount_root(&root);
                    return (ERROR_FUNCTION_FAILED, 0x8007_0057, 0);
                }
                if create || truncate || vfs.package_meta(&prefix).is_none() {
                    let _ = vfs.set_package_meta(&prefix, &content[8..306]);
                }
                // 1 = a new package was made, 2 = an existing one was opened.
                (
                    0,
                    0,
                    if existed && !truncate || existed && !create {
                        2
                    } else {
                        1
                    },
                )
            })();
            let (result, extended, disposition) = outcome;
            if result == 0 {
                if disposition_pointer != 0 {
                    content_processes
                        .write_memory(
                            context.process_id,
                            GuestAddress(disposition_pointer),
                            disposition,
                        )
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                if license_pointer != 0 {
                    content_processes
                        .write_memory(context.process_id, GuestAddress(license_pointer), 0)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
            }
            if overlapped == 0 {
                return Ok(u64::from(result));
            }
            // The console reports ERROR_IO_PENDING and finishes a few frames later; this
            // finishes the overlapped before returning, so a poll sees it complete at once.
            complete_xam_overlapped(
                &content_processes,
                &objects,
                context.process_id,
                overlapped,
                result,
                if result == 0 { disposition } else { 0 },
                extended,
            )?;
            Ok(ERROR_IO_PENDING)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamContentCreateEx".to_owned()),
            create_ex.clone(),
        )?;
        // XamContentCreate is XamContentCreateEx with no cache or content size; its overlapped
        // pointer is the seventh argument (r9) instead of the ninth.
        let create_plain: ContextualKernelCall = Arc::new(move |context, arguments| {
            let mut extended = arguments.iter().copied().take(6).collect::<Vec<_>>();
            extended.resize(6, 0);
            extended.extend_from_slice(&[0, 0, arguments.get(6).copied().unwrap_or(0)]);
            create_ex(context, &extended)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamContentCreate".to_owned()),
            create_plain,
        )?;

        for (name, unmount) in [("XamContentClose", true), ("XamContentFlush", false)] {
            let vfs = self.vfs.clone();
            let objects = self.objects.clone();
            let content_processes = self.processes.clone();
            let call: ContextualKernelCall = Arc::new(move |context, arguments| {
                let root = arguments.first().copied().unwrap_or(0) as u32;
                let overlapped = arguments.get(1).copied().unwrap_or(0) as u32;
                if root == 0 {
                    return Ok(X_E_INVALIDARG);
                }
                let root = read_guest_c_string(&content_processes, context.process_id, root, 32)?;
                let mounted = if unmount {
                    vfs.unmount_root(&root)
                } else {
                    vfs.is_root_mounted(&root)
                };
                let (result, extended) = if mounted {
                    (0, 0)
                } else {
                    (ERROR_FUNCTION_FAILED, 0x8007_0002)
                };
                if overlapped == 0 {
                    return Ok(u64::from(result));
                }
                complete_xam_overlapped(
                    &content_processes,
                    &objects,
                    context.process_id,
                    overlapped,
                    result,
                    0,
                    extended,
                )?;
                Ok(ERROR_IO_PENDING)
            });
            self.exports.bind_contextual_export(
                &self.modules,
                "xam.xex",
                &KernelImportSymbol::Name(name.to_owned()),
                call,
            )?;
        }

        let overlapped_processes = self.processes.clone();
        let get_overlapped_result: ContextualKernelCall = Arc::new(move |context, arguments| {
            let overlapped = arguments.first().copied().unwrap_or(0) as u32;
            let length_pointer = arguments.get(1).copied().unwrap_or(0) as u32;
            if overlapped == 0 {
                return Ok(X_E_INVALIDARG);
            }
            let state = overlapped_processes
                .read_guest_bytes(context.process_id, GuestAddress(overlapped), 8)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let result = u32::from_be_bytes([state[0], state[1], state[2], state[3]]);
            if u64::from(result) == ERROR_IO_PENDING {
                // Still running: the length stays untouched, as on the console.
                return Ok(ERROR_IO_INCOMPLETE);
            }
            if length_pointer != 0 {
                overlapped_processes
                    .write_guest_bytes(
                        context.process_id,
                        GuestAddress(length_pointer),
                        &state[4..8],
                    )
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            }
            Ok(u64::from(result))
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamGetOverlappedResult".to_owned()),
            get_overlapped_result,
        )?;

        let objects = self.objects.clone();
        let enumerators = self.device_enumerators.clone();
        let device_processes = self.processes.clone();
        let create_device_enumerator: ContextualKernelCall = Arc::new(move |context, arguments| {
            // (content_type, flags, items, buffer_bytes*, handle*)
            let items = arguments.get(2).copied().unwrap_or(0) as u32;
            let bytes_pointer = arguments.get(3).copied().unwrap_or(0) as u32;
            let handle_pointer = arguments.get(4).copied().unwrap_or(0) as u32;
            if items == 0 || bytes_pointer == 0 || handle_pointer == 0 {
                return Ok(X_E_INVALIDARG);
            }
            let handle = objects
                .create_event(true, false, None)
                .map_err(kernel_error_status)?;
            enumerators
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .insert(handle, 0);
            device_processes
                .write_memory(
                    context.process_id,
                    GuestAddress(bytes_pointer),
                    items * CONTENT_DEVICE_DATA_SIZE as u32,
                )
                .and_then(|()| {
                    device_processes.write_memory(
                        context.process_id,
                        GuestAddress(handle_pointer),
                        handle,
                    )
                })
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamContentCreateDeviceEnumerator".to_owned()),
            create_device_enumerator,
        )?;

        // Content enumeration and deletion share the package path scheme of XamContentCreateEx.
        let content_title_id = {
            let processes = self.processes.clone();
            let execution_info = self.execution_info_address.clone();
            move || -> u32 {
                execution_info
                    .lock()
                    .ok()
                    .and_then(|address| *address)
                    .and_then(|address| {
                        processes
                            .read_shared_kernel_bytes(GuestAddress(address + 12), 4)
                            .ok()
                    })
                    .map_or(0, |bytes| {
                        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
                    })
            }
        };

        let vfs = self.vfs.clone();
        let objects = self.objects.clone();
        let profile = self.user_profile.clone();
        let enumerators = self.content_enumerators.clone();
        let title_id_of = content_title_id.clone();
        let enum_processes = self.processes.clone();
        let create_content_enumerator: ContextualKernelCall =
            Arc::new(move |context, arguments| {
                // (user, device, content_type, flags, items, buffer_bytes*, handle*)
                let (user, device, content_type) = (
                    arguments.first().copied().unwrap_or(0) as u32,
                    arguments.get(1).copied().unwrap_or(0) as u32,
                    arguments.get(2).copied().unwrap_or(0) as u32,
                );
                let items = arguments.get(4).copied().unwrap_or(0) as u32;
                let bytes_pointer = arguments.get(5).copied().unwrap_or(0) as u32;
                let handle_pointer = arguments.get(6).copied().unwrap_or(0) as u32;
                if items == 0 || bytes_pointer == 0 || handle_pointer == 0 {
                    return Ok(X_E_INVALIDARG);
                }
                let scope = match (
                    profile
                        .lock()
                        .map_err(|_| STATUS_INVALID_PARAMETER)?
                        .clone(),
                    user,
                ) {
                    (Some(profile), 0) => profile.xuid,
                    (None, 0) => return Ok(0x525),
                    _ => 0,
                };
                if device != HDD_DEVICE_ID && device != 0 {
                    return Ok(ERROR_DEVICE_NOT_CONNECTED);
                }
                let directory = format!(
                    "hdd:\\content\\{scope:016x}\\{:08x}\\{content_type:08x}",
                    title_id_of()
                );
                let packages: std::collections::VecDeque<Vec<u8>> = vfs
                    .packages_under(&directory)
                    .into_iter()
                    .map(|package| {
                        let name = package.rsplit('\\').next().unwrap_or("");
                        let mut record = vec![0_u8; CONTENT_ITEM_SIZE];
                        record[0..4].copy_from_slice(&HDD_DEVICE_ID.to_be_bytes());
                        record[4..8].copy_from_slice(&content_type.to_be_bytes());
                        // Meta = 256-byte display name + the 42-byte file name as the title spelled it.
                        if let Some(meta) = vfs.package_meta(&package) {
                            let count = meta.len().min(298);
                            record[8..8 + count].copy_from_slice(&meta[..count]);
                        } else {
                            let name = name.as_bytes();
                            let count = name.len().min(42);
                            record[264..264 + count].copy_from_slice(&name[..count]);
                        }
                        record
                    })
                    .collect();
                let handle = objects
                    .create_event(true, false, None)
                    .map_err(kernel_error_status)?;
                enumerators
                    .lock()
                    .map_err(|_| STATUS_INVALID_PARAMETER)?
                    .insert(handle, packages);
                enum_processes
                    .write_memory(
                        context.process_id,
                        GuestAddress(bytes_pointer),
                        items * CONTENT_ITEM_SIZE as u32,
                    )
                    .and_then(|()| {
                        enum_processes.write_memory(
                            context.process_id,
                            GuestAddress(handle_pointer),
                            handle,
                        )
                    })
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamContentCreateEnumerator".to_owned()),
            create_content_enumerator,
        )?;

        let vfs = self.vfs.clone();
        let objects = self.objects.clone();
        let profile = self.user_profile.clone();
        let delete_processes = self.processes.clone();
        let delete_content: ContextualKernelCall = Arc::new(move |context, arguments| {
            // (user, XCONTENT_DATA*, overlapped*)
            let (user, data, overlapped) = (
                arguments.first().copied().unwrap_or(0) as u32,
                arguments.get(1).copied().unwrap_or(0) as u32,
                arguments.get(2).copied().unwrap_or(0) as u32,
            );
            if data == 0 {
                return Ok(X_E_INVALIDARG);
            }
            let content = delete_processes
                .read_guest_bytes(context.process_id, GuestAddress(data), 8 + 256 + 42)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let content_type = u32::from_be_bytes([content[4], content[5], content[6], content[7]]);
            let file_name = content[264..306]
                .iter()
                .take_while(|byte| **byte != 0)
                .map(|byte| char::from(*byte))
                .collect::<String>();
            let signed_in = profile
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .clone();
            let outcome = (|| {
                let scope = match (&signed_in, user) {
                    (Some(profile), 0) => profile.xuid,
                    (None, 0) => return (ERROR_FUNCTION_FAILED, 0x8007_0525),
                    _ => 0,
                };
                if file_name.is_empty() || file_name.contains(['\\', '/', ':']) {
                    return (ERROR_FUNCTION_FAILED, 0x8007_0057);
                }
                let prefix = format!(
                    "hdd:\\content\\{scope:016x}\\{:08x}\\{content_type:08x}\\{file_name}",
                    content_title_id()
                );
                match vfs.delete_package(&prefix) {
                    Ok(true) => (0, 0),
                    Ok(false) => (ERROR_FUNCTION_FAILED, 0x8007_0002),
                    Err(_) => (ERROR_FUNCTION_FAILED, 0x8007_0020),
                }
            })();
            if overlapped == 0 {
                return Ok(u64::from(outcome.0));
            }
            complete_xam_overlapped(
                &delete_processes,
                &objects,
                context.process_id,
                overlapped,
                outcome.0,
                0,
                outcome.1,
            )?;
            Ok(ERROR_IO_PENDING)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamContentDelete".to_owned()),
            delete_content,
        )?;

        let enumerators = self.device_enumerators.clone();
        let content_lists = self.content_enumerators.clone();
        let device_processes = self.processes.clone();
        let enumerate: ContextualKernelCall = Arc::new(move |context, arguments| {
            // (handle, flags, buffer, buffer_bytes, items*, overlapped*)
            let handle = arguments.first().copied().unwrap_or(0) as u32;
            let buffer = arguments.get(2).copied().unwrap_or(0) as u32;
            let capacity = arguments.get(3).copied().unwrap_or(0) as usize;
            let items_pointer = arguments.get(4).copied().unwrap_or(0) as u32;
            if buffer == 0 {
                return Ok(X_E_INVALIDARG);
            }
            {
                let mut lists = content_lists.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
                if let Some(pending) = lists.get_mut(&handle) {
                    // Each pass hands over as many whole items as the buffer holds.
                    let fit = capacity / CONTENT_ITEM_SIZE;
                    if fit == 0 {
                        return Ok(X_E_INVALIDARG);
                    }
                    if pending.is_empty() {
                        if items_pointer != 0 {
                            device_processes
                                .write_memory(context.process_id, GuestAddress(items_pointer), 0)
                                .map_err(|_| STATUS_INVALID_PARAMETER)?;
                        }
                        return Ok(ERROR_NO_MORE_FILES);
                    }
                    let take = fit.min(pending.len());
                    let mut bytes = Vec::with_capacity(take * CONTENT_ITEM_SIZE);
                    for record in pending.drain(..take) {
                        bytes.extend_from_slice(&record);
                    }
                    device_processes
                        .write_guest_bytes(context.process_id, GuestAddress(buffer), &bytes)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    if items_pointer != 0 {
                        device_processes
                            .write_memory(
                                context.process_id,
                                GuestAddress(items_pointer),
                                take as u32,
                            )
                            .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    }
                    return Ok(0);
                }
            }
            let mut enumerators = enumerators.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            let Some(delivered) = enumerators.get_mut(&handle) else {
                return Ok(ERROR_DEVICE_NOT_CONNECTED);
            };
            if *delivered >= 1 {
                return Ok(ERROR_NO_MORE_ITEMS);
            }
            if capacity < CONTENT_DEVICE_DATA_SIZE {
                return Ok(X_E_INVALIDARG);
            }
            device_processes
                .write_guest_bytes(context.process_id, GuestAddress(buffer), &hdd_device_data())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if items_pointer != 0 {
                device_processes
                    .write_memory(context.process_id, GuestAddress(items_pointer), 1)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            }
            *delivered = 1;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamEnumerate".to_owned()),
            enumerate,
        )?;

        let device_processes = self.processes.clone();
        let get_device_data: ContextualKernelCall = Arc::new(move |context, arguments| {
            let device = arguments.first().copied().unwrap_or(0) as u32;
            let pointer = arguments.get(1).copied().unwrap_or(0) as u32;
            if pointer == 0 {
                return Ok(X_E_INVALIDARG);
            }
            if device != HDD_DEVICE_ID {
                return Ok(ERROR_DEVICE_NOT_CONNECTED);
            }
            device_processes
                .write_guest_bytes(
                    context.process_id,
                    GuestAddress(pointer),
                    &hdd_device_data(),
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamContentGetDeviceData".to_owned()),
            get_device_data,
        )?;

        let device_processes = self.processes.clone();
        let get_device_name: ContextualKernelCall = Arc::new(move |context, arguments| {
            let device = arguments.first().copied().unwrap_or(0) as u32;
            let pointer = arguments.get(1).copied().unwrap_or(0) as u32;
            let characters = arguments.get(2).copied().unwrap_or(0) as usize;
            if pointer == 0 || characters == 0 {
                return Ok(X_E_INVALIDARG);
            }
            if device != HDD_DEVICE_ID {
                return Ok(ERROR_DEVICE_NOT_CONNECTED);
            }
            let mut units: Vec<u16> = HDD_NAME.encode_utf16().take(characters - 1).collect();
            units.push(0);
            let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_be_bytes()).collect();
            device_processes
                .write_guest_bytes(context.process_id, GuestAddress(pointer), &bytes)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamContentGetDeviceName".to_owned()),
            get_device_name,
        )?;

        let objects = self.objects.clone();
        let device_processes = self.processes.clone();
        let get_device_state: ContextualKernelCall = Arc::new(move |context, arguments| {
            let device = arguments.first().copied().unwrap_or(0) as u32;
            let overlapped = arguments.get(1).copied().unwrap_or(0) as u32;
            let known = device == HDD_DEVICE_ID;
            let result = if known { 0 } else { ERROR_FUNCTION_FAILED };
            if overlapped == 0 {
                return Ok(if known { 0 } else { ERROR_DEVICE_NOT_CONNECTED });
            }
            complete_xam_overlapped(
                &device_processes,
                &objects,
                context.process_id,
                overlapped,
                result,
                0,
                0,
            )?;
            Ok(ERROR_IO_PENDING)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamContentGetDeviceState".to_owned()),
            get_device_state,
        )?;

        // The Xbox ABI marks this export as non-returning. It is handled
        // by the trap completion lifecycle path below, not by a callable
        // function that could erroneously return to the guest.
        let terminate_title: ContextualKernelCall = Arc::new(|_, _| Err(STATUS_NOT_SUPPORTED));
        self.exports.bind_contextual_export(
            &self.modules,
            "xam.xex",
            &KernelImportSymbol::Name("XamLoaderTerminateTitle".to_owned()),
            terminate_title,
        )?;
        Ok(())
    }

    fn register_default_file_shims(&self) -> Result<(), KernelError> {
        let processes = self.processes.clone();
        let vfs = self.vfs.clone();
        let create_file: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 8 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle_pointer = arguments[0] as u32;
            let io_status_pointer = arguments[3] as u32;
            if handle_pointer == 0 || io_status_pointer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let result = read_guest_file_name(&processes, context.process_id, arguments[2] as u32)
                .and_then(|name| {
                    vfs.open(
                        context.process_id,
                        &name,
                        arguments[1] as u32,
                        arguments[7] as u32,
                    )
                });
            match result {
                Ok(opened) => {
                    if processes
                        .write_memory(
                            context.process_id,
                            GuestAddress(handle_pointer),
                            opened.handle,
                        )
                        .is_err()
                        || write_file_io_status(
                            &processes,
                            context.process_id,
                            io_status_pointer,
                            STATUS_SUCCESS,
                            opened.information,
                        )
                        .is_err()
                    {
                        let _ = vfs.close(context.process_id, opened.handle);
                        return Err(STATUS_INVALID_PARAMETER);
                    }
                    Ok(0)
                }
                Err(status) => {
                    write_file_io_status(
                        &processes,
                        context.process_id,
                        io_status_pointer,
                        status,
                        0,
                    )?;
                    Err(status)
                }
            }
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtCreateFile".to_owned()),
            create_file,
        )?;

        // NtOpenFile(handle*, access, OBJECT_ATTRIBUTES*, IO_STATUS_BLOCK*, share, options)
        // is NtCreateFile with FILE_OPEN; the shared leading arguments sit in the same slots.
        let vfs = self.vfs.clone();
        let processes = self.processes.clone();
        let open_file: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 4 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle_pointer = arguments[0] as u32;
            let io_status_pointer = arguments[3] as u32;
            if handle_pointer == 0 || io_status_pointer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let result = read_guest_file_name(&processes, context.process_id, arguments[2] as u32)
                .and_then(|name| vfs.open(context.process_id, &name, arguments[1] as u32, 1));
            match result {
                Ok(opened) => {
                    if processes
                        .write_memory(
                            context.process_id,
                            GuestAddress(handle_pointer),
                            opened.handle,
                        )
                        .is_err()
                        || write_file_io_status(
                            &processes,
                            context.process_id,
                            io_status_pointer,
                            STATUS_SUCCESS,
                            opened.information,
                        )
                        .is_err()
                    {
                        let _ = vfs.close(context.process_id, opened.handle);
                        return Err(STATUS_INVALID_PARAMETER);
                    }
                    Ok(0)
                }
                Err(status) => {
                    write_file_io_status(
                        &processes,
                        context.process_id,
                        io_status_pointer,
                        status,
                        0,
                    )?;
                    Err(status)
                }
            }
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtOpenFile".to_owned()),
            open_file,
        )?;

        // NtQueryFullAttributesFile(OBJECT_ATTRIBUTES*, FILE_NETWORK_OPEN_INFORMATION*): times
        // are zero (the VFS keeps none), the size is exact, and attributes are directory (0x10)
        // or normal (0x80).
        let vfs = self.vfs.clone();
        let processes = self.processes.clone();
        let query_attributes: ContextualKernelCall = Arc::new(move |context, arguments| {
            let attributes = arguments.first().copied().unwrap_or(0) as u32;
            let output = arguments.get(1).copied().unwrap_or(0) as u32;
            if attributes == 0 || output == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let name = read_guest_file_name(&processes, context.process_id, attributes)?;
            let (directory, size) = vfs.query_attributes(&name)?;
            let mut info = [0_u8; 56];
            let allocation = size.div_ceil(0x1000) * 0x1000;
            info[32..40].copy_from_slice(&allocation.to_be_bytes());
            info[40..48].copy_from_slice(&size.to_be_bytes());
            let file_attributes: u32 = if directory { 0x10 } else { 0x80 };
            info[48..52].copy_from_slice(&file_attributes.to_be_bytes());
            processes
                .write_guest_bytes(context.process_id, GuestAddress(output), &info)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtQueryFullAttributesFile".to_owned()),
            query_attributes,
        )?;

        let vfs = self.vfs.clone();
        let objects = self.objects.clone();
        let guest_objects = self.guest_objects.clone();
        let close_file: ContextualKernelCall = Arc::new(move |context, arguments| {
            let handle = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            if vfs.owns_handle(handle) {
                vfs.close(context.process_id, handle)?;
            } else {
                objects.close(handle).map_err(kernel_error_status)?;
                guest_objects
                    .lock()
                    .map_err(|_| STATUS_NOT_SUPPORTED)?
                    .remove(&handle);
            }
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtClose".to_owned()),
            close_file,
        )?;

        let vfs = self.vfs.clone();
        let processes = self.processes.clone();
        let objects = self.objects.clone();
        let io_scheduler = self.scheduler.clone();
        let io_bindings = self.guest_objects.clone();
        let io_slots = self.io_apc_slots.clone();
        let read_file: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 8 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle = arguments[0] as u32;
            let status_pointer = arguments[4] as u32;
            let buffer = arguments[5] as u32;
            let length = arguments[6] as usize;
            if status_pointer == 0 || (buffer == 0 && length != 0) || length > 16 * 1024 * 1024 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let event = arguments[1] as u32;
            let offset =
                read_file_byte_offset(&processes, context.process_id, arguments[7] as u32)?;
            match vfs.read_at(context.process_id, handle, offset, length) {
                Ok(bytes) => {
                    processes
                        .write_guest_bytes(context.process_id, GuestAddress(buffer), &bytes)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    write_file_io_status(
                        &processes,
                        context.process_id,
                        status_pointer,
                        STATUS_SUCCESS,
                        bytes.len() as u32,
                    )?;
                    // The transfer completed before the call returns, so a supplied event is signaled now.
                    if event != 0 {
                        objects.set_event(event).map_err(kernel_error_status)?;
                    }
                    queue_io_completion_apc(
                        &processes,
                        &io_scheduler,
                        &io_bindings,
                        &io_slots,
                        &objects,
                        context,
                        arguments[2] as u32,
                        arguments[3] as u32,
                        status_pointer,
                    )?;
                    Ok(0)
                }
                Err(status) => {
                    write_file_io_status(
                        &processes,
                        context.process_id,
                        status_pointer,
                        status,
                        0,
                    )?;
                    Err(status)
                }
            }
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtReadFile".to_owned()),
            read_file,
        )?;

        let vfs = self.vfs.clone();
        let processes = self.processes.clone();
        let objects = self.objects.clone();
        let io_scheduler = self.scheduler.clone();
        let io_bindings = self.guest_objects.clone();
        let io_slots = self.io_apc_slots.clone();
        let write_file: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 8 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle = arguments[0] as u32;
            let status_pointer = arguments[4] as u32;
            let buffer = arguments[5] as u32;
            let length = arguments[6] as usize;
            if status_pointer == 0 || (buffer == 0 && length != 0) || length > 16 * 1024 * 1024 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let event = arguments[1] as u32;
            let offset =
                read_file_byte_offset(&processes, context.process_id, arguments[7] as u32)?;
            let bytes = processes
                .read_guest_bytes(context.process_id, GuestAddress(buffer), length)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let count = vfs.write_at(context.process_id, handle, offset, &bytes)?;
            write_file_io_status(
                &processes,
                context.process_id,
                status_pointer,
                STATUS_SUCCESS,
                count as u32,
            )?;
            if event != 0 {
                objects.set_event(event).map_err(kernel_error_status)?;
            }
            queue_io_completion_apc(
                &processes,
                &io_scheduler,
                &io_bindings,
                &io_slots,
                &objects,
                context,
                arguments[2] as u32,
                arguments[3] as u32,
                status_pointer,
            )?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtWriteFile".to_owned()),
            write_file,
        )?;

        let vfs = self.vfs.clone();
        let processes = self.processes.clone();
        let query_information: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 5 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle = arguments[0] as u32;
            let status_pointer = arguments[1] as u32;
            let buffer = arguments[2] as u32;
            let length = arguments[3] as usize;
            let class = arguments[4] as u32;
            if status_pointer == 0 || buffer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let (size, position) = match vfs.file_info(context.process_id, handle) {
                Ok(info) => info,
                Err(status) => {
                    write_file_io_status(
                        &processes,
                        context.process_id,
                        status_pointer,
                        status,
                        0,
                    )?;
                    return Err(status);
                }
            };
            let allocation = size.div_ceil(4096) * 4096;
            let mut out = Vec::new();
            match class {
                FILE_STANDARD_INFORMATION => {
                    out.extend_from_slice(&(allocation as i64).to_be_bytes());
                    out.extend_from_slice(&(size as i64).to_be_bytes());
                    out.extend_from_slice(&1_u32.to_be_bytes()); // links
                    out.extend_from_slice(&[0, 0, 0, 0]); // delete pending, directory, pad
                }
                FILE_POSITION_INFORMATION => {
                    out.extend_from_slice(&(position as i64).to_be_bytes())
                }
                FILE_NETWORK_OPEN_INFORMATION => {
                    out.extend_from_slice(&[0; 32]); // creation/access/write/change times
                    out.extend_from_slice(&(allocation as i64).to_be_bytes());
                    out.extend_from_slice(&(size as i64).to_be_bytes());
                    out.extend_from_slice(&0x80_u32.to_be_bytes()); // FILE_ATTRIBUTE_NORMAL
                    out.extend_from_slice(&[0; 4]);
                }
                _ => {
                    let status = STATUS_NOT_SUPPORTED;
                    write_file_io_status(
                        &processes,
                        context.process_id,
                        status_pointer,
                        status,
                        0,
                    )?;
                    return Err(status);
                }
            }
            if length < out.len() {
                let status = 0xC000_0004_u32 as i32; // STATUS_INFO_LENGTH_MISMATCH
                write_file_io_status(&processes, context.process_id, status_pointer, status, 0)?;
                return Err(status);
            }
            processes
                .write_guest_bytes(context.process_id, GuestAddress(buffer), &out)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            write_file_io_status(
                &processes,
                context.process_id,
                status_pointer,
                STATUS_SUCCESS,
                out.len() as u32,
            )?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtQueryInformationFile".to_owned()),
            query_information,
        )?;

        let vfs = self.vfs.clone();
        let processes = self.processes.clone();
        let set_information: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 5 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle = arguments[0] as u32;
            let status_pointer = arguments[1] as u32;
            let buffer = arguments[2] as u32;
            let length = arguments[3] as usize;
            let class = arguments[4] as u32;
            if status_pointer == 0 || buffer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let result = (|| {
                if !matches!(
                    class,
                    FILE_POSITION_INFORMATION | FILE_END_OF_FILE_INFORMATION
                ) {
                    return Err(STATUS_NOT_SUPPORTED);
                }
                if length < 8 {
                    return Err(0xC000_0004_u32 as i32);
                }
                let bytes = processes
                    .read_guest_bytes(context.process_id, GuestAddress(buffer), 8)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                let value =
                    i64::from_be_bytes(bytes.try_into().map_err(|_| STATUS_INVALID_PARAMETER)?);
                let value = u64::try_from(value).map_err(|_| STATUS_INVALID_PARAMETER)?;
                if class == FILE_POSITION_INFORMATION {
                    vfs.set_position(context.process_id, handle, value)
                } else {
                    vfs.set_end_of_file(context.process_id, handle, value)
                }
            })();
            match result {
                Ok(()) => {
                    write_file_io_status(
                        &processes,
                        context.process_id,
                        status_pointer,
                        STATUS_SUCCESS,
                        0,
                    )?;
                    Ok(0)
                }
                Err(status) => {
                    write_file_io_status(
                        &processes,
                        context.process_id,
                        status_pointer,
                        status,
                        0,
                    )?;
                    Err(status)
                }
            }
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtSetInformationFile".to_owned()),
            set_information,
        )?;

        let vfs = self.vfs.clone();
        let processes = self.processes.clone();
        let query_directory: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 10 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle = arguments[0] as u32;
            let status_pointer = arguments[4] as u32;
            let buffer = arguments[5] as u32;
            let length = arguments[6] as usize;
            let class = arguments[7] as u32;
            let pattern_pointer = arguments[8] as u32;
            let restart = arguments[9] as u8 != 0;
            if status_pointer == 0 || buffer == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let result = (|| {
                if class != FILE_DIRECTORY_INFORMATION {
                    return Err(STATUS_NOT_SUPPORTED);
                }
                let pattern = if pattern_pointer == 0 {
                    None
                } else {
                    read_guest_ansi_string(&processes, context.process_id, pattern_pointer)?
                };
                let entry = vfs.next_directory_entry(
                    context.process_id,
                    handle,
                    pattern.as_deref(),
                    restart,
                )?;
                let name = entry.name.as_bytes();
                let size = FILE_DIRECTORY_INFORMATION_HEADER + name.len();
                if length < size {
                    return Err(0xC000_0004_u32 as i32); // STATUS_INFO_LENGTH_MISMATCH
                }
                let allocation = entry.size.div_ceil(4096) * 4096;
                let mut out = Vec::with_capacity(size);
                out.extend_from_slice(&0_u32.to_be_bytes()); // NextEntryOffset: one entry per call
                out.extend_from_slice(&0_u32.to_be_bytes()); // FileIndex
                out.extend_from_slice(&[0; 32]); // creation/access/write/change times
                out.extend_from_slice(&(entry.size as i64).to_be_bytes());
                out.extend_from_slice(&(allocation as i64).to_be_bytes());
                let attributes: u32 = if entry.is_directory { 0x10 } else { 0x80 };
                out.extend_from_slice(&attributes.to_be_bytes());
                out.extend_from_slice(&(name.len() as u32).to_be_bytes());
                out.extend_from_slice(name);
                processes
                    .write_guest_bytes(context.process_id, GuestAddress(buffer), &out)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(out.len() as u32)
            })();
            match result {
                Ok(written) => {
                    write_file_io_status(
                        &processes,
                        context.process_id,
                        status_pointer,
                        STATUS_SUCCESS,
                        written,
                    )?;
                    Ok(0)
                }
                Err(status) => {
                    write_file_io_status(
                        &processes,
                        context.process_id,
                        status_pointer,
                        status,
                        0,
                    )?;
                    Err(status)
                }
            }
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtQueryDirectoryFile".to_owned()),
            query_directory,
        )?;
        Ok(())
    }

    fn register_default_memory_shims(&self) -> Result<(), KernelError> {
        const MM_STATS_SIZE: usize = 104;
        let processes = self.processes.clone();
        let query_stats: ContextualKernelCall = Arc::new(move |context, arguments| {
            let pointer = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)?;
            let address = guest_ppc_pointer(pointer)?;
            if address == 0 || address & 3 != 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let guest = GuestAddress(address);
            let size = processes
                .read_guest_bytes(context.process_id, guest, 4)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if u32::from_be_bytes(size.try_into().unwrap()) != MM_STATS_SIZE as u32 {
                return Ok(0xC000_0023); // STATUS_BUFFER_TOO_SMALL
            }
            // Matches the 104-byte Xenon ABI. Static capacity fields follow
            // Canary's provisional values; accounting is not yet live.
            let mut data = [0_u8; MM_STATS_SIZE];
            for (offset, value) in [
                (0, MM_STATS_SIZE as u32),
                (4, 0x0002_0000),
                (8, 0x0000_0300),
                (12, 0x0001_F000),
                (16, 0x2FFF_0000),
                (20, 0x0016_0000),
                (24, 0x0000_1000),
                (28, 0x0000_0010),
                (32, 0x0000_0100),
                (36, 0x0000_0100),
                (40, 0x0000_0100),
                (44, 0x0000_0100),
                (48, 0x0000_0100),
                (52, 0x0000_0100),
                (100, 0x0001_FFFF),
            ] {
                data[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
            }
            processes
                .write_guest_bytes(context.process_id, guest, &data)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("MmQueryStatistics".to_owned()),
            query_stats,
        )?;
        const MEM_COMMIT: u32 = 0x1000;
        const MEM_RESERVE: u32 = 0x2000;
        const MEM_RELEASE: u32 = 0x8000;
        const MEM_DECOMMIT: u32 = 0x4000;
        const MEM_LARGE_PAGES: u32 = 0x2000_0000;
        /// Xbox 360 `MEM_HEAP`: the C runtime marks its heap reservation with it; the allocation
        /// itself is an ordinary one.
        const MEM_HEAP: u32 = 0x4000_0000;
        // Placement and zeroing hints Canary honors (`X_MEM_TOP_DOWN`, `X_MEM_NOZERO`): fresh
        // pages here are always zero and placement is first fit, which both satisfy them.
        const MEM_TOP_DOWN: u32 = 0x0010_0000;
        const MEM_NOZERO: u32 = 0x0080_0000;
        const PAGE_NOACCESS: u32 = 0x01;
        const PAGE_READONLY: u32 = 0x02;
        const PAGE_READWRITE: u32 = 0x04;
        const PAGE_EXECUTE_READ: u32 = 0x20;
        const PAGE_EXECUTE_READWRITE: u32 = 0x40;

        let processes = self.processes.clone();
        let allocate_virtual_memory: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 5 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let base_pointer = GuestAddress(arguments[0] as u32);
            let size_pointer = GuestAddress(arguments[1] as u32);
            if base_pointer.0 == 0 || size_pointer.0 == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let requested_base = processes
                .read_memory(context.process_id, base_pointer)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let requested_size = processes
                .read_memory(context.process_id, size_pointer)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if requested_size == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let allocation_type = arguments[2] as u32;
            if allocation_type & (MEM_COMMIT | MEM_RESERVE) == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let supported_flags =
                MEM_COMMIT | MEM_RESERVE | MEM_LARGE_PAGES | MEM_HEAP | MEM_TOP_DOWN | MEM_NOZERO;
            if allocation_type & !supported_flags != 0 {
                return Err(STATUS_NOT_SUPPORTED);
            }
            let protection = arguments[3] as u32;
            let permissions = match protection & 0xFF {
                PAGE_NOACCESS => MemoryPermissions {
                    read: false,
                    write: false,
                    execute: false,
                },
                PAGE_READONLY | PAGE_EXECUTE_READ => MemoryPermissions::READ_ONLY,
                PAGE_READWRITE | PAGE_EXECUTE_READWRITE => MemoryPermissions::READ_WRITE,
                _ => return Err(STATUS_INVALID_PARAMETER),
            };
            let large_pages = allocation_type & MEM_LARGE_PAGES != 0;
            let page_size = if large_pages { 0x10000u32 } else { 0x1000u32 };
            let base = if requested_base == 0 {
                None
            } else {
                Some(GuestAddress(requested_base & !(page_size - 1)))
            };
            let size = if (requested_size as i32) < 0 {
                (requested_size as i32).unsigned_abs()
            } else {
                requested_size
            };
            let alignment = if base.is_none() { 0x10000 } else { page_size };
            let rounding = if base.is_none() {
                0x10000u32
            } else {
                page_size
            };
            let adjusted_size = size
                .checked_add(rounding - 1)
                .map(|value| value & !(rounding - 1))
                .ok_or(STATUS_INVALID_PARAMETER)?;
            let reserved_only = allocation_type & MEM_COMMIT == 0;
            // Without a base address Canary allocates a fresh range whether or not RESERVE is
            // set (`AllocRange` with the commit flag), so COMMIT alone is not an error there.
            let (address, prior_permissions) = if allocation_type & MEM_RESERVE != 0
                || base.is_none()
            {
                let new_permissions = if reserved_only {
                    MemoryPermissions {
                        read: false,
                        write: false,
                        execute: false,
                    }
                } else {
                    permissions
                };
                let address = if reserved_only {
                    processes.reserve_memory(
                        context.process_id,
                        base,
                        adjusted_size as usize,
                        alignment,
                    )
                } else {
                    processes.allocate_memory(
                        context.process_id,
                        base,
                        adjusted_size as usize,
                        alignment,
                        new_permissions,
                    )
                }
                .map_err(|error| match error {
                    KernelError::AddressSpace(AddressSpaceError::PermissionDenied) => {
                        STATUS_ACCESS_DENIED
                    }
                    _ => STATUS_NO_MEMORY,
                })?;
                (address, None)
            } else {
                // MEM_COMMIT without MEM_RESERVE commits pages within a
                // previously reserved region without committing other pages.
                let address = base.ok_or(STATUS_INVALID_PARAMETER)?;
                let region = processes
                    .query_memory(context.process_id, address)
                    .map_err(|_| STATUS_MEMORY_NOT_ALLOCATED)?;
                let request_end = u64::from(address.0) + u64::from(adjusted_size);
                let region_end = u64::from(region.base.0) + region.size as u64;
                if request_end > region_end {
                    return Err(STATUS_NOT_SUPPORTED);
                }
                // A subregion commit is atomic: allocate backing before
                // exposing the requested protections to guest code.
                let committed = processes
                    .with_address_space_mut(context.process_id, |space| space.is_committed(address))
                    .map_err(|_| STATUS_MEMORY_NOT_ALLOCATED)?
                    .map_err(|_| STATUS_MEMORY_NOT_ALLOCATED)?;
                if committed {
                    if region.base != address || region.size != adjusted_size as usize {
                        return Err(STATUS_NOT_SUPPORTED);
                    }
                    processes
                        .protect_memory(context.process_id, address, permissions)
                        .map_err(|_| STATUS_ACCESS_DENIED)?;
                    (address, Some(region.permissions))
                } else {
                    processes
                        .commit_reserved_memory(
                            context.process_id,
                            address,
                            adjusted_size as usize,
                            permissions,
                        )
                        .map_err(|_| STATUS_NO_MEMORY)?;
                    (address, Some(region.permissions))
                }
            };
            if processes
                .write_memory(context.process_id, base_pointer, address.0)
                .is_err()
                || processes
                    .write_memory(context.process_id, size_pointer, adjusted_size)
                    .is_err()
            {
                let _ = processes.write_memory(context.process_id, base_pointer, requested_base);
                let _ = processes.write_memory(context.process_id, size_pointer, requested_size);
                if let Some(original) = prior_permissions {
                    let _ = processes.protect_memory(context.process_id, address, original);
                } else {
                    let _ = processes.unmap_memory(context.process_id, address);
                }
                return Err(STATUS_INVALID_PARAMETER);
            }
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtAllocateVirtualMemory".to_owned()),
            allocate_virtual_memory,
        )?;

        let processes = self.processes.clone();
        let free_virtual_memory: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 4 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let base_pointer = GuestAddress(arguments[0] as u32);
            let size_pointer = GuestAddress(arguments[1] as u32);
            if base_pointer.0 == 0 || size_pointer.0 == 0 || arguments[3] != 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let base = processes
                .read_memory(context.process_id, base_pointer)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if base == 0 {
                return Err(STATUS_MEMORY_NOT_ALLOCATED);
            }
            let free_type = arguments[2] as u32;
            if free_type == MEM_DECOMMIT {
                let requested_size = processes
                    .read_memory(context.process_id, size_pointer)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                let adjusted_base = base & !0xFFF;
                let region = processes
                    .query_memory(context.process_id, GuestAddress(adjusted_base))
                    .map_err(|_| STATUS_MEMORY_NOT_ALLOCATED)?;
                let size = if requested_size == 0 {
                    (u64::from(region.base.0) + region.size as u64)
                        .checked_sub(u64::from(adjusted_base))
                        .ok_or(STATUS_INVALID_PARAMETER)?
                } else {
                    u64::from(requested_size) + u64::from(base - adjusted_base)
                };
                let adjusted_size = size
                    .checked_add(0xFFF)
                    .map(|value| value & !0xFFF)
                    .filter(|size| *size > 0 && *size <= u32::MAX as u64)
                    .ok_or(STATUS_INVALID_PARAMETER)?;
                // Verify that both guest output pointers are writable before
                // decommitting, so a failed writeback cannot silently free RAM.
                processes
                    .write_memory(context.process_id, base_pointer, base)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                processes
                    .write_memory(context.process_id, size_pointer, requested_size)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                processes
                    .with_address_space_mut(context.process_id, |space| {
                        space.decommit_reserved(GuestAddress(adjusted_base), adjusted_size as usize)
                    })
                    .map_err(|_| STATUS_MEMORY_NOT_ALLOCATED)?
                    .map_err(|_| STATUS_MEMORY_NOT_ALLOCATED)?;
                processes
                    .write_memory(context.process_id, base_pointer, adjusted_base)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                processes
                    .write_memory(context.process_id, size_pointer, adjusted_size as u32)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                return Ok(STATUS_SUCCESS as u32 as u64);
            }
            if free_type != MEM_RELEASE {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let region = processes
                .query_memory(context.process_id, GuestAddress(base))
                .map_err(|_| STATUS_MEMORY_NOT_ALLOCATED)?;
            if region.base.0 != base {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let previous_size = processes
                .read_memory(context.process_id, size_pointer)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            processes
                .write_memory(context.process_id, base_pointer, base)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let total_size = processes
                .with_address_space_mut(context.process_id, |space| {
                    space.reservation_size(GuestAddress(base))
                })
                .map_err(|_| STATUS_MEMORY_NOT_ALLOCATED)?
                .map_err(|_| STATUS_MEMORY_NOT_ALLOCATED)?;
            if processes
                .write_memory(context.process_id, size_pointer, total_size as u32)
                .is_err()
            {
                let _ = processes.write_memory(context.process_id, base_pointer, base);
                return Err(STATUS_INVALID_PARAMETER);
            }
            if processes
                .release_reserved_memory(context.process_id, GuestAddress(base))
                .is_err()
            {
                let _ = processes.write_memory(context.process_id, size_pointer, previous_size);
                return Err(STATUS_MEMORY_NOT_ALLOCATED);
            }
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtFreeVirtualMemory".to_owned()),
            free_virtual_memory,
        )?;

        let processes = self.processes.clone();
        let protect_virtual_memory: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 5 || arguments[4] != 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let base_pointer = GuestAddress(arguments[0] as u32);
            let size_pointer = GuestAddress(arguments[1] as u32);
            let old_protect_pointer = GuestAddress(arguments[3] as u32);
            if base_pointer.0 == 0 || size_pointer.0 == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let requested_base = processes
                .read_memory(context.process_id, base_pointer)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let requested_size = processes
                .read_memory(context.process_id, size_pointer)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if requested_base == 0 || requested_size == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let adjusted_base = requested_base & !0xFFF;
            let adjusted_size = requested_size
                .checked_add(0xFFF)
                .map(|size| size & !0xFFF)
                .ok_or(STATUS_INVALID_PARAMETER)?;
            let region = processes
                .query_memory(context.process_id, GuestAddress(adjusted_base))
                .map_err(|_| STATUS_ACCESS_DENIED)?;
            if region.base.0 != adjusted_base || region.size != adjusted_size as usize {
                return Err(STATUS_NOT_SUPPORTED);
            }
            let protection = arguments[2] as u32;
            let new_permissions = match protection & 0xFF {
                PAGE_NOACCESS => MemoryPermissions {
                    read: false,
                    write: false,
                    execute: false,
                },
                PAGE_READONLY | PAGE_EXECUTE_READ => MemoryPermissions::READ_ONLY,
                PAGE_READWRITE | PAGE_EXECUTE_READWRITE => MemoryPermissions::READ_WRITE,
                _ => return Err(STATUS_INVALID_PARAMETER),
            };
            let old_permissions = region.permissions;
            let old_protection = if !old_permissions.read && !old_permissions.write {
                PAGE_NOACCESS
            } else if old_permissions.read && !old_permissions.write {
                PAGE_READONLY
            } else {
                PAGE_READWRITE
            };
            processes
                .protect_memory(context.process_id, region.base, new_permissions)
                .map_err(|_| STATUS_ACCESS_DENIED)?;
            let writeback = processes
                .write_memory(context.process_id, base_pointer, adjusted_base)
                .and_then(|_| {
                    processes.write_memory(context.process_id, size_pointer, adjusted_size)
                })
                .and_then(|_| {
                    if old_protect_pointer.0 == 0 {
                        Ok(())
                    } else {
                        processes.write_memory(
                            context.process_id,
                            old_protect_pointer,
                            old_protection,
                        )
                    }
                });
            if writeback.is_err() {
                let _ = processes.protect_memory(context.process_id, region.base, old_permissions);
                let _ = processes.write_memory(context.process_id, base_pointer, requested_base);
                let _ = processes.write_memory(context.process_id, size_pointer, requested_size);
                return Err(STATUS_INVALID_PARAMETER);
            }
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtProtectVirtualMemory".to_owned()),
            protect_virtual_memory,
        )?;

        let processes = self.processes.clone();
        let query_virtual_memory: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 3 || !matches!(arguments[2] as u32, 0..=2) {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let base = arguments[0] as u32;
            let output = GuestAddress(arguments[1] as u32);
            if base == 0 || output.0 == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let region = processes
                .query_memory(context.process_id, GuestAddress(base))
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let protection = if !region.permissions.read && !region.permissions.write {
                PAGE_NOACCESS
            } else if region.permissions.read && !region.permissions.write {
                PAGE_READONLY
            } else {
                PAGE_READWRITE
            };
            let allocation_protection = if !region.allocation_permissions.read
                && !region.allocation_permissions.write
            {
                PAGE_NOACCESS
            } else if region.allocation_permissions.read && !region.allocation_permissions.write {
                PAGE_READONLY
            } else {
                PAGE_READWRITE
            };
            let fields = [
                region.base.0,
                region.base.0,
                allocation_protection,
                region.size as u32,
                MEM_COMMIT,
                protection,
                0x0002_0000, // MEM_PRIVATE
            ];
            let mut bytes = [0u8; 28];
            for (index, field) in fields.into_iter().enumerate() {
                bytes[index * 4..index * 4 + 4].copy_from_slice(&field.to_be_bytes());
            }
            processes
                .write_guest_bytes(context.process_id, output, &bytes)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtQueryVirtualMemory".to_owned()),
            query_virtual_memory,
        )?;
        Ok(())
    }

    /// Guest RTL_CRITICAL_SECTION contains a 16-byte dispatcher header and
    /// three 32-bit lock fields. Synchronize read/modify/write transitions
    /// across host threads without storing host pointers in guest memory.
    fn register_default_critical_section_shims(&self) -> Result<(), KernelError> {
        let processes = self.processes.clone();
        let lock = Arc::new(Mutex::new(()));
        let initialize: ContextualKernelCall = {
            let processes = processes.clone();
            let lock = lock.clone();
            Arc::new(move |context, arguments| {
                let address = critical_section_address(arguments)?;
                let _guard = lock.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
                let mut bytes = [0_u8; 0x1C];
                bytes[0] = 1; // Synchronization event.
                bytes[0x10..0x14].copy_from_slice(&(-1_i32).to_be_bytes());
                processes
                    .write_guest_bytes(context.process_id, address, &bytes)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            })
        };
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("RtlInitializeCriticalSection".to_owned()),
            initialize,
        )?;

        let spin_initialize: ContextualKernelCall = {
            let processes = processes.clone();
            let lock = lock.clone();
            Arc::new(move |context, arguments| {
                let address = critical_section_address(arguments)?;
                let spin = *arguments.get(1).ok_or(STATUS_INVALID_PARAMETER)?;
                let spin = u32::try_from(spin).map_err(|_| STATUS_INVALID_PARAMETER)?;
                let _guard = lock.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
                let mut bytes = [0_u8; 0x1C];
                bytes[0] = 1;
                bytes[1] = (spin as u64).div_ceil(256).min(255) as u8;
                bytes[0x10..0x14].copy_from_slice(&(-1_i32).to_be_bytes());
                processes
                    .write_guest_bytes(context.process_id, address, &bytes)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            })
        };
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("RtlInitializeCriticalSectionAndSpinCount".to_owned()),
            spin_initialize,
        )?;

        for (name, kind) in [
            ("RtlEnterCriticalSection", 0_u8),
            ("RtlTryEnterCriticalSection", 1_u8),
            ("RtlLeaveCriticalSection", 2_u8),
        ] {
            let processes = processes.clone();
            let lock = lock.clone();
            let bindings = self.guest_objects.clone();
            let call: ContextualKernelCall = Arc::new(move |context, arguments| {
                let address = critical_section_address(arguments)?;
                let _guard = lock.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
                let owner = bindings
                    .lock()
                    .map_err(|_| STATUS_NOT_SUPPORTED)?
                    .values()
                    .find(|binding| {
                        binding.process_id == context.process_id
                            && binding.thread_id == Some(context.thread_id)
                    })
                    .map(|binding| binding.address.0)
                    .ok_or(STATUS_NOT_SUPPORTED)?;
                let bytes = processes
                    .read_guest_bytes(context.process_id, address, 0x1C)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                if bytes[0] != 1 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                let count = i32::from_be_bytes(bytes[0x10..0x14].try_into().unwrap());
                let recursion = u32::from_be_bytes(bytes[0x14..0x18].try_into().unwrap());
                let current_owner = u32::from_be_bytes(bytes[0x18..0x1C].try_into().unwrap());
                let mut next = bytes;
                if kind == 2 {
                    if current_owner != owner || recursion == 0 || count < 0 {
                        return Err(STATUS_MUTANT_NOT_OWNED);
                    }
                    let count = count.checked_sub(1).ok_or(STATUS_NOT_SUPPORTED)?;
                    let recursion = recursion - 1;
                    next[0x10..0x14].copy_from_slice(&count.to_be_bytes());
                    next[0x14..0x18].copy_from_slice(&recursion.to_be_bytes());
                    if recursion == 0 {
                        next[0x18..0x1C].copy_from_slice(&0_u32.to_be_bytes());
                    }
                } else if current_owner == owner && recursion > 0 {
                    next[0x10..0x14].copy_from_slice(
                        &count
                            .checked_add(1)
                            .ok_or(STATUS_NOT_SUPPORTED)?
                            .to_be_bytes(),
                    );
                    next[0x14..0x18].copy_from_slice(
                        &recursion
                            .checked_add(1)
                            .ok_or(STATUS_NOT_SUPPORTED)?
                            .to_be_bytes(),
                    );
                } else if count == -1 && current_owner == 0 && recursion == 0 {
                    next[0x10..0x14].copy_from_slice(&0_i32.to_be_bytes());
                    next[0x14..0x18].copy_from_slice(&1_u32.to_be_bytes());
                    next[0x18..0x1C].copy_from_slice(&owner.to_be_bytes());
                } else if kind == 1 {
                    return Ok(0); // Try-enter reports contention without mutation.
                } else {
                    // Waiting requires a true guest scheduler suspension/resume.
                    // Never block the host worker or claim a lock not acquired.
                    return Err(STATUS_NOT_SUPPORTED);
                }
                processes
                    .write_guest_bytes(context.process_id, address, &next)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(if kind == 1 { 1 } else { 0 })
            });
            self.exports.bind_contextual_export(
                &self.modules,
                "xboxkrnl.exe",
                &KernelImportSymbol::Name(name.to_owned()),
                call,
            )?;
        }
        Ok(())
    }

    /// Exports a C runtime and a homebrew title lean on: privilege checks, string headers,
    /// handle-based events/semaphores and spin locks.
    fn register_default_runtime_support_shims(&self) -> Result<(), KernelError> {
        let bind = |name: &str, call: ContextualKernelCall| {
            self.exports.bind_contextual_export(
                &self.modules,
                "xboxkrnl.exe",
                &KernelImportSymbol::Name(name.to_owned()),
                call,
            )
        };
        // No system-flags header in the XEX means no executable privilege is granted.
        // Stubs whose Canary bodies are a constant or a single out-parameter write, bound with
        // the same results (xam_info.cc, xam_voice.cc, xam_session.cc, xboxkrnl_usbcam.cc,
        // xboxkrnl_crypt.cc, xam_net.cc, xboxkrnl_io.cc).
        let xam_bind = |name: &str, call: ContextualKernelCall| {
            self.exports.bind_contextual_export(
                &self.modules,
                "xam.xex",
                &KernelImportSymbol::Name(name.to_owned()),
                call,
            )
        };
        for (name, value) in [
            ("XamGetSystemVersion", 0_u64),
            ("XamVoiceHeadsetPresent", 0),
            ("XamVoiceClose", 0),
            ("XamVoiceSubmitPacket", 0x8007_00AA),
            ("NetDll_XNetRegisterKey", 0),
            ("NetDll_XNetXnAddrToInAddr", 1),
            ("NetDll_XNetInAddrToXnAddr", 1),
            // X_ERROR_FUNCTION_FAILED.
            ("NetDll_XNetQosListen", 0x65B),
        ] {
            xam_bind(name, Arc::new(move |_, _| Ok(value)))?;
        }
        bind("XeCryptBnQwBeSigVerify", Arc::new(|_, _| Ok(1)))?;
        // XUsbCamState::CamNotConnected.
        bind("XUsbcamGetState", Arc::new(|_, _| Ok(0)))?;
        bind("DbgBreakPoint", Arc::new(|_, _| Ok(0)))?;
        let processes = self.processes.clone();
        xam_bind(
            "XamVoiceCreate",
            Arc::new(move |context, arguments| {
                // The out pointer is nulled, then access is denied: no headset.
                let out = arguments.get(2).copied().unwrap_or(0) as u32;
                if out != 0 {
                    processes
                        .write_guest_bytes(context.process_id, GuestAddress(out), &[0; 4])
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                Ok(5)
            }),
        )?;
        let processes = self.processes.clone();
        xam_bind(
            "XamSessionCreateHandle",
            Arc::new(move |context, arguments| {
                let out = arguments.first().copied().unwrap_or(0) as u32;
                processes
                    .write_guest_bytes(
                        context.process_id,
                        GuestAddress(out),
                        &0xCAFE_DEAD_u32.to_be_bytes(),
                    )
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        let processes = self.processes.clone();
        xam_bind(
            "XamSessionRefObjByHandle",
            Arc::new(move |context, arguments| {
                // Canary hands back 0xDEADF00D so a title does not crash on a null object.
                let out = arguments.get(1).copied().unwrap_or(0) as u32;
                processes
                    .write_guest_bytes(
                        context.process_id,
                        GuestAddress(out),
                        &0xDEAD_F00D_u32.to_be_bytes(),
                    )
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        let processes = self.processes.clone();
        xam_bind(
            "XamUserGetDeviceContext",
            Arc::new(move |context, arguments| {
                // Titles mask the result; on failure they assume zero, so zero it and fail.
                let out = arguments.get(2).copied().unwrap_or(0) as u32;
                if out != 0 {
                    processes
                        .write_guest_bytes(context.process_id, GuestAddress(out), &[0; 4])
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                Ok(0x65B)
            }),
        )?;
        let processes = self.processes.clone();
        bind(
            "NtFlushBuffersFile",
            Arc::new(move |context, arguments| {
                let status_block = arguments.get(1).copied().unwrap_or(0) as u32;
                if status_block != 0 {
                    processes
                        .write_guest_bytes(context.process_id, GuestAddress(status_block), &[0; 8])
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                Ok(0)
            }),
        )?;
        // Offline network: WSAStartup/XNetStartup succeed as in Canary, but no socket can be
        // created (there are no host sockets), so every socket call reports the failure a title
        // sees without a network.
        let processes = self.processes.clone();
        xam_bind(
            "NetDll_WSAStartup",
            Arc::new(move |context, arguments| {
                let version = arguments.get(1).copied().unwrap_or(0) as u16;
                let data = arguments.get(2).copied().unwrap_or(0) as u32;
                if data != 0 {
                    let mut wsa = [0_u8; 0x190];
                    wsa[0..2].copy_from_slice(&version.to_be_bytes());
                    wsa[2..4].copy_from_slice(&0x0202_u16.to_be_bytes());
                    processes
                        .write_guest_bytes(context.process_id, GuestAddress(data), &wsa)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                Ok(0)
            }),
        )?;
        for name in ["NetDll_WSACleanup", "NetDll_XNetCleanup"] {
            xam_bind(name, Arc::new(|_, _| Ok(0)))?;
        }
        let net = self.net_state.clone();
        let processes = self.processes.clone();
        xam_bind(
            "NetDll_XNetStartup",
            Arc::new(move |context, arguments| {
                let params = arguments.get(1).copied().unwrap_or(0) as u32;
                if params != 0 {
                    let bytes = processes
                        .read_guest_bytes(
                            context.process_id,
                            GuestAddress(params),
                            XNET_STARTUP_PARAMS_SIZE,
                        )
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    net.lock()
                        .map_err(|_| STATUS_INVALID_PARAMETER)?
                        .startup_params = bytes;
                }
                Ok(0)
            }),
        )?;
        let net = self.net_state.clone();
        let processes = self.processes.clone();
        xam_bind(
            "NetDll_XNetGetOpt",
            Arc::new(move |context, arguments| {
                let option = arguments.get(1).copied().unwrap_or(0) as u32;
                let buffer = arguments.get(2).copied().unwrap_or(0) as u32;
                let size_pointer = arguments.get(3).copied().unwrap_or(0) as u32;
                if option != 1 {
                    return Ok(u64::from(WSAEINVAL));
                }
                let size = processes
                    .read_guest_bytes(context.process_id, GuestAddress(size_pointer), 4)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                let size =
                    u32::from_be_bytes(size.try_into().map_err(|_| STATUS_INVALID_PARAMETER)?);
                if (size as usize) < XNET_STARTUP_PARAMS_SIZE {
                    processes
                        .write_guest_bytes(
                            context.process_id,
                            GuestAddress(size_pointer),
                            &(XNET_STARTUP_PARAMS_SIZE as u32).to_be_bytes(),
                        )
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    return Ok(u64::from(WSAEMSGSIZE));
                }
                let mut params = net
                    .lock()
                    .map_err(|_| STATUS_INVALID_PARAMETER)?
                    .startup_params
                    .clone();
                params.resize(XNET_STARTUP_PARAMS_SIZE, 0);
                processes
                    .write_guest_bytes(context.process_id, GuestAddress(buffer), &params)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        let net = self.net_state.clone();
        let processes = self.processes.clone();
        xam_bind(
            "NetDll_XNetRandom",
            Arc::new(move |context, arguments| {
                let buffer = arguments.get(1).copied().unwrap_or(0) as u32;
                let length = arguments.get(2).copied().unwrap_or(0) as usize;
                if buffer == 0 || length == 0 {
                    return Ok(0);
                }
                // Canary uses a host random device; a fixed-seed xorshift keeps runs repeatable.
                let mut state = net.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
                if state.random == 0 {
                    state.random = 0x9E37_79B9_7F4A_7C15;
                }
                let mut bytes = Vec::with_capacity(length);
                while bytes.len() < length {
                    state.random ^= state.random << 13;
                    state.random ^= state.random >> 7;
                    state.random ^= state.random << 17;
                    bytes.push((state.random >> 24) as u8);
                }
                drop(state);
                processes
                    .write_guest_bytes(context.process_id, GuestAddress(buffer), &bytes)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        let net = self.net_state.clone();
        xam_bind(
            "NetDll_socket",
            Arc::new(move |_, _| {
                net.lock().map_err(|_| STATUS_INVALID_PARAMETER)?.last_error = WSAENETDOWN;
                Ok(0xFFFF_FFFF)
            }),
        )?;
        for name in [
            "NetDll_closesocket",
            "NetDll_ioctlsocket",
            "NetDll_setsockopt",
            "NetDll_getsockopt",
            "NetDll_bind",
            "NetDll_select",
            "NetDll_recvfrom",
            "NetDll_send",
            "NetDll_WSASendTo",
        ] {
            let net = self.net_state.clone();
            xam_bind(
                name,
                Arc::new(move |_, _| {
                    net.lock().map_err(|_| STATUS_INVALID_PARAMETER)?.last_error = WSAENOTSOCK;
                    Ok(0xFFFF_FFFF)
                }),
            )?;
        }
        let net = self.net_state.clone();
        xam_bind(
            "NetDll_WSAGetLastError",
            Arc::new(move |_, _| {
                Ok(u64::from(
                    net.lock().map_err(|_| STATUS_INVALID_PARAMETER)?.last_error,
                ))
            }),
        )?;
        // XexLoadImage / XexGetProcedureAddress / XexUnloadImage for the two system modules
        // (Canary resolves them to the kernel modules it already holds); any other image would
        // have to be loaded from the VFS, which this runtime does not do, so it is refused.
        let processes = self.processes.clone();
        bind(
            "XexLoadImage",
            Arc::new(move |context, arguments| {
                let name_pointer = arguments.first().copied().unwrap_or(0) as u32;
                let handle_out = arguments.get(3).copied().unwrap_or(0) as u32;
                let name = read_guest_c_string(&processes, context.process_id, name_pointer, 260)?
                    .to_ascii_lowercase();
                let Some((_, handle)) = SYSTEM_MODULE_HANDLES
                    .iter()
                    .find(|(module, _)| *module == name)
                else {
                    return Ok(STATUS_NO_SUCH_FILE_ERROR as u32 as u64);
                };
                if handle_out != 0 {
                    processes
                        .write_guest_bytes(
                            context.process_id,
                            GuestAddress(handle_out),
                            &handle.to_be_bytes(),
                        )
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                Ok(0)
            }),
        )?;
        bind(
            "XexUnloadImage",
            Arc::new(|_, arguments| {
                let handle = arguments.first().copied().unwrap_or(0) as u32;
                if SYSTEM_MODULE_HANDLES
                    .iter()
                    .any(|(_, value)| *value == handle)
                {
                    Ok(0)
                } else {
                    Ok(STATUS_INVALID_HANDLE_VALUE as u32 as u64)
                }
            }),
        )?;
        let processes = self.processes.clone();
        let modules = self.modules.clone();
        let thunks = self.dynamic_thunks.clone();
        bind(
            "XexGetProcedureAddress",
            Arc::new(move |context, arguments| {
                let handle = arguments.first().copied().unwrap_or(0) as u32;
                let selector = arguments.get(1).copied().unwrap_or(0) as u32;
                let out = arguments.get(2).copied().unwrap_or(0) as u32;
                let Some((library, _)) = SYSTEM_MODULE_HANDLES
                    .iter()
                    .find(|(_, value)| *value == handle)
                    .map(|(module, value)| (*module, *value))
                else {
                    return Ok(STATUS_INVALID_HANDLE_VALUE as u32 as u64);
                };
                // A value below 0x10000 is an ordinal, otherwise a pointer to the export name.
                let symbol = if selector < 0x1_0000 {
                    KernelImportSymbol::Ordinal(selector as u16)
                } else {
                    KernelImportSymbol::Name(read_guest_c_string(
                        &processes,
                        context.process_id,
                        selector,
                        128,
                    )?)
                };
                let Ok(export) = modules.resolve(library, &symbol) else {
                    return Ok(STATUS_DRIVER_ENTRYPOINT_NOT_FOUND as u32 as u64);
                };
                let address = if export.kind == KernelExportKind::Variable {
                    match modules.resolve_variable_address(library, export.ordinal) {
                        Ok(address) => address,
                        Err(_) => return Ok(STATUS_DRIVER_ENTRYPOINT_NOT_FOUND as u32 as u64),
                    }
                } else {
                    let mut table = thunks.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
                    let key = (library, export.ordinal);
                    if let Some(address) = table.by_export.get(&key) {
                        *address
                    } else {
                        let block = processes
                            .allocate_shared_kernel_memory(
                                16,
                                16,
                                MemoryPermissions::READ_WRITE_EXECUTE,
                            )
                            .map_err(kernel_error_status)?;
                        let mut code = Vec::with_capacity(16);
                        for word in [0x4400_0042_u32, 0x4E80_0020, 0x6000_0000, 0x6000_0000] {
                            code.extend_from_slice(&word.to_be_bytes());
                        }
                        processes
                            .write_shared_kernel_bytes(block, &code)
                            .map_err(kernel_error_status)?;
                        table.by_export.insert(key, block.0);
                        table.by_pc.insert(
                            block.0,
                            (
                                library.to_owned(),
                                export.ordinal,
                                export.syscall_id,
                                export.implemented,
                            ),
                        );
                        block.0
                    }
                };
                if out != 0 {
                    processes
                        .write_guest_bytes(
                            context.process_id,
                            GuestAddress(out),
                            &address.to_be_bytes(),
                        )
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                Ok(0)
            }),
        )?;
        bind("XexCheckExecutablePrivilege", Arc::new(|_, _| Ok(0)))?;
        bind("DbgPrint", Arc::new(|_, _| Ok(0)))?;
        // Void or status-only calls with nothing to do in this emulation. The title-terminate
        // notification routine is recorded by nobody, so it is never called at exit.
        for name in [
            "ExRegisterTitleTerminateNotification",
            "KeEnableFpuExceptions",
            "KeLockL2",
            "KeUnlockL2",
            "RtlFreeAnsiString",
            "KiApcNormalRoutineNop",
            // EDRAM training is a hardware step; the emulated EDRAM needs none.
            "VdRetrainEDRAM",
            "VdRetrainEDRAMWorker",
        ] {
            bind(name, Arc::new(|_, _| Ok(0)))?;
        }
        // ExGetXConfigSetting: only the user category (3). Language 1 and country 103 come
        // from the console's own log (XSDK milestone 31); the time-zone settings read 0. The
        // video-flags size and value (setting 0x0A) are NOT verified against a console.
        let processes = self.processes.clone();
        bind(
            "ExGetXConfigSetting",
            Arc::new(move |context, arguments| {
                // (category u16, setting u16, buffer, buffer bytes u16, required bytes u16*)
                let category = arguments.first().copied().unwrap_or(0) as u16;
                let setting = arguments.get(1).copied().unwrap_or(0) as u16;
                let buffer = arguments.get(2).copied().unwrap_or(0) as u32;
                let capacity = arguments.get(3).copied().unwrap_or(0) as u16;
                let required_pointer = arguments.get(4).copied().unwrap_or(0) as u32;
                const INVALID_PARAMETER_2: NtStatus = 0xC000_00F0_u32 as i32;
                const BUFFER_TOO_SMALL: NtStatus = 0xC000_0023_u32 as i32;
                let value: Vec<u8> = match (category, setting) {
                    (3, 1..=7) => vec![0; 4],
                    (3, 9) => vec![1],
                    (3, 10) => 0x0004_0000_u32.to_be_bytes().to_vec(),
                    (3, 14) => vec![103],
                    _ => return Err(INVALID_PARAMETER_2),
                };
                if required_pointer != 0 {
                    processes
                        .write_guest_bytes(
                            context.process_id,
                            GuestAddress(required_pointer),
                            &(value.len() as u16).to_be_bytes(),
                        )
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                if buffer == 0 || usize::from(capacity) < value.len() {
                    return Err(BUFFER_TOO_SMALL);
                }
                processes
                    .write_guest_bytes(context.process_id, GuestAddress(buffer), &value)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        // ObReferenceObjectByHandle hands back the guest address that backs a handle (a thread's
        // KTHREAD today); references are not counted, so ObDereferenceObject has nothing to do.
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        bind(
            "ObReferenceObjectByHandle",
            Arc::new(move |context, arguments| {
                // (handle, object type, object*)
                let handle = arguments.first().copied().unwrap_or(0) as u32;
                let output = arguments.get(2).copied().unwrap_or(0) as u32;
                if output == 0 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                let address = bindings
                    .lock()
                    .map_err(|_| STATUS_NOT_SUPPORTED)?
                    .get(&handle)
                    .filter(|binding| binding.process_id == context.process_id)
                    .map(|binding| binding.address.0)
                    .ok_or(STATUS_INVALID_HANDLE)?;
                processes
                    .write_memory(context.process_id, GuestAddress(output), address)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        bind("ObDereferenceObject", Arc::new(|_, _| Ok(0)))?;
        // NtWaitForSingleObjectEx(handle, processor mode, alertable, timeout*): the handle form
        // of KeWaitForSingleObject. With cooperative waits it polls and retries; otherwise it
        // blocks the host thread like the other waits.
        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let wait_clock = self.clock.clone();
        let coop = self.cooperative.clone();
        bind(
            "NtWaitForSingleObjectEx",
            Arc::new(move |context, arguments| {
                let handle = arguments.first().copied().unwrap_or(0) as u32;
                let timeout = nt_timeout_from_guest(
                    &processes,
                    &wait_clock,
                    context.process_id,
                    arguments.get(3).copied().unwrap_or(0) as u32,
                )?;
                let cooperative = coop.active().then_some(&coop);
                let deadline =
                    cooperative.and_then(|waits| waits.deadline(context.thread_id, timeout));
                let effective = if cooperative.is_some() {
                    Some(Duration::ZERO)
                } else {
                    timeout
                };
                let result = objects
                    .wait_one(handle, context.thread_id, effective)
                    .map_err(kernel_error_status)?;
                if let Some(waits) = cooperative {
                    if result == WaitResult::Timeout && !waits.expired(deadline) {
                        waits.request_retry(context.thread_id);
                    } else {
                        waits.finish(context.thread_id);
                    }
                }
                Ok(match result {
                    WaitResult::Signaled(_) => STATUS_SUCCESS as u32 as u64,
                    WaitResult::Abandoned(index) => {
                        (STATUS_ABANDONED_WAIT_0 as u32 + index as u32) as u64
                    }
                    WaitResult::Timeout => STATUS_TIMEOUT as u32 as u64,
                    WaitResult::KernelApc => STATUS_KERNEL_APC as u32 as u64,
                    WaitResult::UserApc => STATUS_USER_APC as u32 as u64,
                    WaitResult::Terminated => STATUS_THREAD_IS_TERMINATING as u32 as u64,
                })
            }),
        )?;
        // VdQueryVideoFlags follows Canary's rule over the mode VdQueryVideoMode reports
        // (1920 wide, widescreen): bit 0 widescreen, bit 1 width >= 1024, bit 2 width >= 1920.
        // Not verified against a console.
        bind("VdQueryVideoFlags", Arc::new(|_, _| Ok(0b111)))?;
        bind("VdIsHSIOTrainingSucceeded", Arc::new(|_, _| Ok(1)))?;
        // Display-mode programming has no hardware behind it here: the calls are accepted and
        // report success (Canary does the same for these). NOT verified against a console;
        // VdGetCurrentDisplayInformation fills its 0x58-byte block with zeros.
        for name in [
            "VdSetDisplayMode",
            "VdSetDisplayModeOverride",
            "VdPersistDisplay",
            "VdInitializeScalerCommandBuffer",
        ] {
            bind(name, Arc::new(|_, _| Ok(0)))?;
        }
        let processes = self.processes.clone();
        bind(
            "VdGetCurrentDisplayInformation",
            Arc::new(move |context, arguments| {
                let output = arguments.first().copied().unwrap_or(0) as u32;
                if output == 0 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                processes
                    .write_guest_bytes(context.process_id, GuestAddress(output), &[0_u8; 0x58])
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        // XAudioGetVoiceCategoryVolume(category, float*): full volume, as Canary answers.
        // Not verified against a console.
        let processes = self.processes.clone();
        bind(
            "XAudioGetVoiceCategoryVolume",
            Arc::new(move |context, arguments| {
                let volume = arguments.get(1).copied().unwrap_or(0) as u32;
                if volume == 0 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                processes
                    .write_guest_bytes(
                        context.process_id,
                        GuestAddress(volume),
                        &1.0_f32.to_bits().to_be_bytes(),
                    )
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        // The usual NTSTATUS -> Win32 error map; anything else is ERROR_MR_MID_NOT_FOUND (317),
        // which is what Windows answers for a status without a message.
        bind(
            "RtlNtStatusToDosError",
            Arc::new(|_, arguments| {
                let status = arguments.first().copied().unwrap_or(0) as u32;
                let dos_error: u32 = match status {
                    0x0000_0000 => 0,
                    0x0000_0103 => 997,
                    0x8000_0005 => 234,
                    0x8000_0006 => 18,
                    0xC000_0001 => 31,
                    0xC000_0002 => 1,
                    0xC000_0005 => 998,
                    0xC000_0008 => 6,
                    0xC000_000D => 87,
                    0xC000_000F | 0xC000_0034 => 2,
                    0xC000_0011 => 38,
                    0xC000_0017 => 8,
                    0xC000_0022 => 5,
                    0xC000_0023 => 122,
                    0xC000_0033 => 123,
                    0xC000_0035 => 183,
                    0xC000_003A => 3,
                    0xC000_0043 => 32,
                    0xC000_007F => 112,
                    0xC000_00BB => 50,
                    0xC000_0101 => 145,
                    0xC000_0103 => 267,
                    _ => 317,
                };
                Ok(u64::from(dos_error))
            }),
        )?;
        // VdGetCurrentDisplayGamma(type*, gamma*): gamma type 2 and 2.2, as Canary reports.
        // Not verified against a console.
        let processes = self.processes.clone();
        bind(
            "VdGetCurrentDisplayGamma",
            Arc::new(move |context, arguments| {
                let type_pointer = arguments.first().copied().unwrap_or(0) as u32;
                let gamma_pointer = arguments.get(1).copied().unwrap_or(0) as u32;
                if type_pointer == 0 || gamma_pointer == 0 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                processes
                    .write_guest_bytes(
                        context.process_id,
                        GuestAddress(type_pointer),
                        &2_u32.to_be_bytes(),
                    )
                    .and_then(|()| {
                        processes.write_guest_bytes(
                            context.process_id,
                            GuestAddress(gamma_pointer),
                            &2.2_f32.to_bits().to_be_bytes(),
                        )
                    })
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        let processes = self.processes.clone();
        bind(
            "RtlFillMemoryUlong",
            Arc::new(move |context, arguments| {
                // (destination, length in bytes, 32-bit pattern)
                let destination = arguments.first().copied().unwrap_or(0) as u32;
                let length = arguments.get(1).copied().unwrap_or(0) as u32 & !3;
                let pattern = arguments.get(2).copied().unwrap_or(0) as u32;
                let bytes: Vec<u8> = (0..length / 4)
                    .flat_map(|_| pattern.to_be_bytes())
                    .collect();
                processes
                    .write_guest_bytes(context.process_id, GuestAddress(destination), &bytes)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        let processes = self.processes.clone();
        bind(
            "RtlCompareMemoryUlong",
            Arc::new(move |context, arguments| {
                // Returns how many leading bytes (a multiple of 4) equal the pattern.
                let source = arguments.first().copied().unwrap_or(0) as u32;
                let length = arguments.get(1).copied().unwrap_or(0) as u32 & !3;
                let pattern = arguments.get(2).copied().unwrap_or(0) as u32;
                let bytes = processes
                    .read_guest_bytes(context.process_id, GuestAddress(source), length as usize)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                let matched = bytes
                    .chunks_exact(4)
                    .take_while(|word| *word == pattern.to_be_bytes())
                    .count();
                Ok((matched * 4) as u64)
            }),
        )?;

        // ANSI_STRING / UNICODE_STRING headers: {u16 length, u16 maximum, u32 buffer}.
        for (name, wide) in [("RtlInitAnsiString", false), ("RtlInitUnicodeString", true)] {
            let processes = self.processes.clone();
            bind(
                name,
                Arc::new(move |context, arguments| {
                    let destination = arguments.first().copied().unwrap_or(0) as u32;
                    let source = arguments.get(1).copied().unwrap_or(0) as u32;
                    if destination == 0 {
                        return Err(STATUS_INVALID_PARAMETER);
                    }
                    let unit = if wide { 2_u32 } else { 1 };
                    let mut length = 0_u32;
                    if source != 0 {
                        loop {
                            let bytes = processes
                                .read_guest_bytes(
                                    context.process_id,
                                    GuestAddress(source + length * unit),
                                    unit as usize,
                                )
                                .map_err(|_| STATUS_INVALID_PARAMETER)?;
                            if bytes.iter().all(|byte| *byte == 0) || length >= 0x7FFF {
                                break;
                            }
                            length += 1;
                        }
                    }
                    let bytes_long = (length * unit) as u16;
                    let maximum = if source == 0 {
                        0
                    } else {
                        bytes_long + unit as u16
                    };
                    let mut header = [0_u8; 8];
                    header[0..2].copy_from_slice(&bytes_long.to_be_bytes());
                    header[2..4].copy_from_slice(&maximum.to_be_bytes());
                    header[4..8].copy_from_slice(&source.to_be_bytes());
                    processes
                        .write_guest_bytes(context.process_id, GuestAddress(destination), &header)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    Ok(0)
                }),
            )?;
        }

        // Handle-based events. Names are not kept: objects are always unnamed.
        let objects = self.objects.clone();
        let processes = self.processes.clone();
        bind(
            "NtCreateEvent",
            Arc::new(move |context, arguments| {
                // (handle*, OBJECT_ATTRIBUTES*, type: 0 notification / 1 synchronization, initial)
                let handle_pointer = arguments.first().copied().unwrap_or(0) as u32;
                let event_type = arguments.get(2).copied().unwrap_or(0) as u32;
                let initial = arguments.get(3).copied().unwrap_or(0) != 0;
                if handle_pointer == 0 || event_type > 1 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                let handle = objects
                    .create_event(event_type == 0, initial, None)
                    .map_err(kernel_error_status)?;
                processes
                    .write_memory(context.process_id, GuestAddress(handle_pointer), handle)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        let objects = self.objects.clone();
        let processes = self.processes.clone();
        bind(
            "NtSetEvent",
            Arc::new(move |context, arguments| {
                let handle = arguments.first().copied().unwrap_or(0) as u32;
                let previous_pointer = arguments.get(1).copied().unwrap_or(0) as u32;
                let previous = objects.set_event(handle).map_err(kernel_error_status)?;
                if previous_pointer != 0 {
                    processes
                        .write_memory(
                            context.process_id,
                            GuestAddress(previous_pointer),
                            u32::from(previous),
                        )
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                Ok(0)
            }),
        )?;
        let objects = self.objects.clone();
        bind(
            "NtClearEvent",
            Arc::new(move |_, arguments| {
                let handle = arguments.first().copied().unwrap_or(0) as u32;
                objects.reset_event(handle).map_err(kernel_error_status)?;
                Ok(0)
            }),
        )?;
        let objects = self.objects.clone();
        let processes = self.processes.clone();
        bind(
            "NtCreateSemaphore",
            Arc::new(move |context, arguments| {
                // (handle*, OBJECT_ATTRIBUTES*, initial, maximum)
                let handle_pointer = arguments.first().copied().unwrap_or(0) as u32;
                let initial = arguments.get(2).copied().unwrap_or(0) as u32;
                let maximum = arguments.get(3).copied().unwrap_or(0) as u32;
                if handle_pointer == 0 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                let handle = objects
                    .create_semaphore(initial, maximum, None)
                    .map_err(kernel_error_status)?;
                processes
                    .write_memory(context.process_id, GuestAddress(handle_pointer), handle)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                Ok(0)
            }),
        )?;
        let objects = self.objects.clone();
        let processes = self.processes.clone();
        bind(
            "NtReleaseSemaphore",
            Arc::new(move |context, arguments| {
                // (handle, release count, previous count*)
                let handle = arguments.first().copied().unwrap_or(0) as u32;
                let count = arguments.get(1).copied().unwrap_or(0) as u32;
                let previous_pointer = arguments.get(2).copied().unwrap_or(0) as u32;
                let previous = objects
                    .release_semaphore(handle, count)
                    .map_err(kernel_error_status)?;
                if previous_pointer != 0 {
                    processes
                        .write_memory(context.process_id, GuestAddress(previous_pointer), previous)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                Ok(0)
            }),
        )?;

        // Spin locks: one guest thread runs at a time here, so a lock is its word plus the
        // IRQL change. KfAcquireSpinLock returns the IRQL to restore.
        let processes = self.processes.clone();
        let irql_by_thread = self.irql_by_thread.clone();
        let kpcr_by_thread = self.kpcr_by_thread.clone();
        bind(
            "KfAcquireSpinLock",
            Arc::new(move |context, arguments| {
                let lock = arguments.first().copied().unwrap_or(0) as u32;
                if lock != 0 {
                    processes
                        .write_memory(context.process_id, GuestAddress(lock), 1)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                let previous = update_guest_irql(
                    &processes,
                    &irql_by_thread,
                    &kpcr_by_thread,
                    context.thread_id,
                    2,
                    1,
                )?;
                Ok(u64::from(previous))
            }),
        )?;
        let processes = self.processes.clone();
        let irql_by_thread = self.irql_by_thread.clone();
        let kpcr_by_thread = self.kpcr_by_thread.clone();
        bind(
            "KfReleaseSpinLock",
            Arc::new(move |context, arguments| {
                let lock = arguments.first().copied().unwrap_or(0) as u32;
                let old_irql = arguments.get(1).copied().unwrap_or(0);
                if old_irql > 31 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                if lock != 0 {
                    processes
                        .write_memory(context.process_id, GuestAddress(lock), 0)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                }
                update_guest_irql(
                    &processes,
                    &irql_by_thread,
                    &kpcr_by_thread,
                    context.thread_id,
                    old_irql as u8,
                    -1,
                )?;
                Ok(0)
            }),
        )?;
        for (name, value) in [
            ("KeAcquireSpinLockAtRaisedIrql", 1_u32),
            ("KeReleaseSpinLockFromRaisedIrql", 0),
        ] {
            let processes = self.processes.clone();
            bind(
                name,
                Arc::new(move |context, arguments| {
                    let lock = arguments.first().copied().unwrap_or(0) as u32;
                    if lock != 0 {
                        processes
                            .write_memory(context.process_id, GuestAddress(lock), value)
                            .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    }
                    Ok(0)
                }),
            )?;
        }
        Ok(())
    }

    fn register_default_event_shims(&self) -> Result<(), KernelError> {
        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let initialize_event: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 3 || arguments[1] > 1 || arguments[2] > 1 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            let mut bindings = bindings.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
            if bindings.values().any(|binding| {
                binding.process_id == context.process_id && binding.address == address
            }) {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let manual_reset = arguments[1] == 0;
            let initial_state = arguments[2] != 0;
            let handle = objects
                .create_event(manual_reset, initial_state, None)
                .map_err(kernel_error_status)?;
            let header = initialized_dispatcher_header(
                address,
                if manual_reset {
                    GuestObjectType::EventNotification as u8
                } else {
                    GuestObjectType::EventSynchronization as u8
                },
                i32::from(initial_state),
            )
            .map_err(kernel_error_status)?;
            if processes
                .write_dispatcher_header(context.process_id, address, header)
                .is_err()
            {
                let _ = objects.close(handle);
                return Err(STATUS_INVALID_PARAMETER);
            }
            bindings.insert(
                handle,
                GuestObjectBinding {
                    process_id: context.process_id,
                    address,
                    thread_id: None,
                },
            );
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeInitializeEvent".to_owned()),
            initialize_event,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let initialize_semaphore: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 3 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            let initial_count = arguments[1] as u32;
            let maximum_count = arguments[2] as u32;
            let mut bindings = bindings.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
            if bindings.values().any(|binding| {
                binding.process_id == context.process_id && binding.address == address
            }) {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle = objects
                .create_semaphore(initial_count, maximum_count, None)
                .map_err(kernel_error_status)?;
            let header = initialized_dispatcher_header(
                address,
                GuestObjectType::Semaphore as u8,
                initial_count as i32,
            )
            .map_err(kernel_error_status)?;
            let mut guest_semaphore = GuestKSemaphore::default();
            guest_semaphore.set_dispatcher_header(header);
            guest_semaphore.set_limit(maximum_count);
            if processes
                .write_guest_bytes(context.process_id, address, &guest_semaphore.encode())
                .is_err()
            {
                let _ = objects.close(handle);
                return Err(STATUS_INVALID_PARAMETER);
            }
            bindings.insert(
                handle,
                GuestObjectBinding {
                    process_id: context.process_id,
                    address,
                    thread_id: None,
                },
            );
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeInitializeSemaphore".to_owned()),
            initialize_semaphore,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let release_semaphore: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 3 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            let adjustment = arguments[2] as u32;
            let (handle, binding) =
                guest_object_binding_at(&bindings, context.process_id, address)?;
            let mut header = processes
                .read_dispatcher_header(binding.process_id, binding.address)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            processes
                .write_dispatcher_header(binding.process_id, binding.address, header)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let previous = objects
                .release_semaphore(handle, adjustment)
                .map_err(kernel_error_status)?;
            header.signal_state = objects.signal_state(handle).map_err(kernel_error_status)?;
            processes
                .write_dispatcher_header(binding.process_id, binding.address, header)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(previous as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeReleaseSemaphore".to_owned()),
            release_semaphore,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let initialize_mutant: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 || arguments[1] > 1 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            let mut bindings = bindings.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
            if bindings.values().any(|binding| {
                binding.process_id == context.process_id && binding.address == address
            }) {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let initial_owner = (arguments[1] != 0).then_some(context.thread_id);
            let owner_address = if initial_owner.is_some() {
                bindings
                    .values()
                    .find(|binding| {
                        binding.process_id == context.process_id
                            && binding.thread_id == Some(context.thread_id)
                    })
                    .map(|binding| binding.address.0)
                    .ok_or(STATUS_INVALID_HANDLE)?
            } else {
                0
            };
            let handle = objects
                .create_mutant(initial_owner, None)
                .map_err(kernel_error_status)?;
            let header = initialized_dispatcher_header(
                address,
                GuestObjectType::Mutant as u8,
                i32::from(initial_owner.is_none()),
            )
            .map_err(kernel_error_status)?;
            let mut guest_mutant = GuestKMutant::default();
            guest_mutant.set_dispatcher_header(header);
            let list_head = address
                .0
                .checked_add(0x10)
                .ok_or(STATUS_INVALID_PARAMETER)?;
            guest_mutant.set_list_entry(GuestListEntry {
                forward: list_head,
                backward: list_head,
            });
            guest_mutant.set_owner(owner_address);
            guest_mutant.set_abandoned(false);
            if processes
                .write_guest_bytes(context.process_id, address, &guest_mutant.encode())
                .is_err()
            {
                let _ = objects.close(handle);
                return Err(STATUS_INVALID_PARAMETER);
            }
            bindings.insert(
                handle,
                GuestObjectBinding {
                    process_id: context.process_id,
                    address,
                    thread_id: None,
                },
            );
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeInitializeMutant".to_owned()),
            initialize_mutant,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let release_mutant: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 4 || arguments[2] != 0 {
                return Err(STATUS_NOT_SUPPORTED);
            }
            let address = GuestAddress(arguments[0] as u32);
            let (handle, binding) =
                guest_object_binding_at(&bindings, context.process_id, address)?;
            let bytes = processes
                .read_guest_bytes(
                    binding.process_id,
                    binding.address,
                    crate::kernel_abi::GUEST_KMUTANT_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut guest_mutant =
                GuestKMutant::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            processes
                .write_guest_bytes(binding.process_id, binding.address, &guest_mutant.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let previous_state = objects.signal_state(handle).map_err(kernel_error_status)?;
            if !objects
                .release_mutant(handle, context.thread_id)
                .map_err(kernel_error_status)?
            {
                return Err(STATUS_MUTANT_NOT_OWNED);
            }
            let mut header = processes
                .read_dispatcher_header(binding.process_id, binding.address)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            header.signal_state = objects.signal_state(handle).map_err(kernel_error_status)?;
            if header.signal_state != 0 {
                guest_mutant.set_owner(0);
                guest_mutant.set_abandoned(false);
            }
            guest_mutant.set_dispatcher_header(header);
            processes
                .write_guest_bytes(binding.process_id, binding.address, &guest_mutant.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(previous_state as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeReleaseMutant".to_owned()),
            release_mutant,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let set_event: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = arguments.first().copied().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            update_guest_event_at(
                &objects,
                &processes,
                &bindings,
                context.process_id,
                GuestAddress(address),
                true,
                arguments.get(1).copied().unwrap_or(0) as u8,
            )
            .map(u64::from)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeSetEvent".to_owned()),
            set_event.clone(),
        )?;
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeSetEventBoostPriority".to_owned()),
            set_event,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let reset_event: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = arguments.first().copied().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            update_guest_event_at(
                &objects,
                &processes,
                &bindings,
                context.process_id,
                GuestAddress(address),
                false,
                0,
            )
            .map(u64::from)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeResetEvent".to_owned()),
            reset_event,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let scheduler = self.scheduler.clone();
        let bindings = self.guest_objects.clone();
        let irql_by_thread = self.irql_by_thread.clone();
        let wait_single_clock = self.clock.clone();
        let coop = self.cooperative.clone();
        let wait_single: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 5 || arguments[2] > 1 || arguments[3] > 1 {
                return Err(STATUS_NOT_SUPPORTED);
            }
            let address = arguments[0] as u32;
            let timeout = nt_timeout_from_guest(
                &processes,
                &wait_single_clock,
                context.process_id,
                arguments[4] as u32,
            )?;
            match wait_guest_object_at(
                GuestWaitContext {
                    objects: &objects,
                    processes: &processes,
                    scheduler: &scheduler,
                    bindings: &bindings,
                    process_id: context.process_id,
                    thread_id: context.thread_id,
                    cooperative: Some(&coop),
                },
                GuestAddress(address),
                timeout,
                arguments[3] != 0,
                arguments[2] == 1,
                arguments[1] as u8,
                irql_by_thread
                    .lock()
                    .map_err(|_| STATUS_NOT_SUPPORTED)?
                    .get(&context.thread_id)
                    .copied()
                    .unwrap_or(0),
            )? {
                WaitResult::Signaled(_) => Ok(STATUS_SUCCESS as u32 as u64),
                WaitResult::Abandoned(index) => {
                    Ok((STATUS_ABANDONED_WAIT_0 as u32 + index as u32) as u64)
                }
                WaitResult::Timeout => Ok(STATUS_TIMEOUT as u32 as u64),
                WaitResult::KernelApc => Ok(STATUS_KERNEL_APC as u32 as u64),
                WaitResult::UserApc => Ok(STATUS_USER_APC as u32 as u64),
                WaitResult::Terminated => Ok(STATUS_THREAD_IS_TERMINATING as u32 as u64),
            }
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeWaitForSingleObject".to_owned()),
            wait_single,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let scheduler = self.scheduler.clone();
        let bindings = self.guest_objects.clone();
        let irql_by_thread = self.irql_by_thread.clone();
        let wait_multiple_clock = self.clock.clone();
        let coop = self.cooperative.clone();
        let wait_multiple: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 8 || arguments[0] == 0 || arguments[0] > 64 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let count = arguments[0] as usize;
            let array_address = GuestAddress(arguments[1] as u32);
            let wait_all = match arguments[2] {
                0 => true,
                1 => false,
                _ => return Err(STATUS_INVALID_PARAMETER),
            };
            if arguments[4] > 1 || arguments[5] > 1 {
                return Err(STATUS_NOT_SUPPORTED);
            }
            let timeout = nt_timeout_from_guest(
                &processes,
                &wait_multiple_clock,
                context.process_id,
                arguments[6] as u32,
            )?;
            let bytes = processes
                .read_guest_bytes(context.process_id, array_address, count * 4)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let addresses = bytes
                .chunks_exact(4)
                .map(|chunk| GuestAddress(u32::from_be_bytes(chunk.try_into().unwrap())))
                .collect::<Vec<_>>();
            let wait_block_array = arguments[7] as u32;
            let original_blocks = prepare_guest_wait_blocks(
                &processes,
                &bindings,
                context.process_id,
                context.thread_id,
                &addresses,
                wait_all,
                wait_block_array,
            )?;
            let wait_result = wait_guest_objects_at(
                GuestWaitContext {
                    objects: &objects,
                    processes: &processes,
                    scheduler: &scheduler,
                    bindings: &bindings,
                    process_id: context.process_id,
                    thread_id: context.thread_id,
                    cooperative: Some(&coop),
                },
                &addresses,
                wait_all,
                timeout,
                arguments[5] != 0,
                arguments[4] == 1,
                arguments[3] as u8,
                irql_by_thread
                    .lock()
                    .map_err(|_| STATUS_NOT_SUPPORTED)?
                    .get(&context.thread_id)
                    .copied()
                    .unwrap_or(0),
                wait_block_array,
            );
            restore_guest_wait_blocks(
                &processes,
                context.process_id,
                wait_block_array,
                original_blocks.as_deref(),
            )?;
            match wait_result? {
                WaitResult::Signaled(index) => Ok(if wait_all { 0 } else { index as u64 }),
                WaitResult::Abandoned(index) => {
                    Ok((STATUS_ABANDONED_WAIT_0 as u32 + index as u32) as u64)
                }
                WaitResult::Timeout => Ok(STATUS_TIMEOUT as u32 as u64),
                WaitResult::KernelApc => Ok(STATUS_KERNEL_APC as u32 as u64),
                WaitResult::UserApc => Ok(STATUS_USER_APC as u32 as u64),
                WaitResult::Terminated => Ok(STATUS_THREAD_IS_TERMINATING as u32 as u64),
            }
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeWaitForMultipleObjects".to_owned()),
            wait_multiple,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let scheduler = self.scheduler.clone();
        let bindings = self.guest_objects.clone();
        let delay_clock = self.clock.clone();
        let delay_credit = self.time_base_credit.clone();
        let delay_virtual = self.deterministic_interrupts.clone();
        let coop = self.cooperative.clone();
        let delay_thread: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 3 || arguments[0] > 1 || arguments[1] > 1 {
                return Err(STATUS_NOT_SUPPORTED);
            }
            let timeout = nt_timeout_from_guest(
                &processes,
                &delay_clock,
                context.process_id,
                arguments[2] as u32,
            )?
            .ok_or(STATUS_INVALID_PARAMETER)?;
            // Sleeping lets guest time pass: credit the time base (50 MHz) so
            // code that busy-waits on mftb between sleeps sees the elapsed time.
            let sleep_ticks = (timeout.as_nanos() * XENON_TIME_BASE_HZ as u128 / 1_000_000_000)
                .min(u64::MAX as u128) as u64;
            // Cooperative sleeps are deadlines in guest ticks; crediting the time base on
            // every retry would count the sleep many times over.
            if !coop.active() {
                delay_credit.fetch_add(sleep_ticks, Ordering::AcqRel);
            }
            if delay_virtual.load(Ordering::Acquire) && !coop.active() {
                // Deterministic mode: guest time jumps forward by the credited ticks and the
                // call returns at once, so no host-clock wait decides when the guest resumes.
                return Ok(STATUS_SUCCESS as u32 as u64);
            }
            match delay_guest_thread(
                GuestWaitContext {
                    objects: &objects,
                    processes: &processes,
                    scheduler: &scheduler,
                    bindings: &bindings,
                    process_id: context.process_id,
                    thread_id: context.thread_id,
                    cooperative: Some(&coop),
                },
                timeout,
                arguments[1] != 0,
                arguments[0] == 1,
            )? {
                WaitResult::Timeout => Ok(STATUS_SUCCESS as u32 as u64),
                WaitResult::KernelApc => Ok(STATUS_KERNEL_APC as u32 as u64),
                WaitResult::UserApc => Ok(STATUS_USER_APC as u32 as u64),
                WaitResult::Abandoned(index) => {
                    Ok((STATUS_ABANDONED_WAIT_0 as u32 + index as u32) as u64)
                }
                WaitResult::Signaled(_) => Ok(STATUS_SUCCESS as u32 as u64),
                WaitResult::Terminated => Ok(STATUS_THREAD_IS_TERMINATING as u32 as u64),
            }
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeDelayExecutionThread".to_owned()),
            delay_thread,
        )?;

        let clock = self.clock.clone();
        let processes = self.processes.clone();
        let query_interrupt_time: ContextualKernelCall = Arc::new(move |_, _| {
            write_ke_timestamp_bundle(&processes, &clock).map_err(kernel_error_status)?;
            let bytes = processes
                .read_shared_kernel_bytes(KE_TIMESTAMP_BUNDLE_ADDRESS, 8)
                .map_err(kernel_error_status)?;
            Ok(u64::from_be_bytes(
                bytes.try_into().map_err(|_| STATUS_INVALID_PARAMETER)?,
            ))
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeQueryInterruptTime".to_owned()),
            query_interrupt_time,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let initialize_timer: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 || arguments[1] > 1 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            let mut bindings = bindings.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
            if bindings.values().any(|binding| {
                binding.process_id == context.process_id && binding.address == address
            }) {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let manual_reset = arguments[1] == 0;
            let handle = objects
                .create_timer(manual_reset, None)
                .map_err(kernel_error_status)?;
            let header = initialized_dispatcher_header(
                address,
                if manual_reset {
                    GuestObjectType::TimerNotification as u8
                } else {
                    GuestObjectType::TimerSynchronization as u8
                },
                0,
            )
            .map_err(kernel_error_status)?;
            let mut guest_timer = GuestKTimer::default();
            guest_timer.set_dispatcher_header(header);
            let list_head = address
                .0
                .checked_add(0x18)
                .ok_or(STATUS_INVALID_PARAMETER)?;
            guest_timer.set_table_bucket_entry(GuestListEntry {
                forward: list_head,
                backward: list_head,
            });
            if processes
                .write_guest_bytes(context.process_id, address, &guest_timer.encode())
                .is_err()
            {
                let _ = objects.close(handle);
                return Err(STATUS_INVALID_PARAMETER);
            }
            bindings.insert(
                handle,
                GuestObjectBinding {
                    process_id: context.process_id,
                    address,
                    thread_id: None,
                },
            );
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeInitializeTimerEx".to_owned()),
            initialize_timer.clone(),
        )?;
        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let timer_clock = self.clock.clone();
        let set_timer: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 4 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            let due_time_pointer = GuestAddress(arguments[1] as u32);
            let due_after = nt_timeout_from_guest(
                &processes,
                &timer_clock,
                context.process_id,
                due_time_pointer.0,
            )?
            .ok_or(STATUS_INVALID_PARAMETER)?;
            let due_time_bytes = processes
                .read_guest_bytes(context.process_id, due_time_pointer, 8)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let guest_due_time = u64::from_be_bytes(
                due_time_bytes
                    .try_into()
                    .map_err(|_| STATUS_INVALID_PARAMETER)?,
            );
            let period_ms = timer_clock.scale_guest_millis(arguments[2] as u32);
            let period = (period_ms != 0).then(|| Duration::from_millis(period_ms as u64));
            let dpc_address = if arguments[3] == 0 {
                None
            } else {
                let dpc_address = GuestAddress(arguments[3] as u32);
                let bytes = processes
                    .read_guest_bytes(
                        context.process_id,
                        dpc_address,
                        crate::kernel_abi::GUEST_DPC_SIZE,
                    )
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                let dpc = GuestDpc::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
                if dpc.object_type != GuestObjectType::Dpc as u16 || dpc.routine == 0 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                Some(dpc_address.0)
            };
            let (handle, binding) =
                guest_object_binding_at(&bindings, context.process_id, address)?;
            let original_bytes = processes
                .read_guest_bytes(
                    binding.process_id,
                    binding.address,
                    crate::kernel_abi::GUEST_KTIMER_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut guest_timer =
                GuestKTimer::decode(&original_bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            guest_timer.set_due_time(guest_due_time);
            guest_timer.set_dpc(dpc_address.unwrap_or(0));
            guest_timer.set_period(period_ms);
            processes
                .write_guest_bytes(binding.process_id, binding.address, &guest_timer.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let was_armed = objects.timer_armed(handle).map_err(kernel_error_status)?;
            if let Err(error) = objects.arm_timer_with_dpc(
                handle,
                due_after,
                period,
                dpc_address,
                dpc_address.map(|_| address.0),
                dpc_address.map(|_| context.process_id),
            ) {
                let _ = processes.write_guest_bytes(
                    binding.process_id,
                    binding.address,
                    &original_bytes,
                );
                return Err(kernel_error_status(error));
            }
            let mut header = guest_timer
                .dispatcher_header()
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            header.signal_state = objects.signal_state(handle).map_err(kernel_error_status)?;
            guest_timer.set_dispatcher_header(header);
            processes
                .write_guest_bytes(binding.process_id, binding.address, &guest_timer.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(u64::from(was_armed))
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeSetTimerEx".to_owned()),
            set_timer.clone(),
        )?;
        let set_timer_legacy = set_timer;
        let set_timer_legacy: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 3 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            set_timer_legacy(context, &[arguments[0], arguments[1], 0, arguments[2]])
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeSetTimer".to_owned()),
            set_timer_legacy,
        )?;

        let objects = self.objects.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let cancel_timer: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = GuestAddress(*arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32);
            let (handle, binding) =
                guest_object_binding_at(&bindings, context.process_id, address)?;
            let original_bytes = processes
                .read_guest_bytes(
                    binding.process_id,
                    binding.address,
                    crate::kernel_abi::GUEST_KTIMER_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut guest_timer =
                GuestKTimer::decode(&original_bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            guest_timer.set_due_time(0);
            processes
                .write_guest_bytes(binding.process_id, binding.address, &guest_timer.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let was_armed = match objects.cancel_timer(handle) {
                Ok(value) => value,
                Err(error) => {
                    let _ = processes.write_guest_bytes(
                        binding.process_id,
                        binding.address,
                        &original_bytes,
                    );
                    return Err(kernel_error_status(error));
                }
            };
            let mut header = guest_timer
                .dispatcher_header()
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            header.signal_state = objects.signal_state(handle).map_err(kernel_error_status)?;
            guest_timer.set_dispatcher_header(header);
            processes
                .write_guest_bytes(binding.process_id, binding.address, &guest_timer.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(u64::from(was_armed))
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeCancelTimer".to_owned()),
            cancel_timer,
        )?;

        let processes = self.processes.clone();
        let clock = self.clock.clone();
        let query_system_time: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            if address == 0 {
                return Ok(0);
            }
            write_ke_timestamp_bundle(&processes, &clock).map_err(kernel_error_status)?;
            let bytes = processes
                .read_shared_kernel_bytes(GuestAddress(KE_TIMESTAMP_BUNDLE_ADDRESS.0 + 8), 8)
                .map_err(kernel_error_status)?;
            processes
                .write_guest_bytes(context.process_id, GuestAddress(address), &bytes)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeQuerySystemTime".to_owned()),
            query_system_time,
        )?;

        let process_type = self.process_type.clone();
        let get_process_type: ContextualKernelCall =
            Arc::new(
                move |_, _| Ok(*process_type.lock().map_err(|_| STATUS_NOT_SUPPORTED)? as u64),
            );
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeGetCurrentProcessType".to_owned()),
            get_process_type,
        )?;

        let process_type = self.process_type.clone();
        let set_process_type: ContextualKernelCall = Arc::new(move |_, arguments| {
            let value = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)?;
            if value > 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            *process_type.lock().map_err(|_| STATUS_NOT_SUPPORTED)? = value as u32;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeSetCurrentProcessType".to_owned()),
            set_process_type,
        )?;

        let allocator = self.tls_allocator.clone();
        let scheduler = self.scheduler.clone();
        let allocate_tls: ContextualKernelCall = Arc::new(move |context, _| {
            let slot = allocator
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .allocate();
            if slot == u32::MAX {
                return Ok(u32::MAX as u64);
            }
            match scheduler.set_tls_value(context.thread_id, slot, 0) {
                Ok(true) => Ok(slot as u64),
                Ok(false) => {
                    allocator
                        .lock()
                        .map_err(|_| STATUS_NOT_SUPPORTED)?
                        .release(slot);
                    Err(STATUS_INVALID_PARAMETER)
                }
                Err(error) => {
                    allocator
                        .lock()
                        .map_err(|_| STATUS_NOT_SUPPORTED)?
                        .release(slot);
                    Err(kernel_error_status(error))
                }
            }
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeTlsAlloc".to_owned()),
            allocate_tls,
        )?;

        let allocator = self.tls_allocator.clone();
        let scheduler = self.scheduler.clone();
        let free_tls: ContextualKernelCall = Arc::new(move |_, arguments| {
            let slot = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            if slot == u32::MAX {
                return Ok(0);
            }
            if slot >= KERNEL_TLS_SLOT_COUNT {
                return Ok(0);
            }
            allocator
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .release(slot);
            scheduler.clear_tls_value(slot);
            Ok(1)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeTlsFree".to_owned()),
            free_tls,
        )?;

        let scheduler = self.scheduler.clone();
        let get_tls: ContextualKernelCall = Arc::new(move |context, arguments| {
            let slot = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            Ok(scheduler.tls_value(context.thread_id, slot).unwrap_or(0) as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeTlsGetValue".to_owned()),
            get_tls,
        )?;

        let scheduler = self.scheduler.clone();
        let set_tls: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let slot = arguments[0] as u32;
            let value = arguments[1] as u32;
            scheduler
                .set_tls_value(context.thread_id, slot, value)
                .map(u64::from)
                .map_err(kernel_error_status)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeTlsSetValue".to_owned()),
            set_tls,
        )?;

        let processes = self.processes.clone();
        let irql_by_thread = self.irql_by_thread.clone();
        let kpcr_by_thread = self.kpcr_by_thread.clone();
        let raise_irql: ContextualKernelCall = Arc::new(move |context, arguments| {
            let new_irql = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)?;
            if new_irql > 31 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let current = update_guest_irql(
                &processes,
                &irql_by_thread,
                &kpcr_by_thread,
                context.thread_id,
                new_irql as u8,
                1,
            )?;
            Ok(current as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KfRaiseIrql".to_owned()),
            raise_irql,
        )?;

        let processes = self.processes.clone();
        let irql_by_thread = self.irql_by_thread.clone();
        let kpcr_by_thread = self.kpcr_by_thread.clone();
        let lower_irql: ContextualKernelCall = Arc::new(move |context, arguments| {
            let new_irql = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)?;
            if new_irql > 31 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            update_guest_irql(
                &processes,
                &irql_by_thread,
                &kpcr_by_thread,
                context.thread_id,
                new_irql as u8,
                -1,
            )?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KfLowerIrql".to_owned()),
            lower_irql,
        )?;

        let processes = self.processes.clone();
        let irql_by_thread = self.irql_by_thread.clone();
        let kpcr_by_thread = self.kpcr_by_thread.clone();
        let raise_to_dpc: ContextualKernelCall = Arc::new(move |context, _| {
            let current = update_guest_irql(
                &processes,
                &irql_by_thread,
                &kpcr_by_thread,
                context.thread_id,
                2,
                1,
            )?;
            Ok(current as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeRaiseIrqlToDpcLevel".to_owned()),
            raise_to_dpc,
        )?;

        let bindings = self.guest_objects.clone();
        let scheduler = self.scheduler.clone();
        let query_base_priority: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = GuestAddress(*arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32);
            let thread_id = bindings
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .values()
                .find(|binding| {
                    binding.process_id == context.process_id && binding.address == address
                })
                .and_then(|binding| binding.thread_id);
            Ok(thread_id
                .and_then(|id| scheduler.thread(id))
                .map(|thread| thread.priority as i32 as u32 as u64)
                .unwrap_or(0))
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeQueryBasePriorityThread".to_owned()),
            query_base_priority,
        )?;

        let bindings = self.guest_objects.clone();
        let scheduler = self.scheduler.clone();
        let processes = self.processes.clone();
        let set_base_priority: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            let priority =
                i8::try_from(arguments[1] as u32 as i32).map_err(|_| STATUS_INVALID_PARAMETER)?;
            let thread_id = bindings
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .values()
                .find(|binding| {
                    binding.process_id == context.process_id && binding.address == address
                })
                .and_then(|binding| binding.thread_id);
            let Some(thread_id) = thread_id else {
                return Ok(0);
            };
            preflight_guest_thread_state_for(&processes, &bindings, thread_id)
                .map_err(kernel_error_status)?;
            let previous = scheduler
                .set_priority(thread_id, priority)
                .map_err(kernel_error_status)?;
            sync_guest_thread_state_for(&processes, &scheduler, &bindings, thread_id)
                .map_err(kernel_error_status)?;
            let bytes = processes
                .read_guest_bytes(context.process_id, address, GUEST_KTHREAD_SIZE)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut guest_thread =
                GuestKThread::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            guest_thread.set_base_priority(priority as u8);
            guest_thread.set_base_priority_copy(priority as u8);
            processes
                .write_guest_bytes(context.process_id, address, &guest_thread.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(previous as i32 as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeSetBasePriorityThread".to_owned()),
            set_base_priority.clone(),
        )?;
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeSetPriorityThread".to_owned()),
            set_base_priority,
        )?;

        // RtlImageXexHeaderField(header, key): Canary's UserModule::GetOptHeader. Keys whose low
        // byte is 0 or 1 carry their value inline; an absent key yields 0. Keys that carry a
        // pointer into the header are not served (the header is not mapped into guest memory),
        // so they also yield 0 instead of an error code the title would take for a value.
        let title_headers = self.title_xex_headers.clone();
        let image_xex_header_field: KernelCall = Arc::new(move |arguments| {
            if arguments.first().copied().unwrap_or(0) as u32 == 0 {
                return Ok(0);
            }
            let key = arguments.get(1).copied().unwrap_or(0) as u32;
            if key & 0xFF > 1 {
                return Ok(0);
            }
            let headers = title_headers.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
            Ok(headers
                .iter()
                .find(|header| header.key == key)
                .map_or(0, |header| u64::from(header.value)))
        });
        self.exports.bind_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("RtlImageXexHeaderField".to_owned()),
            image_xex_header_field,
        )?;

        let bindings = self.guest_objects.clone();
        let processes = self.processes.clone();
        let set_disable_boost: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            let (_, binding) = guest_object_binding_at(&bindings, context.process_id, address)?;
            if binding.thread_id.is_none() {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let bytes = processes
                .read_guest_bytes(context.process_id, address, GUEST_KTHREAD_SIZE)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut guest_thread =
                GuestKThread::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            let previous = guest_thread.boost_disabled();
            guest_thread.set_boost_disabled(arguments[1] as u8);
            processes
                .write_guest_bytes(context.process_id, address, &guest_thread.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(previous as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeSetDisableBoostThread".to_owned()),
            set_disable_boost,
        )?;

        let bindings = self.guest_objects.clone();
        let processes = self.processes.clone();
        let enter_critical_region: ContextualKernelCall = Arc::new(move |context, _| {
            let address = bindings
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .values()
                .find(|binding| {
                    binding.process_id == context.process_id
                        && binding.thread_id == Some(context.thread_id)
                })
                .map(|binding| binding.address)
                .ok_or(STATUS_INVALID_HANDLE)?;
            let bytes = processes
                .read_guest_bytes(context.process_id, address, GUEST_KTHREAD_SIZE)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut guest_thread =
                GuestKThread::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            guest_thread.set_apc_disable_count(guest_thread.apc_disable_count().saturating_sub(1));
            processes
                .write_guest_bytes(context.process_id, address, &guest_thread.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeEnterCriticalRegion".to_owned()),
            enter_critical_region,
        )?;

        let bindings = self.guest_objects.clone();
        let processes = self.processes.clone();
        let leave_critical_region: ContextualKernelCall = Arc::new(move |context, _| {
            let address = bindings
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .values()
                .find(|binding| {
                    binding.process_id == context.process_id
                        && binding.thread_id == Some(context.thread_id)
                })
                .map(|binding| binding.address)
                .ok_or(STATUS_INVALID_HANDLE)?;
            let bytes = processes
                .read_guest_bytes(context.process_id, address, GUEST_KTHREAD_SIZE)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut guest_thread =
                GuestKThread::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            guest_thread.set_apc_disable_count(guest_thread.apc_disable_count().saturating_add(1));
            processes
                .write_guest_bytes(context.process_id, address, &guest_thread.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeLeaveCriticalRegion".to_owned()),
            leave_critical_region,
        )?;

        let bindings = self.guest_objects.clone();
        let scheduler = self.scheduler.clone();
        let processes = self.processes.clone();
        let set_affinity: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            let affinity_mask = arguments[1] as u32;
            if affinity_mask == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let thread_id = bindings
                .lock()
                .map_err(|_| STATUS_NOT_SUPPORTED)?
                .values()
                .find(|binding| {
                    binding.process_id == context.process_id && binding.address == address
                })
                .and_then(|binding| binding.thread_id);
            let Some(thread_id) = thread_id else {
                return Ok(STATUS_SUCCESS as u32 as u64);
            };
            let previous_affinity_pointer = arguments.get(2).copied().unwrap_or(0) as u32;
            let previous_active_cpu = scheduler.active_cpu(thread_id).unwrap_or(0);
            if previous_affinity_pointer != 0 {
                let pointer = GuestAddress(previous_affinity_pointer);
                let original = processes
                    .read_guest_bytes(context.process_id, pointer, 4)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
                processes
                    .write_guest_bytes(context.process_id, pointer, &original)
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            }
            preflight_guest_thread_state_for(&processes, &bindings, thread_id)
                .map_err(kernel_error_status)?;
            scheduler
                .set_affinity(thread_id, affinity_mask)
                .map_err(kernel_error_status)?;
            sync_guest_thread_state_for(&processes, &scheduler, &bindings, thread_id)
                .map_err(kernel_error_status)?;
            if previous_affinity_pointer != 0 {
                let previous_affinity = 1u32.checked_shl(previous_active_cpu as u32).unwrap_or(0);
                processes
                    .write_guest_bytes(
                        context.process_id,
                        GuestAddress(previous_affinity_pointer),
                        &previous_affinity.to_be_bytes(),
                    )
                    .map_err(|_| STATUS_INVALID_PARAMETER)?;
            }
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeSetAffinityThread".to_owned()),
            set_affinity,
        )?;

        let bindings = self.guest_objects.clone();
        let scheduler = self.scheduler.clone();
        let processes = self.processes.clone();
        let suspend_thread: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = GuestAddress(*arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32);
            let (_, binding) = guest_object_binding_at(&bindings, context.process_id, address)?;
            let thread_id = binding.thread_id.ok_or(STATUS_INVALID_PARAMETER)?;
            preflight_guest_thread_state_for(&processes, &bindings, thread_id)
                .map_err(kernel_error_status)?;
            let previous = scheduler
                .suspend_thread(thread_id)
                .map_err(kernel_error_status)?;
            sync_guest_thread_state_for(&processes, &scheduler, &bindings, thread_id)
                .map_err(kernel_error_status)?;
            Ok(previous as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeSuspendThread".to_owned()),
            suspend_thread,
        )?;

        let bindings = self.guest_objects.clone();
        let scheduler = self.scheduler.clone();
        let processes = self.processes.clone();
        let resume_thread: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = GuestAddress(*arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32);
            let (_, binding) = guest_object_binding_at(&bindings, context.process_id, address)?;
            let thread_id = binding.thread_id.ok_or(STATUS_INVALID_PARAMETER)?;
            preflight_guest_thread_state_for(&processes, &bindings, thread_id)
                .map_err(kernel_error_status)?;
            scheduler
                .resume_thread(thread_id)
                .map_err(kernel_error_status)?;
            sync_guest_thread_state_for(&processes, &scheduler, &bindings, thread_id)
                .map_err(kernel_error_status)?;
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeResumeThread".to_owned()),
            resume_thread,
        )?;

        let bindings = self.guest_objects.clone();
        let scheduler = self.scheduler.clone();
        let processes = self.processes.clone();
        let nt_suspend_thread: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle = arguments[0] as Handle;
            let output = GuestAddress(arguments[1] as u32);
            let target = bindings
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .get(&handle)
                .filter(|binding| binding.process_id == context.process_id)
                .and_then(|binding| binding.thread_id)
                .ok_or(STATUS_INVALID_HANDLE)?;
            preflight_guest_thread_state_for(&processes, &bindings, target)
                .map_err(kernel_error_status)?;
            let previous = scheduler
                .suspend_thread(target)
                .map_err(kernel_error_status)?;
            if let Err(status) =
                sync_guest_thread_state_for(&processes, &scheduler, &bindings, target)
            {
                let _ = scheduler.resume_thread(target);
                let _ = sync_guest_thread_state_for(&processes, &scheduler, &bindings, target);
                return Err(kernel_error_status(status));
            }
            if output.0 != 0
                && processes
                    .write_memory(context.process_id, output, previous as u32)
                    .is_err()
            {
                let _ = scheduler.resume_thread(target);
                let _ = sync_guest_thread_state_for(&processes, &scheduler, &bindings, target);
                return Err(STATUS_INVALID_PARAMETER);
            }
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtSuspendThread".to_owned()),
            nt_suspend_thread,
        )?;

        let bindings = self.guest_objects.clone();
        let scheduler = self.scheduler.clone();
        let processes = self.processes.clone();
        let nt_resume_thread: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 2 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let handle = arguments[0] as Handle;
            let output = GuestAddress(arguments[1] as u32);
            let target = bindings
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .get(&handle)
                .filter(|binding| binding.process_id == context.process_id)
                .and_then(|binding| binding.thread_id)
                .ok_or(STATUS_INVALID_HANDLE)?;
            preflight_guest_thread_state_for(&processes, &bindings, target)
                .map_err(kernel_error_status)?;
            let previous = scheduler
                .resume_thread(target)
                .map_err(kernel_error_status)?;
            if let Err(status) =
                sync_guest_thread_state_for(&processes, &scheduler, &bindings, target)
            {
                let _ = scheduler.suspend_thread(target);
                let _ = sync_guest_thread_state_for(&processes, &scheduler, &bindings, target);
                return Err(kernel_error_status(status));
            }
            if output.0 != 0
                && processes
                    .write_memory(context.process_id, output, previous as u32)
                    .is_err()
            {
                let _ = scheduler.suspend_thread(target);
                let _ = sync_guest_thread_state_for(&processes, &scheduler, &bindings, target);
                return Err(STATUS_INVALID_PARAMETER);
            }
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtResumeThread".to_owned()),
            nt_resume_thread,
        )?;

        let scheduler = self.scheduler.clone();
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let yield_execution: ContextualKernelCall = Arc::new(move |context, _| {
            if scheduler
                .thread(context.thread_id)
                .is_some_and(|thread| thread.state == GuestThreadState::Running)
            {
                scheduler
                    .yield_thread(context.thread_id)
                    .map_err(kernel_error_status)?;
                sync_guest_thread_state_for(&processes, &scheduler, &bindings, context.thread_id)
                    .map_err(kernel_error_status)?;
            }
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("NtYieldExecution".to_owned()),
            yield_execution,
        )?;

        let stall_execution: ContextualKernelCall = Arc::new(|_, arguments| {
            let microseconds = *arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32;
            let duration = Duration::from_micros(microseconds as u64);
            let start = Instant::now();
            while start.elapsed() < duration {
                std::hint::spin_loop();
            }
            Ok(0)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeStallExecutionProcessor".to_owned()),
            stall_execution,
        )?;

        let clock = self.clock.clone();
        let query_performance_frequency: ContextualKernelCall =
            Arc::new(move |_, _| Ok(clock.tick_frequency));
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeQueryPerformanceFrequency".to_owned()),
            query_performance_frequency,
        )?;

        // APC initialization stores the guest ABI image in guest memory. The
        // queue contains guest addresses only; it never calls guest code on a
        // host thread.
        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let initialize_apc: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 7 || arguments[5] > 1 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let apc_address = GuestAddress(arguments[0] as u32);
            let thread_address = GuestAddress(arguments[1] as u32);
            if apc_address.0 == 0 || thread_address.0 == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let (_, thread_binding) =
                guest_object_binding_at(&bindings, context.process_id, thread_address)?;
            if thread_binding.thread_id.is_none() {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let existing = processes
                .read_guest_bytes(
                    context.process_id,
                    apc_address,
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let list = apc_address
                .0
                .checked_add(8)
                .ok_or(STATUS_INVALID_PARAMETER)?;
            let apc = GuestApc {
                object_type: GuestObjectType::Apc as u16,
                processor_mode: arguments[5] as u8,
                thread: thread_address.0,
                list_entry: GuestListEntry {
                    forward: list,
                    backward: list,
                },
                kernel_routine: arguments[2] as u32,
                rundown_routine: arguments[3] as u32,
                normal_routine: arguments[4] as u32,
                normal_context: arguments[6] as u32,
                ..GuestApc::default()
            };
            // Validate the destination before committing the initialized image.
            processes
                .write_guest_bytes(context.process_id, apc_address, &existing)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            processes
                .write_guest_bytes(context.process_id, apc_address, &apc.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeInitializeApc".to_owned()),
            initialize_apc,
        )?;

        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let apc_objects = self.objects.clone();
        let scheduler = self.scheduler.clone();
        let insert_apc: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 4 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let apc_address = GuestAddress(arguments[0] as u32);
            if apc_address.0 == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let bytes = processes
                .read_guest_bytes(
                    context.process_id,
                    apc_address,
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let apc = GuestApc::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            if apc.object_type != GuestObjectType::Apc as u16 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            if apc.enqueued != 0 {
                return Ok(0);
            }
            let (_, thread_binding) =
                guest_object_binding_at(&bindings, context.process_id, GuestAddress(apc.thread))?;
            let thread_id = thread_binding.thread_id.ok_or(STATUS_INVALID_PARAMETER)?;
            let queued = KernelApc {
                apc_address: apc_address.0,
                thread_id,
                kernel_routine: apc.kernel_routine,
                rundown_routine: apc.rundown_routine,
                normal_routine: apc.normal_routine,
                normal_context: apc.normal_context,
                argument1: arguments[1] as u32,
                argument2: arguments[2] as u32,
                processor_mode: apc.processor_mode,
            };
            let mut updated = apc;
            updated.enqueued = 1;
            updated.argument1 = queued.argument1;
            updated.argument2 = queued.argument2;
            // Probe guest write access before queue insertion, then roll back
            // the queue if the final write unexpectedly fails.
            processes
                .write_guest_bytes(context.process_id, apc_address, &bytes)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if !scheduler.insert_apc(queued).map_err(kernel_error_status)? {
                return Ok(0);
            }
            if processes
                .write_guest_bytes(context.process_id, apc_address, &updated.encode())
                .is_err()
            {
                let _ = scheduler.remove_apc(thread_id, apc_address.0);
                return Err(STATUS_INVALID_PARAMETER);
            }
            apc_objects.notify_waiters();
            Ok(1)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeInsertQueueApc".to_owned()),
            insert_apc,
        )?;

        let processes = self.processes.clone();
        let bindings = self.guest_objects.clone();
        let scheduler = self.scheduler.clone();
        let remove_apc: ContextualKernelCall = Arc::new(move |context, arguments| {
            let apc_address =
                GuestAddress(*arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32);
            if apc_address.0 == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let bytes = processes
                .read_guest_bytes(
                    context.process_id,
                    apc_address,
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut apc = GuestApc::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            if apc.object_type != GuestObjectType::Apc as u16 || apc.enqueued == 0 {
                return Ok(0);
            }
            let (_, thread_binding) =
                guest_object_binding_at(&bindings, context.process_id, GuestAddress(apc.thread))?;
            let thread_id = thread_binding.thread_id.ok_or(STATUS_INVALID_PARAMETER)?;
            if !scheduler
                .remove_apc(thread_id, apc_address.0)
                .map_err(kernel_error_status)?
            {
                return Ok(0);
            }
            apc.enqueued = 0;
            let list = apc_address
                .0
                .checked_add(8)
                .ok_or(STATUS_INVALID_PARAMETER)?;
            apc.list_entry = GuestListEntry {
                forward: list,
                backward: list,
            };
            processes
                .write_guest_bytes(context.process_id, apc_address, &apc.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(1)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeRemoveQueueApc".to_owned()),
            remove_apc,
        )?;

        let processes = self.processes.clone();
        let initialize_dpc: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 3 || arguments[1] == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            if address.0 == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let existing = processes
                .read_guest_bytes(
                    context.process_id,
                    address,
                    crate::kernel_abi::GUEST_DPC_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let list = address.0.checked_add(4).ok_or(STATUS_INVALID_PARAMETER)?;
            let dpc = GuestDpc {
                object_type: GuestObjectType::Dpc as u16,
                list_entry: GuestListEntry {
                    forward: list,
                    backward: list,
                },
                routine: arguments[1] as u32,
                context: arguments[2] as u32,
                ..GuestDpc::default()
            };
            processes
                .write_guest_bytes(context.process_id, address, &existing)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            processes
                .write_guest_bytes(context.process_id, address, &dpc.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(STATUS_SUCCESS as u32 as u64)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeInitializeDpc".to_owned()),
            initialize_dpc,
        )?;

        let processes = self.processes.clone();
        let scheduler = self.scheduler.clone();
        let insert_dpc: ContextualKernelCall = Arc::new(move |context, arguments| {
            if arguments.len() < 3 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let address = GuestAddress(arguments[0] as u32);
            if address.0 == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let bytes = processes
                .read_guest_bytes(
                    context.process_id,
                    address,
                    crate::kernel_abi::GUEST_DPC_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut dpc = GuestDpc::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            if dpc.object_type != GuestObjectType::Dpc as u16 || dpc.routine == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let target_cpu = scheduler
                .active_cpu(context.thread_id)
                .unwrap_or(dpc.desired_cpu_number);
            if target_cpu >= XENON_HARDWARE_THREADS {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let queued = KernelDpc {
                dpc_address: address.0,
                target_cpu,
                importance: 0,
                routine: dpc.routine,
                context: dpc.context,
                argument1: arguments[1] as u32,
                argument2: arguments[2] as u32,
            };
            dpc.selected_cpu_number = target_cpu;
            dpc.argument1 = queued.argument1;
            dpc.argument2 = queued.argument2;
            processes
                .write_guest_bytes(context.process_id, address, &bytes)
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            if !scheduler.insert_dpc(queued).map_err(kernel_error_status)? {
                return Ok(0);
            }
            if processes
                .write_guest_bytes(context.process_id, address, &dpc.encode())
                .is_err()
            {
                let _ = scheduler.remove_dpc(address.0);
                return Err(STATUS_INVALID_PARAMETER);
            }
            Ok(1)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeInsertQueueDpc".to_owned()),
            insert_dpc,
        )?;

        let processes = self.processes.clone();
        let scheduler = self.scheduler.clone();
        let remove_dpc: ContextualKernelCall = Arc::new(move |context, arguments| {
            let address = GuestAddress(*arguments.first().ok_or(STATUS_INVALID_PARAMETER)? as u32);
            if address.0 == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let bytes = processes
                .read_guest_bytes(
                    context.process_id,
                    address,
                    crate::kernel_abi::GUEST_DPC_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut dpc = GuestDpc::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            if dpc.object_type != GuestObjectType::Dpc as u16 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            if !scheduler
                .remove_dpc(address.0)
                .map_err(kernel_error_status)?
            {
                return Ok(0);
            }
            dpc.selected_cpu_number = 0;
            let list = address.0.checked_add(4).ok_or(STATUS_INVALID_PARAMETER)?;
            dpc.list_entry = GuestListEntry {
                forward: list,
                backward: list,
            };
            processes
                .write_guest_bytes(context.process_id, address, &dpc.encode())
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(1)
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("KeRemoveQueueDpc".to_owned()),
            remove_dpc,
        )?;
        Ok(())
    }

    pub fn create_event(
        &self,
        process_id: u32,
        address: GuestAddress,
        manual_reset: bool,
        initial_state: bool,
    ) -> Result<Handle, KernelError> {
        let handle = self
            .objects
            .create_event(manual_reset, initial_state, None)?;
        let header = initialized_dispatcher_header(
            address,
            if manual_reset {
                GuestObjectType::EventNotification as u8
            } else {
                GuestObjectType::EventSynchronization as u8
            },
            i32::from(initial_state),
        )?;
        if let Err(error) = self
            .processes
            .write_dispatcher_header(process_id, address, header)
        {
            let _ = self.objects.close(handle);
            return Err(error);
        }
        self.guest_objects
            .lock()
            .expect("guest object bindings poisoned")
            .insert(
                handle,
                GuestObjectBinding {
                    process_id,
                    address,
                    thread_id: None,
                },
            );
        Ok(handle)
    }

    fn guest_object_binding(&self, handle: Handle) -> Result<GuestObjectBinding, KernelError> {
        self.guest_objects
            .lock()
            .expect("guest object bindings poisoned")
            .get(&handle)
            .copied()
            .ok_or(KernelError::InvalidHandle)
    }

    pub fn create_semaphore(
        &self,
        process_id: u32,
        address: GuestAddress,
        initial_count: u32,
        maximum_count: u32,
    ) -> Result<Handle, KernelError> {
        let handle = self
            .objects
            .create_semaphore(initial_count, maximum_count, None)?;
        let header = initialized_dispatcher_header(
            address,
            GuestObjectType::Semaphore as u8,
            initial_count as i32,
        )?;
        if let Err(error) = self
            .processes
            .write_dispatcher_header(process_id, address, header)
        {
            let _ = self.objects.close(handle);
            return Err(error);
        }
        self.guest_objects
            .lock()
            .expect("guest object bindings poisoned")
            .insert(
                handle,
                GuestObjectBinding {
                    process_id,
                    address,
                    thread_id: None,
                },
            );
        Ok(handle)
    }

    pub fn release_guest_semaphore(
        &self,
        handle: Handle,
        adjustment: u32,
    ) -> Result<u32, KernelError> {
        let binding = self.guest_object_binding(handle)?;
        let mut header = self
            .processes
            .read_dispatcher_header(binding.process_id, binding.address)?;
        self.processes
            .write_dispatcher_header(binding.process_id, binding.address, header)?;
        let previous = self.objects.release_semaphore(handle, adjustment)?;
        header.signal_state = self.objects.signal_state(handle)?;
        self.processes
            .write_dispatcher_header(binding.process_id, binding.address, header)?;
        Ok(previous)
    }

    pub fn create_mutant(
        &self,
        process_id: u32,
        address: GuestAddress,
        initial_owner: Option<ThreadId>,
    ) -> Result<Handle, KernelError> {
        let handle = self.objects.create_mutant(initial_owner, None)?;
        let header = initialized_dispatcher_header(
            address,
            GuestObjectType::Mutant as u8,
            i32::from(initial_owner.is_none()),
        )?;
        if let Err(error) = self
            .processes
            .write_dispatcher_header(process_id, address, header)
        {
            let _ = self.objects.close(handle);
            return Err(error);
        }
        self.guest_objects
            .lock()
            .expect("guest object bindings poisoned")
            .insert(
                handle,
                GuestObjectBinding {
                    process_id,
                    address,
                    thread_id: None,
                },
            );
        Ok(handle)
    }

    pub fn release_guest_mutant(
        &self,
        handle: Handle,
        thread_id: ThreadId,
    ) -> Result<bool, KernelError> {
        let binding = self.guest_object_binding(handle)?;
        let mut header = self
            .processes
            .read_dispatcher_header(binding.process_id, binding.address)?;
        self.processes
            .write_dispatcher_header(binding.process_id, binding.address, header)?;
        let released = self.objects.release_mutant(handle, thread_id)?;
        if released {
            header.signal_state = self.objects.signal_state(handle)?;
            self.processes
                .write_dispatcher_header(binding.process_id, binding.address, header)?;
        }
        Ok(released)
    }

    pub fn create_timer(
        &self,
        process_id: u32,
        address: GuestAddress,
        manual_reset: bool,
    ) -> Result<Handle, KernelError> {
        let handle = self.objects.create_timer(manual_reset, None)?;
        let header = initialized_dispatcher_header(
            address,
            if manual_reset {
                GuestObjectType::TimerNotification as u8
            } else {
                GuestObjectType::TimerSynchronization as u8
            },
            0,
        )?;
        if let Err(error) = self
            .processes
            .write_dispatcher_header(process_id, address, header)
        {
            let _ = self.objects.close(handle);
            return Err(error);
        }
        self.guest_objects
            .lock()
            .expect("guest object bindings poisoned")
            .insert(
                handle,
                GuestObjectBinding {
                    process_id,
                    address,
                    thread_id: None,
                },
            );
        Ok(handle)
    }

    pub fn arm_guest_timer(
        &self,
        handle: Handle,
        due_after: Duration,
        period: Option<Duration>,
    ) -> Result<(), KernelError> {
        let binding = self.guest_object_binding(handle)?;
        let mut header = self
            .processes
            .read_dispatcher_header(binding.process_id, binding.address)?;
        self.processes
            .write_dispatcher_header(binding.process_id, binding.address, header)?;
        self.objects.arm_timer(handle, due_after, period)?;
        header.signal_state = 0;
        self.processes
            .write_dispatcher_header(binding.process_id, binding.address, header)
    }

    pub fn close_guest_object(&self, handle: Handle) -> Result<(), KernelError> {
        self.objects.close(handle)?;
        self.guest_objects
            .lock()
            .expect("guest object bindings poisoned")
            .remove(&handle);
        Ok(())
    }

    pub fn set_guest_event(&self, handle: Handle) -> Result<bool, KernelError> {
        let binding = self.guest_object_binding(handle)?;
        let mut header = self
            .processes
            .read_dispatcher_header(binding.process_id, binding.address)?;
        self.processes
            .write_dispatcher_header(binding.process_id, binding.address, header)?;
        let previous = self.objects.set_event(handle)?;
        header.signal_state = 1;
        if let Err(error) =
            self.processes
                .write_dispatcher_header(binding.process_id, binding.address, header)
        {
            if !previous {
                let _ = self.objects.reset_event(handle);
            }
            return Err(error);
        }
        Ok(previous)
    }

    pub fn reset_guest_event(&self, handle: Handle) -> Result<bool, KernelError> {
        let binding = self.guest_object_binding(handle)?;
        let mut header = self
            .processes
            .read_dispatcher_header(binding.process_id, binding.address)?;
        self.processes
            .write_dispatcher_header(binding.process_id, binding.address, header)?;
        let previous = self.objects.reset_event(handle)?;
        header.signal_state = 0;
        if let Err(error) =
            self.processes
                .write_dispatcher_header(binding.process_id, binding.address, header)
        {
            if previous {
                let _ = self.objects.set_event(handle);
            }
            return Err(error);
        }
        Ok(previous)
    }

    pub fn wait_guest_object(
        &self,
        handle: Handle,
        thread_id: ThreadId,
        timeout: Option<Duration>,
    ) -> Result<WaitResult, KernelError> {
        self.wait_guest_objects(&[handle], thread_id, false, timeout)
    }

    /// Waits on guest-backed dispatcher objects and mirrors scheduler/KTHREAD state.
    pub fn wait_guest_objects(
        &self,
        handles: &[Handle],
        thread_id: ThreadId,
        wait_all: bool,
        timeout: Option<Duration>,
    ) -> Result<WaitResult, KernelError> {
        if handles.is_empty() || handles.len() > 64 {
            return Err(KernelError::InvalidParameter);
        }
        let bindings = handles
            .iter()
            .map(|handle| {
                self.guest_object_binding(*handle)
                    .map(|binding| (*handle, binding))
            })
            .collect::<Result<Vec<_>, _>>()?;
        for (_, binding) in &bindings {
            if self
                .processes
                .thread_owner(thread_id)
                .is_some_and(|owner| owner != binding.process_id)
            {
                return Err(KernelError::InvalidHandle);
            }
            let header = self
                .processes
                .read_dispatcher_header(binding.process_id, binding.address)?;
            self.processes
                .write_dispatcher_header(binding.process_id, binding.address, header)?;
        }

        let scheduled_thread = self.scheduler.thread(thread_id).is_some();
        if scheduled_thread {
            self.preflight_guest_thread_state(thread_id)?;
            self.scheduler.wait_thread(thread_id)?;
            self.sync_guest_thread_state(thread_id)?;
        }
        let wait_result = self
            .objects
            .wait_many(handles, thread_id, wait_all, timeout);
        if scheduled_thread {
            self.scheduler.wake_thread(thread_id)?;
            self.sync_guest_thread_state(thread_id)?;
        }
        let result = wait_result?;
        if matches!(result, WaitResult::Signaled(_)) {
            for (handle, binding) in bindings {
                let mut header = self
                    .processes
                    .read_dispatcher_header(binding.process_id, binding.address)?;
                header.signal_state = self.objects.signal_state(handle)?;
                self.processes.write_dispatcher_header(
                    binding.process_id,
                    binding.address,
                    header,
                )?;
            }
        }
        Ok(result)
    }

    pub fn create_process(
        &self,
        title_id: u32,
        image_base: u32,
        entry_point: u32,
    ) -> Result<u32, KernelError> {
        self.processes
            .create_process(title_id, image_base, entry_point)
    }

    /// Parses and boots an XEX2 directly through the process loader.
    pub fn load_xex_process_from_bytes(
        &self,
        title_id: u32,
        bytes: &[u8],
    ) -> Result<LoadedXexProcess, XexLoadError> {
        let loaded = load_xex2_image(bytes)?;
        self.load_xex_process(title_id, &loaded)
    }

    /// Loads a prepared XEX image into an isolated process and creates its
    /// initial guest thread, stack, KTHREAD and KPCR before making it runnable.
    pub fn load_xex_process(
        &self,
        title_id: u32,
        loaded: &XexLoadedImage,
    ) -> Result<LoadedXexProcess, XexLoadError> {
        let process_id = self
            .create_process(title_id, loaded.layout.load_base, loaded.layout.entry_point)
            .map_err(XexLoadError::Kernel)?;
        let imports = match self
            .processes
            .with_address_space_mut(process_id, |space| {
                loaded.map_and_resolve_into(space, &self.modules)
            })
            .map_err(XexLoadError::Kernel)?
        {
            Ok(imports) => imports,
            Err(error) => {
                let _ = self
                    .processes
                    .terminate_process(process_id, STATUS_INVALID_PARAMETER);
                return Err(error);
            }
        };

        *self
            .title_xex_headers
            .lock()
            .expect("title xex headers poisoned") = loaded.header.optional_headers.clone();
        // XEX optional header 0x00020200 is the title's default stack size.
        // Previous bootstrap forced 64 KiB for every title, causing genuine
        // homebrew startup to overflow at the bottom of the mapped stack.
        let requested_stack_size = loaded
            .header
            .optional_header_value(0x0002_0200)
            .unwrap_or(0x1_0000);
        let main_thread_stack_size = requested_stack_size
            .checked_add(0xFFF)
            .map(|size| size & !0xFFF)
            .filter(|size| *size >= 0x1000 && *size <= 0x0100_0000)
            .ok_or(XexLoadError::InvalidPageLayout)?
            .max(0x1_0000) as usize;
        let stack_base = match self.processes.allocate_memory(
            process_id,
            None,
            main_thread_stack_size,
            0x1000,
            MemoryPermissions::READ_WRITE,
        ) {
            Ok(address) => address,
            Err(error) => {
                let _ = self
                    .processes
                    .terminate_process(process_id, STATUS_NO_MEMORY);
                return Err(XexLoadError::Kernel(error));
            }
        };
        let thread_object_address = match self.processes.allocate_memory(
            process_id,
            None,
            GUEST_KTHREAD_SIZE,
            0x100,
            MemoryPermissions::READ_WRITE,
        ) {
            Ok(address) => address,
            Err(error) => {
                let _ = self.processes.unmap_memory(process_id, stack_base);
                let _ = self
                    .processes
                    .terminate_process(process_id, STATUS_NO_MEMORY);
                return Err(XexLoadError::Kernel(error));
            }
        };
        let thread_id = self.next_thread_id.fetch_add(1, Ordering::Relaxed).max(1);
        let thread = match GuestThread::new(
            thread_id,
            stack_base.0,
            main_thread_stack_size as u32,
            loaded.layout.entry_point,
            0,
            8,
            (1u32 << XENON_HARDWARE_THREADS) - 1,
        ) {
            Ok(thread) => thread,
            Err(error) => {
                let _ = self
                    .processes
                    .unmap_memory(process_id, thread_object_address);
                let _ = self.processes.unmap_memory(process_id, stack_base);
                let _ = self
                    .processes
                    .terminate_process(process_id, STATUS_INVALID_PARAMETER);
                return Err(XexLoadError::Kernel(error));
            }
        };
        let thread_handle = match self.create_thread_at(process_id, thread_object_address, thread) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = self
                    .processes
                    .unmap_memory(process_id, thread_object_address);
                let _ = self.processes.unmap_memory(process_id, stack_base);
                let _ = self
                    .processes
                    .terminate_process(process_id, STATUS_INVALID_PARAMETER);
                return Err(XexLoadError::Kernel(error));
            }
        };
        if let Err(error) =
            self.allocate_and_attach_thread_kpcr(process_id, thread_id, thread_object_address)
        {
            let _ = self.terminate_thread(thread_id, STATUS_INVALID_PARAMETER);
            let _ = self
                .processes
                .unmap_memory(process_id, thread_object_address);
            let _ = self.processes.unmap_memory(process_id, stack_base);
            let _ = self
                .processes
                .terminate_process(process_id, STATUS_INVALID_PARAMETER);
            return Err(XexLoadError::Kernel(error));
        }
        if let Err(error) = self.scheduler.make_ready(thread_id) {
            let _ = self.terminate_thread(thread_id, STATUS_INVALID_PARAMETER);
            let _ = self
                .processes
                .unmap_memory(process_id, thread_object_address);
            let _ = self.processes.unmap_memory(process_id, stack_base);
            let _ = self
                .processes
                .terminate_process(process_id, STATUS_INVALID_PARAMETER);
            return Err(XexLoadError::Kernel(error));
        }
        if let Err(error) = self.processes.start_process(process_id) {
            let _ = self.terminate_thread(thread_id, STATUS_INVALID_PARAMETER);
            let _ = self
                .processes
                .unmap_memory(process_id, thread_object_address);
            let _ = self.processes.unmap_memory(process_id, stack_base);
            let _ = self
                .processes
                .terminate_process(process_id, STATUS_INVALID_PARAMETER);
            return Err(XexLoadError::Kernel(error));
        }

        Ok(LoadedXexProcess {
            process_id,
            main_thread_id: thread_id,
            main_thread_handle: thread_handle,
            imports,
        })
    }

    pub fn create_thread(&self, process_id: u32, thread: GuestThread) -> Result<(), KernelError> {
        if self
            .pending_process_terminations
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .contains_key(&process_id)
        {
            return Err(KernelError::InvalidParameter);
        }
        let thread_id = thread.id;
        self.processes.attach_thread(process_id, thread_id)?;
        if let Err(error) = self.scheduler.register_thread(thread) {
            let _ = self.processes.detach_thread(process_id, thread_id);
            return Err(error);
        }
        Ok(())
    }

    pub fn create_thread_at(
        &self,
        process_id: u32,
        address: GuestAddress,
        thread: GuestThread,
    ) -> Result<Handle, KernelError> {
        let thread_id = thread.id;
        let mut guest_thread = GuestKThread::default();
        guest_thread.set_dispatcher_header(initialized_dispatcher_header(
            address,
            GuestObjectType::Thread as u8,
            0,
        )?);
        guest_thread.set_stack_base(
            thread
                .stack_base
                .checked_add(thread.stack_size)
                .ok_or(KernelError::InvalidParameter)?,
        );
        guest_thread.set_stack_limit(thread.stack_base);
        guest_thread.set_thread_state(GuestKThreadState::Initialized);
        guest_thread.set_priority(thread.priority as u8);
        guest_thread.set_base_priority(thread.priority as u8);
        guest_thread.set_base_priority_copy(thread.priority as u8);
        guest_thread.set_max_dynamic_priority(17);
        guest_thread.set_thread_id(thread.id);
        guest_thread.set_start_address(thread.start_address);
        let handle = self.objects.create_thread_object(false, None)?;
        if let Err(error) =
            self.processes
                .write_guest_bytes(process_id, address, &guest_thread.encode())
        {
            let _ = self.objects.close(handle);
            return Err(error);
        }
        if let Err(error) = self.create_thread(process_id, thread) {
            let _ = self.objects.close(handle);
            let _ = self.processes.write_guest_bytes(
                process_id,
                address,
                &GuestKThread::default().encode(),
            );
            return Err(error);
        }
        self.guest_objects
            .lock()
            .expect("guest object bindings poisoned")
            .insert(
                handle,
                GuestObjectBinding {
                    process_id,
                    address,
                    thread_id: Some(thread_id),
                },
            );
        Ok(handle)
    }

    pub fn terminate_guest_thread(
        &self,
        handle: Handle,
        status: NtStatus,
    ) -> Result<(), KernelError> {
        let binding = self.guest_object_binding(handle)?;
        let thread_id = binding.thread_id.ok_or(KernelError::ObjectTypeMismatch)?;
        let bytes = self.processes.read_guest_bytes(
            binding.process_id,
            binding.address,
            GUEST_KTHREAD_SIZE,
        )?;
        let mut guest_thread = GuestKThread::decode(&bytes)?;
        self.processes
            .write_guest_bytes(binding.process_id, binding.address, &bytes)?;
        self.terminate_thread(thread_id, status)?;
        if self
            .scheduler
            .thread(thread_id)
            .is_some_and(|thread| thread.state != GuestThreadState::Terminated)
        {
            return Ok(());
        }
        self.objects.terminate_thread_object(handle)?;
        guest_thread.set_thread_state(GuestKThreadState::Terminated);
        guest_thread.set_exit_status(status);
        let mut header = guest_thread.dispatcher_header()?;
        header.signal_state = 1;
        guest_thread.set_dispatcher_header(header);
        self.processes.write_guest_bytes(
            binding.process_id,
            binding.address,
            &guest_thread.encode(),
        )
    }

    fn preflight_guest_thread_state(&self, thread_id: ThreadId) -> Result<(), KernelError> {
        let binding = self
            .guest_objects
            .lock()
            .expect("guest object bindings poisoned")
            .values()
            .find(|binding| binding.thread_id == Some(thread_id))
            .copied();
        if let Some(binding) = binding {
            let bytes = self.processes.read_guest_bytes(
                binding.process_id,
                binding.address,
                GUEST_KTHREAD_SIZE,
            )?;
            self.processes
                .write_guest_bytes(binding.process_id, binding.address, &bytes)?;
        }
        Ok(())
    }

    fn clear_thread_from_kpcr(
        &self,
        process_id: u32,
        thread_address: GuestAddress,
        kpcr_address: GuestAddress,
    ) -> Result<(), KernelError> {
        let bytes = self.processes.read_guest_bytes(
            process_id,
            kpcr_address,
            crate::kernel_abi::GUEST_KPCR_SIZE,
        )?;
        let mut kpcr = GuestKpcr::decode(&bytes)?;
        if kpcr.current_thread() != thread_address.0 {
            return Ok(());
        }
        kpcr.set_current_thread(0);
        kpcr.set_current_irql(0);
        kpcr.set_dpc_active(0);
        let prcb_address = kpcr.prcb_pointer();
        let prcb_bytes = self.processes.read_guest_bytes(
            process_id,
            GuestAddress(prcb_address),
            crate::kernel_abi::GUEST_KPRCB_SIZE,
        )?;
        let mut prcb = crate::kernel_abi::GuestKprcb::decode(&prcb_bytes)?;
        prcb.set_current_thread(0);
        prcb.set_dpc_active(0);
        self.processes
            .write_guest_bytes(process_id, kpcr_address, &kpcr.encode())?;
        self.processes
            .write_guest_bytes(process_id, GuestAddress(prcb_address), &prcb.encode())?;
        Ok(())
    }

    fn sync_guest_kpcr_state(
        &self,
        thread_id: ThreadId,
        hardware_thread: u8,
    ) -> Result<(), KernelError> {
        if hardware_thread >= XENON_HARDWARE_THREADS {
            return Err(KernelError::InvalidParameter);
        }
        let process_id = self
            .processes
            .thread_owner(thread_id)
            .ok_or(KernelError::InvalidParameter)?;
        let thread_address = self
            .guest_objects
            .lock()
            .expect("guest object bindings poisoned")
            .values()
            .find(|binding| {
                binding.process_id == process_id && binding.thread_id == Some(thread_id)
            })
            .map(|binding| binding.address);
        let Some(thread_address) = thread_address else {
            return Ok(());
        };
        let previous_kpcr = self
            .kpcr_by_thread
            .lock()
            .expect("guest KPCR table poisoned")
            .get(&thread_id)
            .copied();
        let processor_kpcr = self
            .kpcr_by_processor
            .lock()
            .expect("guest processor KPCR table poisoned")
            .get(&hardware_thread)
            .copied();
        if let Some(previous_kpcr) =
            previous_kpcr.filter(|address| Some(*address) != processor_kpcr)
        {
            self.clear_thread_from_kpcr(process_id, thread_address, previous_kpcr)?;
        }
        if let Some(kpcr_address) = processor_kpcr {
            self.attach_thread_kpcr(process_id, thread_id, thread_address, kpcr_address)?;
        } else {
            self.allocate_and_attach_thread_kpcr(process_id, thread_id, thread_address)?;
        }
        Ok(())
    }

    fn sync_guest_thread_state(&self, thread_id: ThreadId) -> Result<(), KernelError> {
        let thread = self
            .scheduler
            .thread(thread_id)
            .ok_or(KernelError::InvalidParameter)?;
        let binding = self
            .guest_objects
            .lock()
            .expect("guest object bindings poisoned")
            .values()
            .find(|binding| binding.thread_id == Some(thread_id))
            .copied();
        let Some(binding) = binding else {
            return Ok(());
        };
        let bytes = self.processes.read_guest_bytes(
            binding.process_id,
            binding.address,
            GUEST_KTHREAD_SIZE,
        )?;
        let mut guest_thread = GuestKThread::decode(&bytes)?;
        guest_thread.set_priority(thread.priority as u8);
        guest_thread.set_current_cpu(thread.active_cpu);
        match thread.state {
            GuestThreadState::Initialized => {
                guest_thread.set_thread_state(GuestKThreadState::Initialized);
                guest_thread.set_suspend_count(0);
            }
            GuestThreadState::Ready => {
                guest_thread.set_thread_state(GuestKThreadState::Ready);
                guest_thread.set_suspend_count(0);
            }
            GuestThreadState::Running => {
                guest_thread.set_thread_state(GuestKThreadState::Running);
                guest_thread.set_suspend_count(0);
            }
            GuestThreadState::Waiting => {
                guest_thread.set_thread_state(GuestKThreadState::Waiting);
                guest_thread.set_suspend_count(0);
            }
            GuestThreadState::Suspended => {
                guest_thread.set_thread_state(GuestKThreadState::Waiting);
                guest_thread.set_suspend_count(1);
            }
            GuestThreadState::Terminated => {
                guest_thread.set_thread_state(GuestKThreadState::Terminated);
                guest_thread.set_suspend_count(0);
                if let Some(status) = thread.exit_status {
                    guest_thread.set_exit_status(status);
                }
            }
        }
        self.processes.write_guest_bytes(
            binding.process_id,
            binding.address,
            &guest_thread.encode(),
        )
    }

    pub fn make_thread_ready(&self, thread_id: ThreadId) -> Result<(), KernelError> {
        self.scheduler.make_ready(thread_id)?;
        self.sync_guest_thread_state(thread_id)
    }

    pub fn schedule_next(&self, hardware_thread: u8) -> Result<Option<ThreadId>, KernelError> {
        let next = self.scheduler.schedule_next(hardware_thread)?;
        if let Some(thread_id) = next {
            self.sync_guest_thread_state(thread_id)?;
            self.sync_guest_kpcr_state(thread_id, hardware_thread)?;
        }
        Ok(next)
    }

    pub fn schedule_next_context(
        &self,
        hardware_thread: u8,
    ) -> Result<Option<(ThreadId, PpcState)>, KernelError> {
        self.schedule_next(hardware_thread)?
            .map(|thread_id| {
                self.scheduler
                    .load_context(thread_id)
                    .map(|context| (thread_id, context))
            })
            .transpose()
    }

    pub fn yield_current_context(
        &self,
        hardware_thread: u8,
        thread_id: ThreadId,
        context: PpcState,
    ) -> Result<Option<(ThreadId, PpcState)>, KernelError> {
        self.scheduler.save_context(thread_id, context)?;
        self.scheduler.yield_thread(thread_id)?;
        self.sync_guest_thread_state(thread_id)?;
        self.sync_guest_kpcr_state(thread_id, hardware_thread)?;
        self.schedule_next_context(hardware_thread)
    }

    pub fn preempt_current_context(
        &self,
        hardware_thread: u8,
        thread_id: ThreadId,
        context: PpcState,
    ) -> Result<Option<(ThreadId, PpcState)>, KernelError> {
        self.scheduler.save_context(thread_id, context)?;
        self.preempt(hardware_thread)?
            .map(|next_id| {
                self.scheduler
                    .load_context(next_id)
                    .map(|next_context| (next_id, next_context))
            })
            .transpose()
    }

    pub fn preempt(&self, hardware_thread: u8) -> Result<Option<ThreadId>, KernelError> {
        let previous = self.scheduler.running_thread(hardware_thread)?;
        let next = self.scheduler.preempt(hardware_thread)?;
        if let Some(thread_id) = previous {
            self.sync_guest_thread_state(thread_id)?;
        }
        if let Some(thread_id) = next {
            self.sync_guest_thread_state(thread_id)?;
            self.sync_guest_kpcr_state(thread_id, hardware_thread)?;
        }
        Ok(next)
    }

    pub fn yield_thread(&self, thread_id: ThreadId) -> Result<(), KernelError> {
        let hardware_thread = self
            .scheduler
            .thread(thread_id)
            .ok_or(KernelError::InvalidParameter)?
            .active_cpu;
        self.scheduler.yield_thread(thread_id)?;
        self.sync_guest_thread_state(thread_id)?;
        self.sync_guest_kpcr_state(thread_id, hardware_thread)
    }

    pub fn suspend_thread(&self, thread_id: ThreadId) -> Result<u8, KernelError> {
        let hardware_thread = self
            .scheduler
            .thread(thread_id)
            .ok_or(KernelError::InvalidParameter)?
            .active_cpu;
        let previous = self.scheduler.suspend_thread(thread_id)?;
        self.sync_guest_thread_state(thread_id)?;
        self.sync_guest_kpcr_state(thread_id, hardware_thread)?;
        Ok(previous)
    }

    pub fn resume_thread(&self, thread_id: ThreadId) -> Result<u8, KernelError> {
        let hardware_thread = self
            .scheduler
            .thread(thread_id)
            .ok_or(KernelError::InvalidParameter)?
            .active_cpu;
        let previous = self.scheduler.resume_thread(thread_id)?;
        self.sync_guest_thread_state(thread_id)?;
        self.sync_guest_kpcr_state(thread_id, hardware_thread)?;
        Ok(previous)
    }

    pub fn set_thread_priority(
        &self,
        thread_id: ThreadId,
        priority: i8,
    ) -> Result<i8, KernelError> {
        let previous = self.scheduler.set_priority(thread_id, priority)?;
        self.sync_guest_thread_state(thread_id)?;
        Ok(previous)
    }

    pub fn set_thread_affinity(
        &self,
        thread_id: ThreadId,
        affinity_mask: u32,
    ) -> Result<u32, KernelError> {
        let previous = self.scheduler.set_affinity(thread_id, affinity_mask)?;
        self.sync_guest_thread_state(thread_id)?;
        Ok(previous)
    }

    pub fn terminate_thread(
        &self,
        thread_id: ThreadId,
        status: NtStatus,
    ) -> Result<(), KernelError> {
        let pending = self
            .pending_terminations
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .get(&thread_id)
            .is_some_and(|termination| {
                termination.active_rundown || !termination.rundown_apcs.is_empty()
            });
        let callback_active = self.has_active_callback(thread_id);
        let queued_rundown = self
            .scheduler
            .queued_apcs(thread_id)?
            .iter()
            .any(|apc| apc.rundown_routine != 0);

        if pending || callback_active || queued_rundown {
            if !self
                .pending_terminations
                .lock()
                .map_err(|_| KernelError::InvalidParameter)?
                .contains_key(&thread_id)
            {
                self.begin_guest_thread_termination(thread_id, status)
                    .map_err(|_| KernelError::InvalidParameter)?;
            }
            self.scheduler.make_runnable_for_termination(thread_id)?;
            self.sync_guest_thread_state(thread_id)?;
            return Ok(());
        }

        let process_id = self.processes.thread_owner(thread_id);
        let kpcr_address = self
            .kpcr_by_thread
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .get(&thread_id)
            .copied();
        let thread_address = self
            .guest_objects
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .values()
            .find(|binding| binding.thread_id == Some(thread_id))
            .map(|binding| binding.address);
        if let (Some(process_id), Some(thread_address), Some(kpcr_address)) =
            (process_id, thread_address, kpcr_address)
        {
            self.clear_thread_from_kpcr(process_id, thread_address, kpcr_address)?;
        }
        terminate_guest_thread_for_runtime(
            &self.objects,
            &self.processes,
            &self.scheduler,
            &self.guest_objects,
            thread_id,
            status,
        )?;
        self.objects.notify_waiters();
        self.callback_frames
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .remove(&thread_id);
        self.irql_by_thread
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .remove(&thread_id);
        self.kpcr_by_thread
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .remove(&thread_id);
        if let Some(process_id) = process_id {
            self.finish_pending_process_termination(process_id)?;
        }
        Ok(())
    }

    fn finish_pending_process_termination(&self, process_id: u32) -> Result<(), KernelError> {
        let status = self
            .pending_process_terminations
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .get(&process_id)
            .copied();
        let Some(status) = status else {
            return Ok(());
        };
        let process = self
            .processes
            .process(process_id)
            .ok_or(KernelError::InvalidParameter)?;
        if process.threads.is_empty() {
            self.processes.terminate_process(process_id, status)?;
            self.gpu.clear_interrupt_callback_for_process(process_id);
            self.pending_graphics_interrupts
                .lock()
                .map_err(|_| KernelError::InvalidParameter)?
                .retain(|event| event.process_id != process_id);
            self.pending_process_terminations
                .lock()
                .map_err(|_| KernelError::InvalidParameter)?
                .remove(&process_id);
        }
        Ok(())
    }

    pub fn terminate_process(&self, process_id: u32, status: NtStatus) -> Result<(), KernelError> {
        let process = self
            .processes
            .process(process_id)
            .ok_or(KernelError::InvalidParameter)?;
        // Validate the complete scheduler/process ownership set before asking
        // any thread to enter asynchronous termination.
        for thread_id in &process.threads {
            if self.scheduler.thread(*thread_id).is_none()
                || self.processes.thread_owner(*thread_id) != Some(process_id)
            {
                return Err(KernelError::InvalidParameter);
            }
            self.preflight_guest_thread_state(*thread_id)?;
            let thread_address = self
                .guest_objects
                .lock()
                .map_err(|_| KernelError::InvalidParameter)?
                .values()
                .find(|binding| {
                    binding.process_id == process_id && binding.thread_id == Some(*thread_id)
                })
                .map(|binding| binding.address.0);
            for apc in self.scheduler.queued_apcs(*thread_id)? {
                let bytes = self.processes.read_guest_bytes(
                    process_id,
                    GuestAddress(apc.apc_address),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )?;
                let guest_apc = GuestApc::decode(&bytes)?;
                if guest_apc.object_type != GuestObjectType::Apc as u16
                    || guest_apc.enqueued == 0
                    || thread_address.is_some_and(|address| guest_apc.thread != address)
                {
                    return Err(KernelError::InvalidParameter);
                }
            }
        }

        {
            let mut pending = self
                .pending_process_terminations
                .lock()
                .map_err(|_| KernelError::InvalidParameter)?;
            if let Some(existing_status) = pending.get(&process_id) {
                if *existing_status != status {
                    return Err(KernelError::InvalidParameter);
                }
            } else {
                pending.insert(process_id, status);
            }
        }

        for thread_id in process.threads {
            self.terminate_thread(thread_id, status)?;
        }
        self.finish_pending_process_termination(process_id)?;
        Ok(())
    }

    pub fn bind_export(
        &self,
        module_name: &str,
        symbol: &KernelImportSymbol,
        call: KernelCall,
    ) -> Result<KernelExportDescriptor, KernelError> {
        self.exports
            .bind_export(&self.modules, module_name, symbol, call)
    }

    pub fn dispatch_syscall(&self, syscall_id: u32, arguments: &[u64]) -> Result<u64, NtStatus> {
        self.exports.dispatch_syscall(syscall_id, arguments)
    }

    /// Dispatches a guest PPC syscall using the Xenon register argument window.
    ///
    /// Arguments are read from r3-r10 and the 32-bit NTSTATUS/result is returned
    /// in r3. Stack-passed arguments are not yet decoded by this bridge.
    pub fn dispatch_ppc_syscall(&self, context: &mut PpcState, syscall_id: u32) {
        let arguments = &context.gpr[3..11];
        context.gpr[3] = match self.dispatch_syscall(syscall_id, arguments) {
            Ok(value) => value,
            Err(status) => status as u32 as u64,
        };
    }

    /// Dispatches a guest syscall using the owning process/thread context.
    pub fn dispatch_ppc_syscall_for_thread(
        &self,
        context: &mut PpcState,
        thread_id: ThreadId,
        syscall_id: u32,
    ) {
        let result = self
            .processes
            .thread_owner(thread_id)
            .ok_or(STATUS_INVALID_HANDLE)
            .and_then(|process_id| {
                let mut arguments = context.gpr[3..11].to_vec();
                let is_vd_swap = self
                    .modules
                    .resolve(
                        "xboxkrnl.exe",
                        &KernelImportSymbol::Name("VdSwap".to_owned()),
                    )
                    .is_ok_and(|export| export.syscall_id == syscall_id);
                let is_content_create_ex = self
                    .modules
                    .resolve(
                        "xam.xex",
                        &KernelImportSymbol::Name("XamContentCreateEx".to_owned()),
                    )
                    .is_ok_and(|export| export.syscall_id == syscall_id);
                if is_content_create_ex {
                    // The ninth argument (the XAM_OVERLAPPED*) is the first stack slot.
                    let stack_address = (context.gpr[1] as u32)
                        .checked_add(0x54)
                        .ok_or(STATUS_INVALID_PARAMETER)?;
                    let word = self
                        .processes
                        .read_guest_bytes(process_id, GuestAddress(stack_address), 4)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    arguments.push(u64::from(u32::from_be_bytes(
                        word.try_into().expect("four-byte stack argument"),
                    )));
                }
                if is_vd_swap {
                    // VdSwap has ten 32-bit pointer arguments. Xenon PPC puts
                    // arguments 9 and 10 in 8-byte stack slots at r1 + 0x54.
                    let stack_address = (context.gpr[1] as u32)
                        .checked_add(0x54)
                        .ok_or(STATUS_INVALID_PARAMETER)?;
                    let stack_arguments = self
                        .processes
                        .read_guest_bytes(process_id, GuestAddress(stack_address), 16)
                        .map_err(|_| STATUS_INVALID_PARAMETER)?;
                    arguments.push(u64::from(u32::from_be_bytes(
                        stack_arguments[0..4]
                            .try_into()
                            .expect("four-byte stack argument"),
                    )));
                    arguments.push(u64::from(u32::from_be_bytes(
                        stack_arguments[8..12]
                            .try_into()
                            .expect("four-byte stack argument"),
                    )));
                }
                self.exports.dispatch_syscall_with_context(
                    KernelCallContext {
                        process_id,
                        thread_id,
                    },
                    syscall_id,
                    &arguments,
                )
            });
        context.gpr[3] = match result {
            Ok(value) => value,
            Err(status) => status as u32 as u64,
        };
        if self.scheduler.thread(thread_id).is_some() {
            let _ = self.scheduler.save_context(thread_id, context.clone());
        }
    }

    /// Completes a surfaced PPC system-call trap after the host resolves its syscall ID.
    /// LEV=0 resumes at the following instruction; LEV=2 returns through LR.
    pub fn complete_ppc_trap(
        &self,
        context: &mut PpcState,
        instruction_pc: u32,
        level: u8,
        syscall_id: u32,
    ) -> Result<(), NtStatus> {
        let return_pc = match level {
            0 => instruction_pc.wrapping_add(4),
            2 => context.lr as u32 & !3,
            _ => return Err(STATUS_NOT_SUPPORTED),
        };
        self.dispatch_ppc_syscall(context, syscall_id);
        context.pc = return_pc;
        Ok(())
    }

    /// Completes a PPC trap using typed register/stack arguments from the
    /// owning process memory. The caller supplies the resolved export signature.
    #[allow(clippy::too_many_arguments)]
    pub fn complete_ppc_trap_for_thread_with_memory<M: GuestMemoryAccess>(
        &self,
        context: &mut PpcState,
        memory: &M,
        thread_id: ThreadId,
        instruction_pc: u32,
        level: u8,
        syscall_id: u32,
        argument_widths: &[PpcArgumentWidth],
    ) -> Result<(), NtStatus> {
        let return_pc = match level {
            0 => instruction_pc.wrapping_add(4),
            2 => context.lr as u32 & !3,
            _ => return Err(STATUS_NOT_SUPPORTED),
        };
        let process_id = self
            .processes
            .thread_owner(thread_id)
            .ok_or(STATUS_INVALID_HANDLE)?;
        let arguments = collect_ppc_call_arguments(context, memory, argument_widths)
            .map_err(|_| STATUS_INVALID_PARAMETER)?;
        let is_terminate_thread = self
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("ExTerminateThread".to_owned()),
            )
            .is_ok_and(|export| export.syscall_id == syscall_id);
        if is_terminate_thread {
            let status = arguments.first().copied().unwrap_or(0) as u32 as i32;
            self.begin_guest_thread_termination(thread_id, status)?;
            context.gpr[3] = 0;
        } else {
            let result = self.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id,
                },
                syscall_id,
                &arguments,
            );
            context.gpr[3] = match result {
                Ok(value) => value,
                Err(status) => status as u32 as u64,
            };
        }
        context.pc = return_pc;
        if self.scheduler.thread(thread_id).is_some() {
            self.scheduler
                .save_context(thread_id, context.clone())
                .map_err(kernel_error_status)?;
        }
        Ok(())
    }

    pub fn complete_ppc_trap_for_thread(
        &self,
        context: &mut PpcState,
        thread_id: ThreadId,
        instruction_pc: u32,
        level: u8,
        syscall_id: u32,
    ) -> Result<(), NtStatus> {
        let return_pc = match level {
            0 => instruction_pc.wrapping_add(4),
            2 => context.lr as u32 & !3,
            _ => return Err(STATUS_NOT_SUPPORTED),
        };
        let terminate_id = self
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("ExTerminateThread".to_owned()),
            )
            .ok()
            .filter(|export| export.syscall_id == syscall_id)
            .map(|_| syscall_id);
        if terminate_id.is_some() {
            self.begin_guest_thread_termination(thread_id, context.gpr[3] as u32 as i32)?;
            context.gpr[3] = 0;
        } else if self
            .modules
            .resolve(
                "xam.xex",
                &KernelImportSymbol::Name("XamLoaderTerminateTitle".to_owned()),
            )
            .is_ok_and(|export| export.syscall_id == syscall_id)
        {
            // Canary terminates the whole title here and never returns from
            // XamLoaderTerminateTitle. Preserve the current PC rather than
            // following LR, and honor APC rundown before process teardown.
            let process_id = self
                .processes
                .thread_owner(thread_id)
                .ok_or(STATUS_INVALID_HANDLE)?;
            self.terminate_process(process_id, STATUS_SUCCESS)
                .map_err(kernel_error_status)?;
            return Ok(());
        } else {
            self.dispatch_ppc_syscall_for_thread(context, thread_id, syscall_id);
        }
        context.pc = return_pc;
        if self.scheduler.thread(thread_id).is_some() {
            self.scheduler
                .save_context(thread_id, context.clone())
                .map_err(kernel_error_status)?;
        }
        Ok(())
    }

    /// Returns the emulated IRQL currently associated with a guest thread.
    pub fn current_irql(&self, thread_id: ThreadId) -> u8 {
        self.irql_by_thread
            .lock()
            .expect("guest IRQL table poisoned")
            .get(&thread_id)
            .copied()
            .unwrap_or(0)
    }

    fn sync_guest_kpcr_cpu(
        &self,
        thread_id: ThreadId,
        hardware_thread: u8,
    ) -> Result<(), KernelError> {
        let Some(address) = self
            .kpcr_by_thread
            .lock()
            .expect("guest KPCR table poisoned")
            .get(&thread_id)
            .copied()
        else {
            return Ok(());
        };
        let process_id = self
            .processes
            .thread_owner(thread_id)
            .ok_or(KernelError::InvalidParameter)?;
        let bytes = self.processes.read_guest_bytes(
            process_id,
            address,
            crate::kernel_abi::GUEST_KPCR_SIZE,
        )?;
        let mut kpcr = GuestKpcr::decode(&bytes)?;
        kpcr.set_current_cpu(hardware_thread);
        self.processes
            .write_guest_bytes(process_id, address, &kpcr.encode())?;
        Ok(())
    }

    /// Attaches a guest KPCR to a thread and initializes the thread/PRCB,
    /// processor-number and IRQL links in the guest-visible structure.
    pub fn attach_thread_kpcr(
        &self,
        process_id: u32,
        thread_id: ThreadId,
        thread_address: GuestAddress,
        kpcr_address: GuestAddress,
    ) -> Result<(), KernelError> {
        if self.processes.thread_owner(thread_id) != Some(process_id) {
            return Err(KernelError::InvalidParameter);
        }
        let region = self.processes.query_shared_kernel_memory(kpcr_address)?;
        if region.base != kpcr_address || region.size < crate::kernel_abi::GUEST_KPCR_SIZE {
            return Err(KernelError::InvalidParameter);
        }
        let (_, binding) = guest_object_binding_at(&self.guest_objects, process_id, thread_address)
            .map_err(|_| KernelError::InvalidParameter)?;
        if binding.thread_id != Some(thread_id) {
            return Err(KernelError::InvalidParameter);
        }
        let mut guest_context = self.scheduler.load_context(thread_id)?;
        guest_context.gpr[13] = kpcr_address.0 as u64;
        let bytes = self.processes.read_guest_bytes(
            process_id,
            kpcr_address,
            crate::kernel_abi::GUEST_KPCR_SIZE,
        )?;
        let mut kpcr = GuestKpcr::decode(&bytes)?;
        let prcb_address = kpcr_address
            .0
            .checked_add(crate::kernel_abi::GUEST_KPCR_PRCB_DATA_OFFSET as u32)
            .ok_or(KernelError::InvalidParameter)?;
        let current_cpu = self.scheduler.active_cpu(thread_id).unwrap_or(0);
        kpcr.set_pcr_pointer(kpcr_address.0 as u64);
        kpcr.set_prcb_pointer(prcb_address);
        kpcr.set_current_thread(thread_address.0);
        kpcr.set_current_cpu(current_cpu);
        kpcr.set_current_irql(self.current_irql(thread_id));
        kpcr.set_dpc_active(0);
        let prcb_bytes = self.processes.read_guest_bytes(
            process_id,
            GuestAddress(prcb_address),
            crate::kernel_abi::GUEST_KPRCB_SIZE,
        )?;
        let mut prcb = crate::kernel_abi::GuestKprcb::decode(&prcb_bytes)?;
        prcb.set_current_thread(thread_address.0);
        prcb.set_current_cpu(current_cpu);
        prcb.set_processor_mask(1u32 << current_cpu);
        prcb.set_dpc_active(0);
        self.processes
            .write_guest_bytes(process_id, kpcr_address, &kpcr.encode())?;
        self.processes
            .write_guest_bytes(process_id, GuestAddress(prcb_address), &prcb.encode())?;
        let thread_bytes =
            self.processes
                .read_guest_bytes(process_id, thread_address, GUEST_KTHREAD_SIZE)?;
        let mut guest_thread = GuestKThread::decode(&thread_bytes)?;
        guest_thread.set_current_cpu(current_cpu);
        guest_thread.set_prcb_pointer(prcb_address);
        guest_thread.set_prcb_pointer_copy(prcb_address);
        self.processes
            .write_guest_bytes(process_id, thread_address, &guest_thread.encode())?;
        self.scheduler.save_context(thread_id, guest_context)?;
        self.kpcr_by_thread
            .lock()
            .expect("guest KPCR table poisoned")
            .insert(thread_id, kpcr_address);
        self.kpcr_by_processor
            .lock()
            .expect("guest processor KPCR table poisoned")
            .insert(current_cpu, kpcr_address);
        Ok(())
    }

    /// Allocates a KPCR/KPRCB block in the process address space and binds it
    /// to the guest thread, including the Xenon r13 register.
    pub fn allocate_and_attach_thread_kpcr(
        &self,
        process_id: u32,
        thread_id: ThreadId,
        thread_address: GuestAddress,
    ) -> Result<GuestAddress, KernelError> {
        let current_cpu = self.scheduler.active_cpu(thread_id).unwrap_or(0);
        let existing_kpcr = {
            self.kpcr_by_processor
                .lock()
                .expect("guest processor KPCR table poisoned")
                .get(&current_cpu)
                .copied()
        };
        if let Some(kpcr_address) = existing_kpcr {
            self.attach_thread_kpcr(process_id, thread_id, thread_address, kpcr_address)?;
            return Ok(kpcr_address);
        }
        let kpcr_address = self.processes.allocate_shared_kernel_memory(
            crate::kernel_abi::GUEST_KPCR_SIZE,
            0x1000,
            MemoryPermissions::READ_WRITE,
        )?;
        if let Err(error) =
            self.attach_thread_kpcr(process_id, thread_id, thread_address, kpcr_address)
        {
            let _ = self.processes.unmap_shared_kernel_memory(kpcr_address);
            return Err(error);
        }
        Ok(kpcr_address)
    }

    fn queue_expired_timer_dpcs(&self, _thread_id: ThreadId) -> Result<(), KernelExecutionError> {
        self.objects.poll_timers();
        let expired = self.objects.take_expired_timer_dpcs();
        for (process_id, dpc_address, timer_address) in expired {
            let address = GuestAddress(dpc_address);
            let bytes = match self.processes.read_guest_bytes(
                process_id,
                address,
                crate::kernel_abi::GUEST_DPC_SIZE,
            ) {
                Ok(bytes) => bytes,
                Err(_) => continue,
            };
            let mut guest_dpc = match GuestDpc::decode(&bytes) {
                Ok(dpc) if dpc.object_type == GuestObjectType::Dpc as u16 && dpc.routine != 0 => {
                    dpc
                }
                _ => continue,
            };
            let target_cpu = guest_dpc.desired_cpu_number;
            if target_cpu >= XENON_HARDWARE_THREADS {
                continue;
            }
            let queued = KernelDpc {
                dpc_address,
                target_cpu,
                importance: 0,
                routine: guest_dpc.routine,
                context: guest_dpc.context,
                argument1: timer_address,
                argument2: 0,
            };
            if !self
                .scheduler
                .insert_dpc(queued)
                .map_err(KernelExecutionError::Kernel)?
            {
                continue;
            }
            guest_dpc.selected_cpu_number = target_cpu;
            guest_dpc.argument1 = timer_address;
            guest_dpc.argument2 = 0;
            if self
                .processes
                .write_guest_bytes(process_id, address, &guest_dpc.encode())
                .is_err()
            {
                let _ = self.scheduler.remove_dpc(dpc_address);
                return Err(KernelExecutionError::Status(STATUS_INVALID_PARAMETER));
            }
        }
        Ok(())
    }

    /// Queue a graphics interrupt only after the GPU backend has observed a
    /// real interrupt source. PM4 EVENT_WRITE_SHD and RPTR retirement alone are
    /// not interrupt events and must not call this method.
    pub fn queue_graphics_interrupt(&self, source: u32, cpu: u32) -> Result<bool, KernelError> {
        let Some(callback) = self.gpu.snapshot().interrupt else {
            return Ok(false);
        };
        if callback.callback == 0 {
            return Ok(false);
        }
        let target_cpu = if cpu == u32::MAX {
            2
        } else {
            u8::try_from(cpu).map_err(|_| KernelError::InvalidParameter)?
        };
        if target_cpu >= XENON_HARDWARE_THREADS {
            return Err(KernelError::InvalidParameter);
        }
        if self
            .pending_process_terminations
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .contains_key(&callback.process_id)
        {
            return Ok(false);
        }
        self.pending_graphics_interrupts
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .push_back(PendingGraphicsInterrupt {
                process_id: callback.process_id,
                callback: callback.callback,
                user_data: callback.argument,
                source,
                target_cpu,
            });
        Ok(true)
    }

    /// Starts the next queued DPC as a guest PPC call on the selected Xenon
    /// hardware thread. Graphics interrupt callbacks share DPC_LEVEL delivery
    /// and return through the same private trampoline.
    pub fn dispatch_next_dpc(
        &self,
        interpreter: &mut PpcInterpreter,
        thread_id: ThreadId,
        hardware_thread: u8,
    ) -> Result<bool, KernelError> {
        if hardware_thread >= XENON_HARDWARE_THREADS {
            return Err(KernelError::InvalidParameter);
        }
        let (state, active_cpu) = self
            .scheduler
            .state_and_cpu(thread_id)
            .ok_or(KernelError::InvalidParameter)?;
        if state != GuestThreadState::Running || active_cpu != hardware_thread {
            return Err(KernelError::InvalidParameter);
        }
        let previous_irql = self.current_irql(thread_id);
        if previous_irql >= 2 {
            return Ok(false);
        }
        let process_id = self
            .processes
            .thread_owner(thread_id)
            .ok_or(KernelError::InvalidHandle)?;
        let terminating = self
            .pending_process_terminations
            .lock()
            .map_err(|_| KernelError::InvalidParameter)?
            .contains_key(&process_id);
        if !terminating {
            // The graphics interrupt is an external interrupt: a thread inside an mtmsrd
            // critical section (EE clear) must not take it, or the handler would spin on the
            // spin lock that very thread holds.
            let pending_interrupt = if interpreter.state.msr & crate::cpu::PPC_MSR_EE == 0 {
                None
            } else {
                let mut pending = self
                    .pending_graphics_interrupts
                    .lock()
                    .map_err(|_| KernelError::InvalidParameter)?;
                let index = pending.iter().position(|event| {
                    event.process_id == process_id && event.target_cpu == hardware_thread
                });
                index.and_then(|index| pending.remove(index))
            };
            if let Some(interrupt) = pending_interrupt {
                let region = self
                    .processes
                    .query_memory(process_id, GuestAddress(interrupt.callback))
                    .map_err(|_| KernelError::InvalidParameter)?;
                let callback_end = u64::from(interrupt.callback) + 4;
                let region_end = u64::from(region.base.0) + region.size as u64;
                if interrupt.callback & 3 != 0
                    || callback_end > region_end
                    || !region.permissions.execute
                {
                    self.gpu.clear_interrupt_callback_for_process(process_id);
                    return Err(KernelError::InvalidParameter);
                }

                let previous_process_type = *self
                    .process_type
                    .lock()
                    .map_err(|_| KernelError::InvalidParameter)?;
                let saved_context = interpreter.state.clone();
                self.callback_frames
                    .lock()
                    .map_err(|_| KernelError::InvalidParameter)?
                    .entry(thread_id)
                    .or_default()
                    .push(GuestCallbackFrame {
                        return_address: DPC_RETURN_TRAMPOLINE,
                        saved_context: saved_context.clone(),
                        previous_irql,
                        kind: GuestCallbackKind::GraphicsInterrupt {
                            previous_process_type,
                        },
                    });
                if update_guest_irql(
                    &self.processes,
                    &self.irql_by_thread,
                    &self.kpcr_by_thread,
                    thread_id,
                    2,
                    0,
                )
                .is_err()
                {
                    let mut frames = self.callback_frames.lock().unwrap();
                    if let Some(stack) = frames.get_mut(&thread_id) {
                        stack.pop();
                        if stack.is_empty() {
                            frames.remove(&thread_id);
                        }
                    }
                    self.pending_graphics_interrupts
                        .lock()
                        .map_err(|_| KernelError::InvalidParameter)?
                        .push_front(interrupt);
                    return Err(KernelError::InvalidParameter);
                }
                if update_guest_dpc_active(&self.processes, &self.kpcr_by_thread, thread_id, true)
                    .is_err()
                {
                    let _ = update_guest_irql(
                        &self.processes,
                        &self.irql_by_thread,
                        &self.kpcr_by_thread,
                        thread_id,
                        previous_irql,
                        0,
                    );
                    let mut frames = self.callback_frames.lock().unwrap();
                    if let Some(stack) = frames.get_mut(&thread_id) {
                        stack.pop();
                        if stack.is_empty() {
                            frames.remove(&thread_id);
                        }
                    }
                    self.pending_graphics_interrupts
                        .lock()
                        .map_err(|_| KernelError::InvalidParameter)?
                        .push_front(interrupt);
                    return Err(KernelError::InvalidParameter);
                }
                *self
                    .process_type
                    .lock()
                    .map_err(|_| KernelError::InvalidParameter)? = 1; // X_PROCTYPE_TITLE.
                // The interrupted code may be using the area below its stack pointer (PPC
                // epilogues reload LR from `-8(r1)` after popping the frame). Real interrupts run
                // on their own stack; keep the callback's frames clear of that area.
                interpreter.state.gpr[1] = interpreter.state.gpr[1].wrapping_sub(1024) & !0xF;
                interpreter.state.pc = interrupt.callback;
                interpreter.state.lr = DPC_RETURN_TRAMPOLINE as u64;
                interpreter.state.gpr[3] = interrupt.source as u64;
                interpreter.state.gpr[4] = interrupt.user_data as u64;
                if let Err(error) = self
                    .scheduler
                    .save_interpreter_state(thread_id, interpreter)
                {
                    interpreter.state = saved_context;
                    let _ = update_guest_dpc_active(
                        &self.processes,
                        &self.kpcr_by_thread,
                        thread_id,
                        false,
                    );
                    let _ = update_guest_irql(
                        &self.processes,
                        &self.irql_by_thread,
                        &self.kpcr_by_thread,
                        thread_id,
                        previous_irql,
                        0,
                    );
                    *self.process_type.lock().unwrap() = previous_process_type;
                    let mut frames = self.callback_frames.lock().unwrap();
                    if let Some(stack) = frames.get_mut(&thread_id) {
                        stack.pop();
                        if stack.is_empty() {
                            frames.remove(&thread_id);
                        }
                    }
                    self.pending_graphics_interrupts
                        .lock()
                        .map_err(|_| KernelError::InvalidParameter)?
                        .push_front(interrupt);
                    return Err(error);
                }
                return Ok(true);
            }
        }
        let Some(dpc) = self.scheduler.dequeue_dpc(hardware_thread)? else {
            return Ok(false);
        };
        let bytes = match self.processes.read_guest_bytes(
            process_id,
            GuestAddress(dpc.dpc_address),
            crate::kernel_abi::GUEST_DPC_SIZE,
        ) {
            Ok(bytes) => bytes,
            Err(_) => {
                let _ = self.scheduler.insert_dpc(dpc);
                return Err(KernelError::InvalidParameter);
            }
        };
        let mut guest_dpc = GuestDpc::decode(&bytes)?;
        if guest_dpc.object_type != GuestObjectType::Dpc as u16 || guest_dpc.routine != dpc.routine
        {
            let _ = self.scheduler.insert_dpc(dpc);
            return Err(KernelError::InvalidParameter);
        }
        guest_dpc.selected_cpu_number = hardware_thread;
        let list = dpc
            .dpc_address
            .checked_add(4)
            .ok_or(KernelError::InvalidParameter)?;
        guest_dpc.list_entry = GuestListEntry {
            forward: list,
            backward: list,
        };
        if self
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(dpc.dpc_address),
                &guest_dpc.encode(),
            )
            .is_err()
        {
            let _ = self.scheduler.insert_dpc(dpc);
            return Err(KernelError::InvalidParameter);
        }

        self.callback_frames
            .lock()
            .expect("guest callback frame table poisoned")
            .entry(thread_id)
            .or_default()
            .push(GuestCallbackFrame {
                return_address: DPC_RETURN_TRAMPOLINE,
                saved_context: interpreter.state.clone(),
                previous_irql,
                kind: GuestCallbackKind::Dpc,
            });
        update_guest_irql(
            &self.processes,
            &self.irql_by_thread,
            &self.kpcr_by_thread,
            thread_id,
            2,
            0,
        )
        .map_err(|_| KernelError::InvalidParameter)?;
        if update_guest_dpc_active(&self.processes, &self.kpcr_by_thread, thread_id, true).is_err()
        {
            update_guest_irql(
                &self.processes,
                &self.irql_by_thread,
                &self.kpcr_by_thread,
                thread_id,
                previous_irql,
                0,
            )
            .map_err(|_| KernelError::InvalidParameter)?;
            return Err(KernelError::InvalidParameter);
        }
        interpreter.state.pc = dpc.routine;
        interpreter.state.lr = DPC_RETURN_TRAMPOLINE as u64;
        interpreter.state.gpr[3] = dpc.context as u64;
        interpreter.state.gpr[4] = dpc.argument1 as u64;
        interpreter.state.gpr[5] = dpc.argument2 as u64;
        self.scheduler
            .save_interpreter_state(thread_id, interpreter)?;
        Ok(true)
    }

    /// Dispatches the next queued APC as a guest PPC call. Kernel APC kernel
    /// routines run at APC_LEVEL and may modify normal-routine locals on the
    /// guest stack; user normal routines then run at PASSIVE_LEVEL.
    pub fn dispatch_next_apc(
        &self,
        interpreter: &mut PpcInterpreter,
        thread_id: ThreadId,
    ) -> Result<bool, KernelError> {
        let (state, _) = self
            .scheduler
            .state_and_cpu(thread_id)
            .ok_or(KernelError::InvalidParameter)?;
        if state != GuestThreadState::Running || self.current_irql(thread_id) >= 1 {
            return Ok(false);
        }
        if self
            .scheduler
            .queued_apcs(thread_id)?
            .first()
            .is_some_and(|apc| apc.processor_mode == 0)
        {
            let thread_address = self
                .guest_objects
                .lock()
                .map_err(|_| KernelError::InvalidParameter)?
                .values()
                .find(|binding| binding.thread_id == Some(thread_id))
                .map(|binding| (binding.process_id, binding.address));
            if let Some((process_id, address)) = thread_address {
                let bytes =
                    self.processes
                        .read_guest_bytes(process_id, address, GUEST_KTHREAD_SIZE)?;
                let guest_thread = GuestKThread::decode(&bytes)?;
                if guest_thread.apc_disable_count() < 0 {
                    return Ok(false);
                }
            }
        }
        let Some(apc) = self.scheduler.dequeue_apc(thread_id)? else {
            return Ok(false);
        };
        let process_id = self
            .processes
            .thread_owner(thread_id)
            .ok_or(KernelError::InvalidHandle)?;
        let bytes = match self.processes.read_guest_bytes(
            process_id,
            GuestAddress(apc.apc_address),
            crate::kernel_abi::GUEST_APC_SIZE,
        ) {
            Ok(bytes) => bytes,
            Err(_) => {
                let _ = self.scheduler.insert_apc(apc);
                return Err(KernelError::InvalidParameter);
            }
        };
        let mut guest_apc = GuestApc::decode(&bytes)?;
        if guest_apc.object_type != GuestObjectType::Apc as u16 || guest_apc.enqueued == 0 {
            let _ = self.scheduler.insert_apc(apc);
            return Err(KernelError::InvalidParameter);
        }
        guest_apc.enqueued = 0;
        let list = apc
            .apc_address
            .checked_add(8)
            .ok_or(KernelError::InvalidParameter)?;
        guest_apc.list_entry = GuestListEntry {
            forward: list,
            backward: list,
        };
        if self
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(apc.apc_address),
                &guest_apc.encode(),
            )
            .is_err()
        {
            let _ = self.scheduler.insert_apc(apc);
            return Err(KernelError::InvalidParameter);
        }
        let previous_irql = self.current_irql(thread_id);
        if apc.kernel_routine == APC_DUMMY_KERNEL_ROUTINE
            && let Ok(mut slots) = self.io_apc_slots.lock()
        {
            // The image has been consumed; a host-queued I/O completion APC owns its slot only
            // until it is dispatched. `release` ignores addresses the pool never handed out.
            slots.release(process_id, apc.apc_address);
        }
        if apc.kernel_routine != 0 && apc.kernel_routine != APC_DUMMY_KERNEL_ROUTINE {
            let stack_top = interpreter.state.gpr[1] as u32;
            let Some(stack_address) = stack_top.checked_sub(16) else {
                let mut restored = guest_apc;
                restored.enqueued = 1;
                let _ = self.processes.write_guest_bytes(
                    process_id,
                    GuestAddress(apc.apc_address),
                    &restored.encode(),
                );
                let _ = self.scheduler.insert_apc(apc);
                return Err(KernelError::InvalidParameter);
            };
            let mut locals = [0u8; 16];
            locals[0..4].copy_from_slice(&apc.normal_routine.to_be_bytes());
            locals[4..8].copy_from_slice(&apc.normal_context.to_be_bytes());
            locals[8..12].copy_from_slice(&apc.argument1.to_be_bytes());
            locals[12..16].copy_from_slice(&apc.argument2.to_be_bytes());
            if self
                .processes
                .write_guest_bytes(process_id, GuestAddress(stack_address), &locals)
                .is_err()
            {
                let mut restored = guest_apc;
                restored.enqueued = 1;
                let _ = self.processes.write_guest_bytes(
                    process_id,
                    GuestAddress(apc.apc_address),
                    &restored.encode(),
                );
                let _ = self.scheduler.insert_apc(apc);
                return Err(KernelError::InvalidParameter);
            }
            self.callback_frames
                .lock()
                .expect("guest callback frame table poisoned")
                .entry(thread_id)
                .or_default()
                .push(GuestCallbackFrame {
                    return_address: APC_KERNEL_RETURN_TRAMPOLINE,
                    saved_context: interpreter.state.clone(),
                    previous_irql,
                    kind: GuestCallbackKind::KernelApc {
                        process_id,
                        stack_address,
                    },
                });
            update_guest_irql(
                &self.processes,
                &self.irql_by_thread,
                &self.kpcr_by_thread,
                thread_id,
                1,
                0,
            )
            .map_err(|_| KernelError::InvalidParameter)?;
            interpreter.state.gpr[1] = stack_address as u64;
            interpreter.state.pc = apc.kernel_routine;
            interpreter.state.lr = APC_KERNEL_RETURN_TRAMPOLINE as u64;
            interpreter.state.gpr[3] = apc.apc_address as u64;
            interpreter.state.gpr[4] = stack_address as u64;
            interpreter.state.gpr[5] = stack_address.wrapping_add(4) as u64;
            interpreter.state.gpr[6] = stack_address.wrapping_add(8) as u64;
            interpreter.state.gpr[7] = stack_address.wrapping_add(12) as u64;
            self.scheduler
                .save_interpreter_state(thread_id, interpreter)?;
            return Ok(true);
        }
        if apc.normal_routine == 0 {
            return Ok(true);
        }

        self.callback_frames
            .lock()
            .expect("guest callback frame table poisoned")
            .entry(thread_id)
            .or_default()
            .push(GuestCallbackFrame {
                return_address: APC_RETURN_TRAMPOLINE,
                saved_context: interpreter.state.clone(),
                previous_irql,
                kind: GuestCallbackKind::Restore,
            });
        update_guest_irql(
            &self.processes,
            &self.irql_by_thread,
            &self.kpcr_by_thread,
            thread_id,
            0,
            0,
        )
        .map_err(|_| KernelError::InvalidParameter)?;
        interpreter.state.pc = apc.normal_routine;
        interpreter.state.lr = APC_RETURN_TRAMPOLINE as u64;
        interpreter.state.gpr[3] = apc.normal_context as u64;
        interpreter.state.gpr[4] = apc.argument1 as u64;
        interpreter.state.gpr[5] = apc.argument2 as u64;
        self.scheduler
            .save_interpreter_state(thread_id, interpreter)?;
        Ok(true)
    }

    fn has_active_callback(&self, thread_id: ThreadId) -> bool {
        self.callback_frames
            .lock()
            .expect("guest callback frame table poisoned")
            .get(&thread_id)
            .is_some_and(|frames| !frames.is_empty())
    }

    fn restore_callback_if_returned(
        &self,
        interpreter: &mut PpcInterpreter,
        thread_id: ThreadId,
    ) -> Result<bool, KernelExecutionError> {
        let frame = {
            let mut frames = self
                .callback_frames
                .lock()
                .expect("guest callback frame table poisoned");
            let Some(stack) = frames.get_mut(&thread_id) else {
                return Ok(false);
            };
            if stack
                .last()
                .is_some_and(|frame| frame.return_address == interpreter.state.pc)
            {
                let frame = stack.pop();
                if stack.is_empty() {
                    frames.remove(&thread_id);
                }
                frame
            } else {
                None
            }
        };
        let Some(frame) = frame else {
            return Ok(false);
        };
        if matches!(&frame.kind, GuestCallbackKind::ApcRundown) {
            if let Some(termination) = self
                .pending_terminations
                .lock()
                .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?
                .get_mut(&thread_id)
            {
                termination.active_rundown = false;
            }
        }
        if let GuestCallbackKind::KernelApc {
            process_id,
            stack_address,
        } = frame.kind
        {
            let mut locals = [0u8; 16];
            if self
                .processes
                .read_guest_bytes(process_id, GuestAddress(stack_address), 16)
                .map(|bytes| locals.copy_from_slice(&bytes))
                .is_err()
            {
                interpreter.state = frame.saved_context;
                update_guest_irql(
                    &self.processes,
                    &self.irql_by_thread,
                    &self.kpcr_by_thread,
                    thread_id,
                    frame.previous_irql,
                    0,
                )
                .map_err(KernelExecutionError::Status)?;
                self.scheduler
                    .save_interpreter_state(thread_id, interpreter)
                    .map_err(KernelExecutionError::Kernel)?;
                return Err(KernelExecutionError::Status(STATUS_INVALID_PARAMETER));
            }
            let normal_routine =
                u32::from_be_bytes(locals[0..4].try_into().expect("fixed APC locals"));
            let normal_context =
                u32::from_be_bytes(locals[4..8].try_into().expect("fixed APC locals"));
            let argument1 = u32::from_be_bytes(locals[8..12].try_into().expect("fixed APC locals"));
            let argument2 =
                u32::from_be_bytes(locals[12..16].try_into().expect("fixed APC locals"));
            if normal_routine != 0 {
                self.callback_frames
                    .lock()
                    .expect("guest callback frame table poisoned")
                    .entry(thread_id)
                    .or_default()
                    .push(GuestCallbackFrame {
                        return_address: APC_RETURN_TRAMPOLINE,
                        saved_context: frame.saved_context.clone(),
                        previous_irql: frame.previous_irql,
                        kind: GuestCallbackKind::Restore,
                    });
                interpreter.state = frame.saved_context;
                interpreter.state.pc = normal_routine;
                interpreter.state.lr = APC_RETURN_TRAMPOLINE as u64;
                interpreter.state.gpr[3] = normal_context as u64;
                interpreter.state.gpr[4] = argument1 as u64;
                interpreter.state.gpr[5] = argument2 as u64;
                update_guest_irql(
                    &self.processes,
                    &self.irql_by_thread,
                    &self.kpcr_by_thread,
                    thread_id,
                    0,
                    0,
                )
                .map_err(KernelExecutionError::Status)?;
                self.scheduler
                    .save_interpreter_state(thread_id, interpreter)
                    .map_err(KernelExecutionError::Kernel)?;
                return Ok(true);
            }
        }
        interpreter.state = frame.saved_context;
        update_guest_irql(
            &self.processes,
            &self.irql_by_thread,
            &self.kpcr_by_thread,
            thread_id,
            frame.previous_irql,
            0,
        )
        .map_err(KernelExecutionError::Status)?;
        if let GuestCallbackKind::GraphicsInterrupt {
            previous_process_type,
        } = &frame.kind
        {
            *self
                .process_type
                .lock()
                .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))? =
                *previous_process_type;
        }
        if matches!(
            &frame.kind,
            GuestCallbackKind::Dpc | GuestCallbackKind::GraphicsInterrupt { .. }
        ) {
            update_guest_dpc_active(&self.processes, &self.kpcr_by_thread, thread_id, false)
                .map_err(KernelExecutionError::Status)?;
        }
        self.scheduler
            .save_interpreter_state(thread_id, interpreter)
            .map_err(KernelExecutionError::Kernel)?;
        Ok(true)
    }

    fn begin_guest_thread_termination(
        &self,
        thread_id: ThreadId,
        status: NtStatus,
    ) -> Result<(), NtStatus> {
        let process_id = self
            .processes
            .thread_owner(thread_id)
            .ok_or(STATUS_INVALID_HANDLE)?;
        let thread_address = self
            .guest_objects
            .lock()
            .map_err(|_| STATUS_NOT_SUPPORTED)?
            .values()
            .find(|binding| {
                binding.process_id == process_id && binding.thread_id == Some(thread_id)
            })
            .map(|binding| binding.address.0);
        let queued = self
            .scheduler
            .queued_apcs(thread_id)
            .map_err(kernel_error_status)?;
        for apc in &queued {
            let bytes = self
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(apc.apc_address),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let guest_apc = GuestApc::decode(&bytes).map_err(|_| STATUS_INVALID_PARAMETER)?;
            if guest_apc.object_type != GuestObjectType::Apc as u16
                || guest_apc.enqueued == 0
                || thread_address.is_some_and(|address| guest_apc.thread != address)
            {
                return Err(STATUS_INVALID_PARAMETER);
            }
        }
        let mut pending = self
            .pending_terminations
            .lock()
            .map_err(|_| STATUS_NOT_SUPPORTED)?;
        if pending.contains_key(&thread_id) {
            return Err(STATUS_THREAD_IS_TERMINATING);
        }
        pending.insert(
            thread_id,
            PendingThreadTermination {
                status,
                rundown_apcs: queued.into(),
                active_rundown: false,
            },
        );
        Ok(())
    }

    fn dispatch_next_pending_rundown(
        &self,
        interpreter: &mut PpcInterpreter,
        thread_id: ThreadId,
    ) -> Result<bool, KernelExecutionError> {
        loop {
            // Never nest rundown inside an APC/DPC callback that was already
            // executing when termination was requested.
            if self.has_active_callback(thread_id) {
                return Ok(false);
            }
            let next = {
                let mut pending = self
                    .pending_terminations
                    .lock()
                    .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?;
                let Some(termination) = pending.get_mut(&thread_id) else {
                    return Ok(false);
                };
                if termination.active_rundown {
                    return Ok(false);
                }
                termination.rundown_apcs.front().copied()
            };
            let Some(apc) = next else {
                let status = self
                    .pending_terminations
                    .lock()
                    .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?
                    .get(&thread_id)
                    .map(|termination| termination.status)
                    .ok_or(KernelExecutionError::Kernel(KernelError::InvalidParameter))?;
                self.terminate_thread(thread_id, status)
                    .map_err(KernelExecutionError::Kernel)?;
                self.pending_terminations
                    .lock()
                    .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?
                    .remove(&thread_id);
                return Ok(true);
            };

            let process_id = self
                .processes
                .thread_owner(thread_id)
                .ok_or(KernelExecutionError::Kernel(KernelError::InvalidHandle))?;
            let thread_address = self
                .guest_objects
                .lock()
                .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?
                .values()
                .find(|binding| {
                    binding.process_id == process_id && binding.thread_id == Some(thread_id)
                })
                .map(|binding| binding.address.0);
            let bytes = self
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(apc.apc_address),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?;
            let mut guest_apc = GuestApc::decode(&bytes)
                .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?;
            if guest_apc.object_type != GuestObjectType::Apc as u16
                || guest_apc.enqueued == 0
                || thread_address.is_some_and(|address| guest_apc.thread != address)
            {
                return Err(KernelExecutionError::Kernel(KernelError::InvalidParameter));
            }
            let list = apc
                .apc_address
                .checked_add(8)
                .ok_or(KernelExecutionError::Kernel(KernelError::InvalidParameter))?;
            guest_apc.enqueued = 0;
            guest_apc.list_entry = GuestListEntry {
                forward: list,
                backward: list,
            };

            // Commit guest linkage, host queue removal, and pending-rundown
            // dequeue as one recoverable transition. A failed operation leaves
            // the APC pending and eligible for a later retry.
            self.processes
                .write_guest_bytes(
                    process_id,
                    GuestAddress(apc.apc_address),
                    &guest_apc.encode(),
                )
                .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?;
            match self.scheduler.remove_apc(thread_id, apc.apc_address) {
                Ok(true) => {}
                Ok(false) | Err(_) => {
                    let _ = self.processes.write_guest_bytes(
                        process_id,
                        GuestAddress(apc.apc_address),
                        &bytes,
                    );
                    return Err(KernelExecutionError::Kernel(KernelError::InvalidParameter));
                }
            }
            let removed = self
                .pending_terminations
                .lock()
                .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?
                .get_mut(&thread_id)
                .and_then(|termination| termination.rundown_apcs.pop_front());
            if removed != Some(apc) {
                let _ = self.scheduler.insert_apc(apc);
                let _ = self.processes.write_guest_bytes(
                    process_id,
                    GuestAddress(apc.apc_address),
                    &bytes,
                );
                return Err(KernelExecutionError::Kernel(KernelError::InvalidParameter));
            }

            if apc.rundown_routine == 0 {
                continue;
            }
            {
                let mut pending = self
                    .pending_terminations
                    .lock()
                    .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?;
                let termination = pending
                    .get_mut(&thread_id)
                    .ok_or(KernelExecutionError::Kernel(KernelError::InvalidParameter))?;
                termination.active_rundown = true;
            }
            let frame = GuestCallbackFrame {
                return_address: APC_RUNDOWN_RETURN_TRAMPOLINE,
                saved_context: interpreter.state.clone(),
                previous_irql: self.current_irql(thread_id),
                kind: GuestCallbackKind::ApcRundown,
            };
            self.callback_frames
                .lock()
                .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?
                .entry(thread_id)
                .or_default()
                .push(frame);
            interpreter.state.pc = apc.rundown_routine;
            interpreter.state.lr = APC_RUNDOWN_RETURN_TRAMPOLINE as u64;
            interpreter.state.gpr[3] = apc.apc_address as u64;
            self.scheduler
                .save_interpreter_state(thread_id, interpreter)
                .map_err(KernelExecutionError::Kernel)?;
            return Ok(true);
        }
    }

    /// Restores a guest thread's saved PPC registers and pending exception state.
    pub fn restore_thread_context(
        &self,
        interpreter: &mut PpcInterpreter,
        thread_id: ThreadId,
    ) -> Result<(), KernelError> {
        self.scheduler
            .load_interpreter_state(thread_id, interpreter)?;
        sync_guest_thread_state_for(
            &self.processes,
            &self.scheduler,
            &self.guest_objects,
            thread_id,
        )?;
        if let Some(hardware_thread) = self.scheduler.active_cpu(thread_id) {
            self.sync_guest_kpcr_cpu(thread_id, hardware_thread)?;
        }
        if let Some(kpcr) = self
            .kpcr_by_thread
            .lock()
            .expect("guest KPCR table poisoned")
            .get(&thread_id)
            .copied()
        {
            interpreter.state.gpr[13] = kpcr.0 as u64;
        }
        Ok(())
    }

    /// Executes a bounded quantum, preempting at an instruction boundary when
    /// either the instruction budget or the host elapsed-time budget is reached.
    /// The time budget is a safety ceiling, not an instruction-derived clock.
    pub fn run_next_guest_quantum<M, R, P>(
        &self,
        hardware_thread: u8,
        interpreter: &mut PpcInterpreter,
        instruction_budget: usize,
        memory_for_thread: P,
        resolve_syscall: R,
    ) -> Result<Option<(ThreadId, usize)>, KernelExecutionError>
    where
        M: GuestMemoryAccess,
        M::Error: Into<PpcError>,
        R: FnMut(u32, u8) -> Result<u32, NtStatus>,
        P: FnMut(ThreadId) -> Result<M, KernelExecutionError>,
    {
        self.run_next_guest_quantum_timed(
            hardware_thread,
            interpreter,
            instruction_budget,
            Duration::from_millis(10),
            memory_for_thread,
            resolve_syscall,
        )
    }

    /// Runs an explicitly time-bounded quantum for scheduler/front-end integration.
    /// A zero duration permits one instruction boundary, then yields; execution
    /// is always capped by the instruction budget as well.
    pub fn run_next_guest_quantum_timed<M, R, P>(
        &self,
        hardware_thread: u8,
        interpreter: &mut PpcInterpreter,
        instruction_budget: usize,
        quantum_duration: Duration,
        mut memory_for_thread: P,
        mut resolve_syscall: R,
    ) -> Result<Option<(ThreadId, usize)>, KernelExecutionError>
    where
        M: GuestMemoryAccess,
        M::Error: Into<PpcError>,
        R: FnMut(u32, u8) -> Result<u32, NtStatus>,
        P: FnMut(ThreadId) -> Result<M, KernelExecutionError>,
    {
        if instruction_budget == 0 || hardware_thread >= XENON_HARDWARE_THREADS {
            return Err(KernelExecutionError::Kernel(KernelError::InvalidParameter));
        }
        self.refresh_ke_timestamp_bundle()
            .map_err(KernelExecutionError::Kernel)?;
        if self
            .command_processor_poll_quanta
            .fetch_add(1, Ordering::Relaxed)
            % COMMAND_PROCESSOR_POLL_QUANTA
            == 0
        {
            if let Some(interrupt) = self.gpu.snapshot().interrupt {
                self.processes
                    .poll_parked_command_processor(interrupt.process_id);
            }
        }
        self.raise_command_processor_interrupts()
            .map_err(KernelExecutionError::Kernel)?;
        self.raise_audio_callbacks(hardware_thread)
            .map_err(KernelExecutionError::Kernel)?;
        let Some(thread_id) = self
            .scheduler
            .schedule_next(hardware_thread)
            .map_err(KernelExecutionError::Kernel)?
        else {
            return Ok(None);
        };
        // The vblank is aimed at the hardware thread that is running a guest thread right now:
        // one queued for an idle hardware thread is never taken, and the backlog guard would
        // then suppress every later vblank.
        self.raise_display_interrupt(hardware_thread)
            .map_err(KernelExecutionError::Kernel)?;
        if let Err(error) = self.sync_guest_kpcr_state(thread_id, hardware_thread) {
            self.scheduler
                .yield_thread(thread_id)
                .map_err(KernelExecutionError::Kernel)?;
            sync_guest_thread_state_for(
                &self.processes,
                &self.scheduler,
                &self.guest_objects,
                thread_id,
            )
            .map_err(KernelExecutionError::Kernel)?;
            return Err(KernelExecutionError::Kernel(error));
        }
        if let Err(error) = self.restore_thread_context(interpreter, thread_id) {
            self.scheduler
                .yield_thread(thread_id)
                .map_err(KernelExecutionError::Kernel)?;
            sync_guest_thread_state_for(
                &self.processes,
                &self.scheduler,
                &self.guest_objects,
                thread_id,
            )
            .map_err(KernelExecutionError::Kernel)?;
            return Err(KernelExecutionError::Kernel(error));
        }
        let mut memory = match memory_for_thread(thread_id) {
            Ok(memory) => memory,
            Err(error) => {
                self.scheduler
                    .yield_thread(thread_id)
                    .map_err(KernelExecutionError::Kernel)?;
                sync_guest_thread_state_for(
                    &self.processes,
                    &self.scheduler,
                    &self.guest_objects,
                    thread_id,
                )
                .map_err(KernelExecutionError::Kernel)?;
                return Err(error);
            }
        };
        let mut executed = 0;
        let mut step_error = None;
        let quantum_started = Instant::now();
        for _ in 0..instruction_budget {
            let Some((state, active_cpu)) = self.scheduler.state_and_cpu(thread_id) else {
                break;
            };
            if state != GuestThreadState::Running || active_cpu != hardware_thread {
                break;
            }
            if let Err(error) =
                self.step_guest_thread(interpreter, &mut memory, thread_id, &mut resolve_syscall)
            {
                step_error = Some(error);
                break;
            }
            executed += 1;
            // A host-time cutoff would make the quantum boundaries (and so the
            // interrupt points) depend on the machine; skip it in deterministic mode.
            if !self.deterministic_interrupts.load(Ordering::Acquire)
                && quantum_started.elapsed() >= quantum_duration
            {
                break;
            }
        }
        self.guest_ticks
            .fetch_add(executed as u64, Ordering::AcqRel);
        if !self.sticky_cpu.load(Ordering::Acquire)
            && self
                .scheduler
                .state_and_cpu(thread_id)
                .is_some_and(|(state, _)| state == GuestThreadState::Running)
        {
            self.scheduler
                .yield_thread(thread_id)
                .map_err(KernelExecutionError::Kernel)?;
            sync_guest_thread_state_for(
                &self.processes,
                &self.scheduler,
                &self.guest_objects,
                thread_id,
            )
            .map_err(KernelExecutionError::Kernel)?;
        }
        if let Some(error) = step_error {
            return Err(error);
        }
        Ok(Some((thread_id, executed)))
    }

    /// Runs a bounded quantum using the owning process's guest address space.
    /// Callers provide only the hardware syscall/import resolver, not a memory view.
    pub fn run_guest_quantum<R>(
        &self,
        hardware_thread: u8,
        interpreter: &mut PpcInterpreter,
        instruction_budget: usize,
        resolve_syscall: R,
    ) -> Result<Option<(ThreadId, usize)>, KernelExecutionError>
    where
        R: FnMut(u32, u8) -> Result<u32, NtStatus>,
    {
        self.run_next_guest_quantum::<ProcessGuestMemory<'_>, _, _>(
            hardware_thread,
            interpreter,
            instruction_budget,
            |thread_id| {
                let process_id = self
                    .processes
                    .thread_owner(thread_id)
                    .ok_or(KernelExecutionError::Kernel(KernelError::InvalidHandle))?;
                Ok(ProcessGuestMemory {
                    processes: &self.processes,
                    process_id,
                    instruction_pc: 0,
                    trace_physical_cpu_writes: self
                        .processes
                        .gpu_mmio
                        .guest_physical_cpu_write_trace_enabled(),
                })
            },
            resolve_syscall,
        )
    }

    /// Runs one deterministic scheduling round across all six Xenon
    /// hardware threads. Each processor owns an independent PPC context and
    /// receives at most one bounded quantum in ascending processor order.
    pub fn run_guest_quanta_all_processors<R>(
        &self,
        interpreters: &mut [PpcInterpreter; XENON_HARDWARE_THREADS as usize],
        instruction_budget: usize,
        mut resolve_syscall: R,
    ) -> Result<[Option<(ThreadId, usize)>; XENON_HARDWARE_THREADS as usize], KernelExecutionError>
    where
        R: FnMut(u8, u32, u8) -> Result<u32, NtStatus>,
    {
        if instruction_budget == 0 {
            return Err(KernelExecutionError::Kernel(KernelError::InvalidParameter));
        }
        let mut results = [None; XENON_HARDWARE_THREADS as usize];
        for hardware_thread in 0..XENON_HARDWARE_THREADS {
            results[hardware_thread as usize] = self.run_guest_quantum(
                hardware_thread,
                &mut interpreters[hardware_thread as usize],
                instruction_budget,
                |pc, level| resolve_syscall(hardware_thread, pc, level),
            )?;
        }
        Ok(results)
    }

    /// Executes one PPC instruction for a running guest thread and routes
    /// surfaced LEV=0/LEV=2 traps through the registered kernel syscall bridge.
    /// The resolver maps the faulting guest PC and trap level to a catalog syscall ID.
    pub fn step_guest_thread<M, F>(
        &self,
        interpreter: &mut PpcInterpreter,
        memory: &mut M,
        thread_id: ThreadId,
        mut resolve_syscall: F,
    ) -> Result<(), KernelExecutionError>
    where
        M: GuestMemoryAccess,
        M::Error: Into<PpcError>,
        F: FnMut(u32, u8) -> Result<u32, NtStatus>,
    {
        let (state, cpu_hint) = self
            .scheduler
            .state_and_cpu(thread_id)
            .ok_or(KernelExecutionError::Kernel(KernelError::InvalidParameter))?;
        if state != GuestThreadState::Running {
            return Err(KernelExecutionError::Kernel(KernelError::InvalidParameter));
        }
        if interpreter.state.pc == THREAD_EXIT_TRAMPOLINE {
            // The thread's entry function returned: its result is the exit status.
            self.begin_guest_thread_termination(thread_id, interpreter.state.gpr[3] as u32 as i32)
                .map_err(KernelExecutionError::Status)?;
            interpreter.state.gpr[3] = 0;
            interpreter.state.pc = THREAD_EXIT_TRAMPOLINE.wrapping_sub(4); // 0xFFFFFFDC, unused
            self.scheduler
                .save_interpreter_state(thread_id, interpreter)
                .map_err(KernelExecutionError::Kernel)?;
            return Ok(());
        }
        if self.restore_callback_if_returned(interpreter, thread_id)? {
            return Ok(());
        }
        if self.dispatch_next_pending_rundown(interpreter, thread_id)? {
            return Ok(());
        }
        self.queue_expired_timer_dpcs(thread_id)?;
        // Deliver deferred work at instruction boundaries, but never nest a
        // second APC/DPC callback inside an active guest callback frame.
        if !self.has_active_callback(thread_id) {
            if self
                .dispatch_next_apc(interpreter, thread_id)
                .map_err(KernelExecutionError::Kernel)?
            {
                return Ok(());
            }
            // Most instructions have no interrupt or DPC waiting; checking two counters is
            // far cheaper than the full dispatch path.
            if self.scheduler.thread_is_running_on(thread_id, cpu_hint)
                && (!self
                    .pending_graphics_interrupts
                    .lock()
                    .map_err(|_| KernelExecutionError::Kernel(KernelError::InvalidParameter))?
                    .is_empty()
                    || self.scheduler.pending_dpc_count(cpu_hint).unwrap_or(1) > 0)
                && self
                    .dispatch_next_dpc(interpreter, thread_id, cpu_hint)
                    .map_err(KernelExecutionError::Kernel)?
            {
                return Ok(());
            }
        }

        memory.set_instruction_pc(interpreter.state.pc);
        let (step_result, memory_fault) = {
            let mut tracked_memory = FaultTrackingMemory::new(memory);
            let step_result = interpreter.step(&mut tracked_memory);
            (step_result, tracked_memory.fault())
        };
        match step_result {
            Ok(()) => self
                .scheduler
                .save_interpreter_state(thread_id, interpreter)
                .map_err(KernelExecutionError::Kernel),
            Err(PpcError::Memory(_) | PpcError::AddressSpace(_)) if memory_fault.is_some() => {
                let fault = memory_fault.expect("guarded memory fault");
                interpreter.raise_data_storage_exception(
                    interpreter.state.pc,
                    fault.address.0,
                    fault.access,
                );
                if interpreter.enter_pending_exception().is_none() {
                    self.scheduler
                        .save_interpreter_state(thread_id, interpreter)
                        .map_err(KernelExecutionError::Kernel)?;
                    return Err(KernelExecutionError::Kernel(KernelError::InvalidParameter));
                }
                self.scheduler
                    .save_interpreter_state(thread_id, interpreter)
                    .map_err(KernelExecutionError::Kernel)
            }
            Err(PpcError::SystemCall { pc, level }) => {
                let before = self.cooperative.active().then(|| interpreter.state.clone());
                let syscall_id = match resolve_syscall(pc, level) {
                    Ok(syscall_id) => syscall_id,
                    Err(status) => {
                        self.scheduler
                            .save_interpreter_state(thread_id, interpreter)
                            .map_err(KernelExecutionError::Kernel)?;
                        return Err(KernelExecutionError::Status(status));
                    }
                };
                self.complete_ppc_trap_for_thread(
                    &mut interpreter.state,
                    thread_id,
                    pc,
                    level,
                    syscall_id,
                )
                .map_err(KernelExecutionError::Status)?;
                if self.cooperative.take_retry(thread_id) {
                    // The call would block: run it again from the `sc` once the thread is
                    // scheduled next, and let the other guest threads have the CPU meanwhile.
                    if let Some(before) = before {
                        interpreter.state = before;
                    }
                    self.scheduler
                        .save_interpreter_state(thread_id, interpreter)
                        .map_err(KernelExecutionError::Kernel)?;
                    self.scheduler
                        .yield_thread(thread_id)
                        .map_err(KernelExecutionError::Kernel)?;
                    return Ok(());
                }
                let credit = self.time_base_credit.swap(0, Ordering::AcqRel);
                interpreter.advance_time_base(credit);
                self.guest_ticks.fetch_add(credit, Ordering::AcqRel);
                if self.scheduler.thread(thread_id).is_some() {
                    self.scheduler
                        .save_interpreter_state(thread_id, interpreter)
                        .map_err(KernelExecutionError::Kernel)?;
                }
                Ok(())
            }
            Err(error @ PpcError::PendingException(_)) => {
                // The interpreter has already recorded the architectural event.
                // Enter its Xenon vector before saving the context so the next
                // quantum resumes at the guest exception handler, not at the
                // instruction that raised the event.
                if interpreter.enter_pending_exception().is_none() {
                    self.scheduler
                        .save_interpreter_state(thread_id, interpreter)
                        .map_err(KernelExecutionError::Kernel)?;
                    return Err(KernelExecutionError::Cpu(error));
                }
                self.scheduler
                    .save_interpreter_state(thread_id, interpreter)
                    .map_err(KernelExecutionError::Kernel)
            }
            Err(error) => {
                self.scheduler
                    .save_interpreter_state(thread_id, interpreter)
                    .map_err(KernelExecutionError::Kernel)?;
                Err(KernelExecutionError::Cpu(error))
            }
        }
    }
}

/// Coordinates one bounded execution round across all six Xenon processors.
pub struct XenonExecutionLoop {
    runtime: KernelRuntime,
    interpreters: [PpcInterpreter; XENON_HARDWARE_THREADS as usize],
    instruction_budget: usize,
}

impl XenonExecutionLoop {
    pub fn new(runtime: KernelRuntime, instruction_budget: usize) -> Result<Self, KernelError> {
        if instruction_budget == 0 {
            return Err(KernelError::InvalidParameter);
        }
        Ok(Self {
            runtime,
            interpreters: std::array::from_fn(|_| PpcInterpreter::default()),
            instruction_budget,
        })
    }

    pub fn runtime(&self) -> &KernelRuntime {
        &self.runtime
    }

    pub fn interpreter(&self, hardware_thread: u8) -> Option<&PpcInterpreter> {
        self.interpreters.get(hardware_thread as usize)
    }

    pub fn interpreter_mut(&mut self, hardware_thread: u8) -> Option<&mut PpcInterpreter> {
        self.interpreters.get_mut(hardware_thread as usize)
    }

    /// Asserts the external interrupt input for one Xenon hardware thread.
    pub fn request_external_interrupt(&mut self, hardware_thread: u8) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .request_external_interrupt();
        Ok(())
    }

    pub fn clear_external_interrupt(&mut self, hardware_thread: u8) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .clear_external_interrupt();
        Ok(())
    }

    pub fn request_system_reset(&mut self, hardware_thread: u8) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .request_system_reset();
        Ok(())
    }

    pub fn request_machine_check(&mut self, hardware_thread: u8) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .request_machine_check();
        Ok(())
    }

    pub fn request_performance_monitor_interrupt(
        &mut self,
        hardware_thread: u8,
    ) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .request_performance_monitor_interrupt();
        Ok(())
    }

    pub fn request_maintenance_interrupt(
        &mut self,
        hardware_thread: u8,
    ) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .request_maintenance_interrupt();
        Ok(())
    }

    pub fn request_thermal_interrupt(&mut self, hardware_thread: u8) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .request_thermal_interrupt();
        Ok(())
    }

    pub fn clear_thermal_interrupt(&mut self, hardware_thread: u8) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .clear_thermal_interrupt();
        Ok(())
    }

    pub fn advance_hypervisor_decrementer(
        &mut self,
        hardware_thread: u8,
        time_base_ticks: u32,
    ) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .advance_hypervisor_decrementer(time_base_ticks);
        Ok(())
    }

    pub fn request_trace_exception(&mut self, hardware_thread: u8) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .request_trace_exception();
        Ok(())
    }

    pub fn set_instruction_address_breakpoint(
        &mut self,
        hardware_thread: u8,
        address: Option<u32>,
    ) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .set_instruction_address_breakpoint(address);
        Ok(())
    }

    /// Advances a hardware thread's DEC register by elapsed time-base ticks.
    pub fn advance_decrementer(
        &mut self,
        hardware_thread: u8,
        time_base_ticks: u32,
    ) -> Result<(), KernelError> {
        self.interpreter_mut(hardware_thread)
            .ok_or(KernelError::InvalidParameter)?
            .advance_decrementer(time_base_ticks);
        Ok(())
    }

    /// Runs one scheduler round in hardware-thread order, persisting every
    /// selected guest context through the runtime's trap/exception dispatcher.
    pub fn run_round<R>(
        &mut self,
        resolve_syscall: R,
    ) -> Result<[Option<(ThreadId, usize)>; XENON_HARDWARE_THREADS as usize], KernelExecutionError>
    where
        R: FnMut(u8, u32, u8) -> Result<u32, NtStatus>,
    {
        self.runtime.run_guest_quanta_all_processors(
            &mut self.interpreters,
            self.instruction_budget,
            resolve_syscall,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn nt_free_virtual_memory_decommits_partial_range_without_losing_neighbors() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(7, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x10000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        runtime
            .processes
            .reserve_memory(process_id, Some(GuestAddress(0x20000)), 0x4000, 0x1000)
            .unwrap();
        runtime
            .processes
            .commit_reserved_memory(
                process_id,
                GuestAddress(0x20000),
                0x4000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        runtime
            .processes
            .write_memory(process_id, GuestAddress(0x20000), 0xDEAD_BEEF)
            .unwrap();
        runtime
            .processes
            .write_memory(process_id, GuestAddress(0x23000), 0xAABB_CCDD)
            .unwrap();
        runtime
            .processes
            .write_memory(process_id, GuestAddress(0x10000), 0x21000)
            .unwrap();
        runtime
            .processes
            .write_memory(process_id, GuestAddress(0x10004), 0x2000)
            .unwrap();
        let export = runtime
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("NtFreeVirtualMemory".to_owned()),
            )
            .unwrap();
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id: 0,
                },
                export.syscall_id,
                &[0x10000, 0x10004, 0x4000, 0],
            ),
            Ok(0)
        );
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x20000)),
            Ok(0xDEAD_BEEF)
        );
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x23000)),
            Ok(0xAABB_CCDD)
        );
        assert!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x21000))
                .is_err()
        );
        runtime
            .processes
            .commit_reserved_memory(
                process_id,
                GuestAddress(0x21000),
                0x2000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x21000)),
            Ok(0)
        );
    }

    #[test]
    fn video_engine_queries_match_canary_without_claiming_gpu_initialization() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(8, 0x8200_0000, 0x8200_1000).unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        for (name, expected) in [
            ("VdInitializeEngines", 1_u64),
            ("VdShutdownEngines", 0),
            ("VdGetGraphicsAsicID", 0x11),
            ("VdEnableDisableClockGating", 0),
        ] {
            let export = runtime
                .modules
                .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(name.to_owned()))
                .unwrap();
            assert!(export.implemented);
            assert_eq!(
                runtime
                    .exports
                    .dispatch_syscall_with_context(context, export.syscall_id, &[]),
                Ok(expected),
                "{name}"
            );
        }
    }

    #[test]
    fn vd_query_video_mode_returns_xsdk_observed_1080p_profile() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(8, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xB000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let export = runtime
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("VdQueryVideoMode".to_owned()),
            )
            .unwrap();
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id: 0
                },
                export.syscall_id,
                &[0xB000],
            ),
            Ok(0)
        );
        let bytes = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0xB000), 48)
            .unwrap();
        let values: Vec<u32> = bytes
            .chunks_exact(4)
            .map(|chunk| u32::from_be_bytes(chunk.try_into().unwrap()))
            .collect();
        assert_eq!(
            values,
            [
                1920,
                1080,
                0,
                1,
                1,
                59.94_f32.to_bits(),
                1,
                0x94,
                1,
                0,
                0,
                0,
            ]
        );
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id: 0
                },
                export.syscall_id,
                &[0xC000],
            ),
            Err(STATUS_INVALID_PARAMETER)
        );
    }

    #[test]
    fn video_engine_handoff_preserves_explicit_xsdk_display_profile() {
        // The runtime installs a documented XSDK compatibility profile at
        // title entry. VdInitializeEngines changes command-processor ownership
        // only; it does not create or alter the display profile.
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(9, 0x8200_0000, 0x8200_1000).unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        const VIEWPORT: u32 = crate::gpu::XENON_GPU_MMIO_BASE + 0x1961 * 4;
        const LUT: u32 = crate::gpu::XENON_GPU_MMIO_BASE + 0x1928 * 4;
        const FLIP: u32 = crate::gpu::XENON_GPU_MMIO_BASE + 0x183B * 4;
        let gpu = runtime.guest_gpu_state();
        for (name, expected) in [("VdInitializeEngines", 1_u64), ("VdShutdownEngines", 0_u64)] {
            let export = runtime
                .modules
                .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(name.to_owned()))
                .unwrap();
            let arguments = if name == "VdInitializeEngines" {
                // XSDK call shape: flags, shutdown callback, callback argument,
                // PFP microcode, and ME microcode. NULL microcode is valid.
                vec![0x4F81_0000, 0x8200_0200, 0, 0, 0]
            } else {
                Vec::new()
            };
            assert_eq!(
                runtime.exports.dispatch_syscall_with_context(
                    context,
                    export.syscall_id,
                    &arguments
                ),
                Ok(expected)
            );
            let expected_owner = if name == "VdInitializeEngines" {
                crate::gpu::GpuCommandProcessorOwner::GuestTitle
            } else {
                crate::gpu::GpuCommandProcessorOwner::System
            };
            assert_eq!(gpu.snapshot().command_processor_owner, expected_owner);
            // Ownership handoff leaves the explicit viewport profile intact;
            // LUT/flip remain idle until the guest issues their MMIO requests.
            assert_eq!(
                gpu.read_mmio_bytes(VIEWPORT, 4).unwrap(),
                0x0280_01E0_u32.to_be_bytes()
            );
            for register in [LUT, FLIP] {
                assert_eq!(gpu.read_mmio_bytes(register, 4).unwrap(), [0; 4]);
            }
            assert_eq!(gpu.snapshot().writeback, None);
        }

        // Positive: export dispatch chronology is observed, not interpreted
        // as completed hardware ownership transfer or bootstrap.
        assert_eq!(
            gpu.video_engine_requests(),
            vec!["VdInitializeEngines", "VdShutdownEngines"]
        );

        // Positive: a distinct guest-originated register write really is
        // visible across the shared GPU state. It is not boot initialization.
        runtime
            .processes
            .write_memory(process_id, GuestAddress(VIEWPORT), 0x0280_01E0)
            .unwrap();
        assert_eq!(
            gpu.read_mmio_bytes(VIEWPORT, 4).unwrap(),
            0x0280_01E0_u32.to_be_bytes()
        );
        assert_eq!(gpu.read_mmio_bytes(LUT, 4).unwrap(), [0; 4]);
        assert_eq!(gpu.read_mmio_bytes(FLIP, 4).unwrap(), [0; 4]);
        assert_eq!(gpu.snapshot().writeback, None);
    }

    #[test]
    fn video_engine_bootstrap_request_observations_start_empty_and_preserve_display_profile() {
        let runtime = KernelRuntime::new().unwrap();
        let gpu = runtime.guest_gpu_state();
        assert!(gpu.video_engine_requests().is_empty());
        let pid = runtime
            .create_process(10, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let context = KernelCallContext {
            process_id: pid,
            thread_id: 0,
        };
        for name in ["VdInitializeEngines", "VdInitializeEngines"] {
            let export = runtime
                .modules
                .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(name.to_owned()))
                .unwrap();
            assert_eq!(
                runtime
                    .exports
                    .dispatch_syscall_with_context(context, export.syscall_id, &[]),
                Ok(1)
            );
        }
        assert_eq!(
            gpu.video_engine_requests(),
            vec!["VdInitializeEngines", "VdInitializeEngines"]
        );
        assert_eq!(
            gpu.snapshot().command_processor_owner,
            crate::gpu::GpuCommandProcessorOwner::GuestTitle
        );
        assert_eq!(
            gpu.read_mmio_bytes(crate::gpu::XENON_GPU_MMIO_BASE + 0x1961 * 4, 4)
                .unwrap(),
            0x0280_01E0_u32.to_be_bytes()
        );
        assert_eq!(gpu.snapshot().writeback, None);
    }

    #[test]
    fn gpu_mmio_is_shared_across_guest_processes_and_accessible_to_powerpc_loads() {
        let runtime = KernelRuntime::new().unwrap();
        let first = runtime
            .create_process(11, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let second = runtime
            .create_process(12, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let register = GuestAddress(0x7FC8_07D4);
        assert_eq!(runtime.processes.read_memory(first, register), Ok(0));
        runtime
            .processes
            .write_memory(first, register, 0x1234_5678)
            .unwrap();
        assert_eq!(
            runtime.processes.read_memory(second, register),
            Ok(0x1234_5678)
        );
        assert_eq!(
            runtime.guest_gpu_state().read_mmio_bytes(register.0, 4),
            Ok(vec![0x12, 0x34, 0x56, 0x78])
        );
        assert!(
            runtime
                .processes
                .read_guest_bytes(first, GuestAddress(0x7FC8_FFFF), 4)
                .is_err()
        );
    }

    #[test]
    fn video_system_command_buffer_stub_writes_canary_sentinel_layout() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime
            .create_process(10, 0x8200_0000, 0x8200_1000)
            .unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x10000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let export = runtime
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("VdGetSystemCommandBuffer".to_owned()),
            )
            .unwrap();
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id: 0,
                },
                export.syscall_id,
                &[0x10000, 0x10200],
            ),
            Ok(0)
        );
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x10000)),
            Ok(0xBEEF_0000)
        );
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x10200)),
            Ok(0xBEEF_0001)
        );
        let bytes = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x10004), 0x90)
            .unwrap();
        assert!(bytes.iter().all(|value| *value == 0));
    }

    #[test]
    fn video_ring_export_records_guest_physical_ring_after_allocation() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(9, 0x8200_0000, 0x8200_1000).unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let resolve = |name: &str| {
            runtime
                .modules
                .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(name.to_owned()))
                .unwrap()
                .syscall_id
        };
        let virtual_address = runtime
            .exports
            .dispatch_syscall_with_context(
                context,
                resolve("MmAllocatePhysicalMemoryEx"),
                &[0, 0x10000, 0x2000_0404, 0, u32::MAX as u64, 0x10000],
            )
            .unwrap();
        let offset = runtime
            .exports
            .dispatch_syscall_with_context(
                context,
                resolve("MmGetPhysicalAddress"),
                &[virtual_address],
            )
            .unwrap();
        assert_eq!(offset, 0);
        // The reference command processor clears the complete primary ring
        // on initialization; seed it first so the export's effect is tested.
        runtime
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0xA000_0000),
                &vec![0xA5; 32 * 1024],
            )
            .unwrap();
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                context,
                resolve("VdInitializeRingBuffer"),
                &[offset, 12],
            ),
            Ok(0)
        );
        let cleared = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0xA000_0000), 32 * 1024)
            .unwrap();
        assert!(cleared.iter().all(|byte| *byte == 0));
        let ring = runtime.guest_gpu_state().snapshot().ring.unwrap();
        assert_eq!(ring.physical_base, 0);
        assert_eq!(ring.size_bytes, 32768);
    }

    #[test]
    fn video_rptr_writeback_export_requires_mapped_writable_physical_word() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime
            .create_process(14, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        for (address, permissions) in [
            (0xA001_0000, MemoryPermissions::READ_WRITE),
            (0xA002_0000, MemoryPermissions::READ_ONLY),
        ] {
            runtime
                .processes
                .map_memory(process_id, GuestAddress(address), 0x1000, permissions)
                .unwrap();
        }
        runtime
            .processes
            .write_memory(process_id, GuestAddress(0xA001_0000), 0xFEED_CAFE)
            .unwrap();
        let export = runtime
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("VdEnableRingBufferRPtrWriteBack".to_owned()),
            )
            .unwrap();
        let invoke = |physical: u32, block_log2: u32| {
            runtime.exports.dispatch_syscall_with_context(
                context,
                export.syscall_id,
                &[u64::from(physical), u64::from(block_log2)],
            )
        };

        assert_eq!(invoke(0x10000, 6), Ok(0));
        let configured = runtime.guest_gpu_state().snapshot().writeback.unwrap();
        assert_eq!(configured.physical_address, 0x10000);
        assert_eq!(configured.block_size_log2, 6);
        assert_eq!(configured.update_frequency_dwords, 16);
        // Enabling writeback registers the destination; it does not fake an
        // initial read pointer or otherwise mutate guest memory.
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0xA001_0000)),
            Ok(0xFEED_CAFE)
        );

        for (physical, block_log2) in [
            (0x10002, 6),     // CP_RB_RPTR_ADDR alignment
            (0x20000, 6),     // mapped, but read-only
            (0x30000, 6),     // unmapped
            (0x2000_0000, 6), // outside the GPU physical aperture
            (0x10000, 20),    // RB_BLKSZ exceeds the supported field
        ] {
            assert_eq!(invoke(physical, block_log2), Err(STATUS_INVALID_PARAMETER));
            assert_eq!(
                runtime.guest_gpu_state().snapshot().writeback,
                Some(configured)
            );
        }
    }

    #[test]
    fn guest_gpu_mmio_kick_executes_known_pm4_prefix_without_fake_fence() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime
            .create_process(13, 0x8200_0000, 0x8200_1000)
            .unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA000_0000),
                0x10000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA001_0000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let gpu = runtime.guest_gpu_state();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let mut words = vec![0xC011_4800];
        words.extend([0_u32; 18]);
        words.extend([0x0000_0800, 0x1234_5678, 0x8000_0000]);
        words.extend([0xC000_3B00, 0, 0xC000_2B00, 0]);
        for (i, value) in words.iter().copied().enumerate() {
            runtime
                .processes
                .write_memory(
                    process_id,
                    GuestAddress(0xA000_0000 + (i as u32) * 4),
                    value,
                )
                .unwrap();
        }
        runtime
            .processes
            .write_memory(
                process_id,
                GuestAddress(crate::gpu::XENON_GPU_MMIO_BASE + 0x01C5 * 4),
                words.len() as u32,
            )
            .unwrap();
        let progress = gpu.command_progress();
        assert_eq!(progress.read_index, 24);
        assert_eq!(progress.packets_executed, 4);
        assert_eq!(progress.last_invalidation_mask, Some(0));
        assert_eq!(
            progress.stalled,
            Some(crate::gpu::GpuCommandBlocker::UnsupportedPacket {
                read_index: 24,
                header: 0xC000_2B00,
            })
        );
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0xA001_0000)),
            Ok(24)
        );
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0xA001_0020)),
            Ok(0)
        );
    }

    #[test]
    fn mmio_point_draw_reaches_exclusive_physical_backend_but_keeps_rptr_and_fence() {
        use crate::gpu::{
            GpuCommandBlocker, GpuDrawBackend, GpuDrawBackendError, GpuDrawCommand,
            GuestGpuSnapshot,
        };
        use crate::physical_memory::GuestPhysicalMemory;
        use std::sync::atomic::{AtomicBool, Ordering};

        struct RejectPoint(std::sync::Arc<AtomicBool>);
        impl GpuDrawBackend for RejectPoint {
            fn execute_draw(
                &self,
                _: &GpuDrawCommand,
                _: &[u32],
                _: &[u32],
                _: &[u32],
                _: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                panic!("point draw must enter the exclusive physical backend");
            }

            fn execute_draw_with_physical_memory_and_rptr(
                &self,
                draw: &GpuDrawCommand,
                _: &[u32],
                _: &[u32],
                indices: &[u32],
                _: &[u32],
                memory: &mut GuestPhysicalMemory<'_>,
                _: &GuestGpuSnapshot,
                next_read_index: u32,
            ) -> Result<(), GpuDrawBackendError> {
                assert_eq!(draw.primitive_type, 1);
                assert_eq!(indices, &[0]);
                assert_eq!(next_read_index, 2);
                assert_eq!(memory.read_u32_be(0), Ok(0xC000_3600));
                self.0.store(true, Ordering::SeqCst);
                Err(GpuDrawBackendError::UnsupportedPrimitive)
            }
        }
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime
            .create_process(23, 0x8200_0000, 0x8200_1000)
            .unwrap();
        for (address, length) in [(0xA000_0000, 0x10000), (0xA001_0000, 0x1000)] {
            runtime
                .processes
                .map_memory(
                    process_id,
                    GuestAddress(address),
                    length,
                    MemoryPermissions::READ_WRITE,
                )
                .unwrap();
        }
        let gpu = runtime.guest_gpu_state();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let seen = std::sync::Arc::new(AtomicBool::new(false));
        gpu.set_draw_backend(Some(std::sync::Arc::new(RejectPoint(seen.clone()))));
        runtime
            .processes
            .write_memory(process_id, GuestAddress(0xA000_0000), 0xC000_3600)
            .unwrap();
        runtime
            .processes
            .write_memory(process_id, GuestAddress(0xA000_0004), 0x0001_0081)
            .unwrap();
        runtime
            .processes
            .write_memory(
                process_id,
                GuestAddress(crate::gpu::XENON_GPU_MMIO_BASE + 0x01C5 * 4),
                2,
            )
            .unwrap();
        assert!(seen.load(Ordering::SeqCst));
        assert_eq!(gpu.command_progress().read_index, 0);
        assert_eq!(
            gpu.command_progress().pending_draw.unwrap().primitive_type,
            1
        );
        assert_eq!(
            gpu.command_progress().stalled,
            Some(GpuCommandBlocker::DrawBackendRejected {
                read_index: 0,
                header: 0xC000_3600,
                error: GpuDrawBackendError::UnsupportedPrimitive,
            })
        );
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0xA001_0000)),
            Ok(0)
        );
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0xA001_0020)),
            Ok(0)
        );
    }

    #[test]
    fn video_ring_rejects_region_smaller_than_xenon_eight_byte_unit_span() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime
            .create_process(12, 0x8200_0000, 0x8200_1000)
            .unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA001_0000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let export = runtime
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("VdInitializeRingBuffer".to_owned()),
            )
            .unwrap();
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id: 0,
                },
                export.syscall_id,
                &[0x10000, 12],
            ),
            Err(STATUS_INVALID_PARAMETER)
        );
        assert!(runtime.guest_gpu_state().snapshot().ring.is_none());
    }

    #[test]
    fn physical_memory_allocates_64k_guest_region_and_can_release() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(5, 0x8200_0000, 0x8200_1000).unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let resolve = |name: &str| {
            runtime
                .modules
                .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(name.to_owned()))
                .unwrap()
                .syscall_id
        };
        let address = runtime
            .exports
            .dispatch_syscall_with_context(
                context,
                resolve("MmAllocatePhysicalMemoryEx"),
                &[0, 0x10000, 0x2000_0404, 0, u32::MAX as u64, 0x10000],
            )
            .unwrap() as u32;
        assert!((0xA000_0000..0xB000_0000).contains(&address));
        assert_eq!(address & 0xFFFF, 0);
        runtime
            .processes
            .write_memory(process_id, GuestAddress(address), 0x1234_5678)
            .unwrap();
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                context,
                resolve("MmQueryAllocationSize"),
                &[address as u64],
            ),
            Ok(0x10000)
        );
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                context,
                resolve("MmQueryAddressProtect"),
                &[address as u64],
            ),
            Ok(0x2000_0404)
        );
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                context,
                resolve("MmGetPhysicalAddress"),
                &[address as u64 + 0x200],
            ),
            Ok((address - 0xA000_0000 + 0x200) as u64)
        );
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                context,
                resolve("MmFreePhysicalMemory"),
                &[0, address as u64],
            ),
            Ok(0)
        );
        assert!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(address))
                .is_err()
        );
    }

    #[test]
    fn xam_timezone_information_has_xbox_172_byte_layout() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x4000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let export = runtime
            .modules
            .resolve(
                "xam.xex",
                &KernelImportSymbol::Name("GetTimeZoneInformation".to_owned()),
            )
            .unwrap();
        assert!(export.implemented);
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id: 0,
                },
                export.syscall_id,
                &[0x4000],
            ),
            Ok(0)
        );
        let bytes = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x4000), 172)
            .unwrap();
        assert_eq!(&bytes[..4], &[0, 0, 0, 0]); // bias UTC
        assert_eq!(&bytes[4..12], &[0, 85, 0, 84, 0, 67, 0, 0]);
        assert_eq!(&bytes[88..96], &[0, 85, 0, 84, 0, 67, 0, 0]);
        assert!(bytes[68..88].iter().all(|value| *value == 0));
        assert!(bytes[152..172].iter().all(|value| *value == 0));
    }

    #[test]
    fn xam_launch_data_size_reports_not_found_and_zero_for_direct_launch() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(3, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x5000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        runtime
            .processes
            .write_memory(process_id, GuestAddress(0x5000), 32)
            .unwrap();
        let export = runtime
            .modules
            .resolve(
                "xam.xex",
                &KernelImportSymbol::Name("XamLoaderGetLaunchDataSize".to_owned()),
            )
            .unwrap();
        assert!(export.implemented);
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id: 0,
                },
                export.syscall_id,
                &[0x5000],
            ),
            Ok(0x490)
        );
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x5000)),
            Ok(0)
        );
    }

    #[test]
    fn xam_input_get_state_reports_disconnected_without_fabricating_input() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(4, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x6000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        runtime
            .processes
            .write_memory(process_id, GuestAddress(0x6000), 0xA5A5_5A5A)
            .unwrap();

        let export = runtime
            .modules
            .resolve("xam.xex", &KernelImportSymbol::Ordinal(0x0191))
            .unwrap();
        assert_eq!(export.name, "XamInputGetState");
        assert!(export.implemented);
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        assert_eq!(
            runtime.exports.dispatch_syscall_with_context(
                context,
                export.syscall_id,
                &[0, 0, 0x6000],
            ),
            Ok(0x48F)
        );
        assert_eq!(
            runtime
                .exports
                .dispatch_syscall_with_context(context, export.syscall_id, &[0, 0, 0],),
            Ok(0x48F)
        );
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x6000)),
            Ok(0xA5A5_5A5A)
        );
    }

    #[test]
    fn nt_create_file_dispatches_xsdk_ansi_object_attributes() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let name = b"game:\\xsdk.log";
        let mut attributes = [0_u8; 12];
        attributes[0..4].copy_from_slice(&0xFFFF_FFFDu32.to_be_bytes());
        attributes[4..8].copy_from_slice(&0x2120u32.to_be_bytes());
        let mut ansi = [0_u8; 8];
        ansi[..2].copy_from_slice(&(name.len() as u16).to_be_bytes());
        ansi[2..4].copy_from_slice(&((name.len() + 1) as u16).to_be_bytes());
        ansi[4..8].copy_from_slice(&0x2200u32.to_be_bytes());
        for (address, bytes) in [
            (0x2100, attributes.as_slice()),
            (0x2120, ansi.as_slice()),
            (0x2200, name.as_slice()),
        ] {
            runtime
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), bytes)
                .unwrap();
        }
        let descriptor = runtime
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("NtCreateFile".to_owned()),
            )
            .unwrap();
        assert!(descriptor.implemented);
        let invoke = |disposition: u64| {
            runtime.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id: 0,
                },
                descriptor.syscall_id,
                &[0x2150, 0x4010_0000, 0x2100, 0x2140, 0, 0x80, 3, disposition],
            )
        };
        assert_eq!(invoke(1), Err(0xC000_0034u32 as i32)); // absent file
        assert_eq!(invoke(5), Ok(0)); // FILE_OVERWRITE_IF
        let handle = runtime
            .processes
            .read_memory(process_id, GuestAddress(0x2150))
            .unwrap();
        assert!(handle & 0xFF00_0000 == 0xF100_0000);
        let status = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x2140), 8)
            .unwrap();
        assert_eq!(status, [0, 0, 0, 0, 0, 0, 0, 2]); // FILE_CREATED
        assert_eq!(runtime.vfs.close(process_id, handle), Ok(()));
    }

    #[test]
    fn nt_file_io_honors_explicit_offsets_and_reports_information() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        runtime
            .mount_guest_virtual_file("game:\\media\\data.bin", (0..100).collect())
            .unwrap();
        let name = b"game:\\media\\data.bin";
        let mut attributes = [0_u8; 12];
        attributes[4..8].copy_from_slice(&0x2120u32.to_be_bytes());
        let mut ansi = [0_u8; 8];
        ansi[..2].copy_from_slice(&(name.len() as u16).to_be_bytes());
        ansi[2..4].copy_from_slice(&((name.len() + 1) as u16).to_be_bytes());
        ansi[4..8].copy_from_slice(&0x2200u32.to_be_bytes());
        for (address, bytes) in [
            (0x2100, attributes.as_slice()),
            (0x2120, ansi.as_slice()),
            (0x2200, name.as_slice()),
        ] {
            runtime
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), bytes)
                .unwrap();
        }
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let id = |export: &str| {
            runtime
                .modules
                .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(export.to_owned()))
                .unwrap()
                .syscall_id
        };
        let call = |export: &str, arguments: &[u64]| {
            runtime
                .exports
                .dispatch_syscall_with_context(context, id(export), arguments)
        };
        assert_eq!(
            call(
                "NtCreateFile",
                &[0x2150, 0xC000_0000, 0x2100, 0x2140, 0, 0x80, 3, 1]
            ),
            Ok(0)
        );
        let handle = u64::from(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x2150))
                .unwrap(),
        );
        // Read 4 bytes at explicit offset 40.
        runtime
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x2300), &40_i64.to_be_bytes())
            .unwrap();
        assert_eq!(
            call("NtReadFile", &[handle, 0, 0, 0, 0x2140, 0x2400, 4, 0x2300]),
            Ok(0)
        );
        assert_eq!(
            runtime
                .processes
                .read_guest_bytes(process_id, GuestAddress(0x2400), 4)
                .unwrap(),
            [40, 41, 42, 43]
        );
        // FileStandardInformation: end of file 100, allocation rounded to 4096.
        assert_eq!(
            call("NtQueryInformationFile", &[handle, 0x2140, 0x2500, 24, 5]),
            Ok(0)
        );
        let standard = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x2500), 24)
            .unwrap();
        assert_eq!(&standard[..8], &4096_i64.to_be_bytes());
        assert_eq!(&standard[8..16], &100_i64.to_be_bytes());
        // FilePositionInformation reflects the read; setting it moves the next read.
        assert_eq!(
            call("NtQueryInformationFile", &[handle, 0x2140, 0x2600, 8, 14]),
            Ok(0)
        );
        assert_eq!(
            runtime
                .processes
                .read_guest_bytes(process_id, GuestAddress(0x2600), 8)
                .unwrap(),
            44_i64.to_be_bytes()
        );
        runtime
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x2610), &98_i64.to_be_bytes())
            .unwrap();
        assert_eq!(
            call("NtSetInformationFile", &[handle, 0x2140, 0x2610, 8, 14]),
            Ok(0)
        );
        assert_eq!(
            call("NtReadFile", &[handle, 0, 0, 0, 0x2140, 0x2400, 16, 0]),
            Ok(0)
        );
        let status = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x2140), 8)
            .unwrap();
        assert_eq!(status, [0, 0, 0, 0, 0, 0, 0, 2]); // only bytes 98 and 99 remain
        // Reading at end of file is STATUS_END_OF_FILE; unknown classes are refused.
        assert_eq!(
            call("NtReadFile", &[handle, 0, 0, 0, 0x2140, 0x2400, 16, 0]),
            Err(0xC000_0011u32 as i32)
        );
        assert_eq!(
            call("NtQueryInformationFile", &[handle, 0x2140, 0x2500, 64, 99]),
            Err(STATUS_NOT_SUPPORTED)
        );
        // A buffer smaller than the structure is a length mismatch.
        assert_eq!(
            call("NtQueryInformationFile", &[handle, 0x2140, 0x2500, 4, 5]),
            Err(0xC000_0004u32 as i32)
        );
        // A supplied event is signaled once the transfer completes; an APC routine is refused.
        let event = runtime.objects.create_event(true, false, None).unwrap();
        runtime
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x2610), &10_i64.to_be_bytes())
            .unwrap();
        call("NtSetInformationFile", &[handle, 0x2140, 0x2610, 8, 14]).unwrap();
        assert_eq!(runtime.objects.signal_state(event), Ok(0));
        assert_eq!(
            call(
                "NtReadFile",
                &[handle, u64::from(event), 0, 0, 0x2140, 0x2400, 2, 0]
            ),
            Ok(0)
        );
        assert_eq!(runtime.objects.signal_state(event), Ok(1));
        // Like Canary, a completion routine without an APC context queues nothing.
        assert_eq!(
            call(
                "NtReadFile",
                &[handle, 0, 0x8200_0000, 0, 0x2140, 0x2400, 2, 0]
            ),
            Ok(0)
        );
        assert_eq!(call("NtClose", &[handle]), Ok(0));
    }

    #[test]
    fn nt_query_directory_file_enumerates_one_entry_per_call() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        for (name, size) in [("game:\\data\\a.bin", 7), ("game:\\data\\b.txt", 9)] {
            runtime
                .mount_guest_virtual_file(name, vec![1; size])
                .unwrap();
        }
        let name = b"game:\\data\\";
        let mut attributes = [0_u8; 12];
        attributes[4..8].copy_from_slice(&0x2120u32.to_be_bytes());
        let mut ansi = [0_u8; 8];
        ansi[..2].copy_from_slice(&(name.len() as u16).to_be_bytes());
        ansi[2..4].copy_from_slice(&((name.len() + 1) as u16).to_be_bytes());
        ansi[4..8].copy_from_slice(&0x2200u32.to_be_bytes());
        let pattern = b"*.txt";
        let mut pattern_header = [0_u8; 8];
        pattern_header[..2].copy_from_slice(&(pattern.len() as u16).to_be_bytes());
        pattern_header[2..4].copy_from_slice(&(pattern.len() as u16).to_be_bytes());
        pattern_header[4..8].copy_from_slice(&0x2280u32.to_be_bytes());
        for (address, bytes) in [
            (0x2100, attributes.as_slice()),
            (0x2120, ansi.as_slice()),
            (0x2200, name.as_slice()),
            (0x2270, pattern_header.as_slice()),
            (0x2280, pattern.as_slice()),
        ] {
            runtime
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), bytes)
                .unwrap();
        }
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let id = |export: &str| {
            runtime
                .modules
                .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(export.to_owned()))
                .unwrap()
                .syscall_id
        };
        let call = |export: &str, arguments: &[u64]| {
            runtime
                .exports
                .dispatch_syscall_with_context(context, id(export), arguments)
        };
        assert_eq!(
            call(
                "NtCreateFile",
                &[0x2150, 0x8000_0000, 0x2100, 0x2140, 0, 0x80, 3, 1]
            ),
            Ok(0)
        );
        let handle = u64::from(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x2150))
                .unwrap(),
        );
        let query = |pattern: u64, restart: u64| {
            call(
                "NtQueryDirectoryFile",
                &[handle, 0, 0, 0, 0x2140, 0x2400, 256, 1, pattern, restart],
            )
        };
        // Unfiltered: a.bin then b.txt then no more files.
        assert_eq!(query(0, 1), Ok(0));
        let entry = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x2400), 64 + 5)
            .unwrap();
        assert_eq!(&entry[40..48], &7_i64.to_be_bytes());
        assert_eq!(&entry[56..60], &0x80_u32.to_be_bytes());
        assert_eq!(&entry[60..64], &5_u32.to_be_bytes());
        assert_eq!(&entry[64..], b"a.bin");
        assert_eq!(query(0, 0), Ok(0));
        assert_eq!(query(0, 0), Err(0x8000_0006u32 as i32));
        // Pattern filter with restart skips a.bin.
        assert_eq!(query(0x2270, 1), Ok(0));
        let entry = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x2400), 64 + 5)
            .unwrap();
        assert_eq!(&entry[64..], b"b.txt");
        // Too-small buffer and unknown class are real errors.
        assert_eq!(
            call(
                "NtQueryDirectoryFile",
                &[handle, 0, 0, 0, 0x2140, 0x2400, 16, 1, 0, 1]
            ),
            Err(0xC000_0004u32 as i32)
        );
        assert_eq!(
            call(
                "NtQueryDirectoryFile",
                &[handle, 0, 0, 0, 0x2140, 0x2400, 256, 3, 0, 1]
            ),
            Err(STATUS_NOT_SUPPORTED)
        );
        assert_eq!(call("NtClose", &[handle]), Ok(0));
    }

    #[test]
    fn xam_input_reports_state_capabilities_keystrokes_and_vibration() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let call = |export: &str, arguments: &[u64]| {
            let id = runtime
                .modules
                .resolve("xam.xex", &KernelImportSymbol::Name(export.to_owned()))
                .unwrap()
                .syscall_id;
            runtime
                .exports
                .dispatch_syscall_with_context(context, id, arguments)
        };
        let read = |address: u32, length: usize| {
            runtime
                .processes
                .read_guest_bytes(process_id, GuestAddress(address), length)
                .unwrap()
        };
        // No controller: every entry point reports ERROR_DEVICE_NOT_CONNECTED.
        for export in [
            "XamInputGetState",
            "XamInputGetCapabilities",
            "XamInputGetKeystroke",
        ] {
            assert_eq!(call(export, &[0, 0, 0x2000]), Ok(0x48F), "{export}");
        }
        runtime.set_gamepad_input(crate::input::PadInput {
            buttons: 0x0010,
            right_trigger: 0x80,
            thumb_ly: -1,
            ..Default::default()
        });
        assert_eq!(call("XamInputGetState", &[0, 0, 0x2000]), Ok(0));
        assert_eq!(read(0x2000, 8), [0, 0, 0, 1, 0, 0x10, 0, 0x80]);
        assert_eq!(&read(0x2000, 12)[10..12], &[0xFF, 0xFF]);
        assert_eq!(call("XamInputGetState", &[1, 0, 0x2000]), Ok(0x48F));
        assert_eq!(call("XamInputGetCapabilities", &[0, 0, 0x2100]), Ok(0));
        assert_eq!(read(0x2100, 2), [1, 1]);
        // The connect itself queues nothing; a later press queues one key-down.
        assert_eq!(call("XamInputGetKeystroke", &[0xFF, 0, 0x2200]), Ok(0x10D2));
        runtime.set_gamepad_input(crate::input::PadInput {
            buttons: 0x1010,
            right_trigger: 0x80,
            thumb_ly: -1,
            ..Default::default()
        });
        assert_eq!(call("XamInputGetKeystroke", &[0xFF, 0, 0x2200]), Ok(0));
        assert_eq!(read(0x2200, 8), [0x58, 0x00, 0, 0, 0, 1, 0, 0]);
        assert_eq!(call("XamInputGetKeystroke", &[0xFF, 0, 0x2200]), Ok(0x10D2));
        assert_eq!(call("XamInputGetState", &[0, 0, 0x2000]), Ok(0));
        assert_eq!(read(0x2000, 4), [0, 0, 0, 2]);
        // Vibration is recorded, not invented.
        runtime
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x2300), &[0x12, 0x34, 0xAB, 0xCD])
            .unwrap();
        assert_eq!(call("XamInputSetState", &[0, 0x2300]), Ok(0));
        assert_eq!(runtime.gamepad_vibration(), (0x1234, 0xABCD));
        runtime.set_gamepad_buttons(None);
        assert_eq!(call("XamInputSetState", &[0, 0x2300]), Ok(0x48F));
    }

    #[test]
    fn xaudio_render_driver_clients_submit_frames_the_host_can_drain() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x10000),
                0x4000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let call = |export: &str, arguments: &[u64]| {
            let id = runtime
                .modules
                .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(export.to_owned()))
                .unwrap()
                .syscall_id;
            runtime
                .exports
                .dispatch_syscall_with_context(context, id, arguments)
        };
        let mut callback = Vec::new();
        callback.extend_from_slice(&0x8200_2000_u32.to_be_bytes());
        callback.extend_from_slice(&0xABCD_u32.to_be_bytes());
        runtime
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x10000), &callback)
            .unwrap();
        assert_eq!(
            call("XAudioRegisterRenderDriverClient", &[0x10000, 0x10100]),
            Ok(0)
        );
        let handle = u64::from(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x10100))
                .unwrap(),
        );
        assert_eq!(handle, 0x4155_0000);
        let frame: Vec<u8> = (0..crate::apu::FRAME_SAMPLES * crate::apu::FRAME_CHANNELS)
            .flat_map(|index| (index as f32 / 8.0).to_bits().to_be_bytes())
            .collect();
        runtime
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x11000), &frame)
            .unwrap();
        assert_eq!(
            call("XAudioSubmitRenderDriverFrame", &[handle, 0x11000]),
            Ok(0)
        );
        assert_eq!(runtime.audio_frame_counts(), (1, 0));
        let frames = runtime.take_audio_frames();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0][16], 2.0);
        assert!(runtime.take_audio_frames().is_empty());
        assert_eq!(
            call("XAudioSubmitRenderDriverFrame", &[0x4155_0005, 0x11000]),
            Ok(0x8007_0057)
        );
        assert_eq!(call("XAudioUnregisterRenderDriverClient", &[handle]), Ok(0));
        assert_eq!(
            call("XAudioUnregisterRenderDriverClient", &[handle]),
            Ok(0x8007_0057)
        );
        assert_eq!(
            call("XAudioRegisterRenderDriverClient", &[0, 0x10100]),
            Ok(0x8007_0057)
        );
        // The console writes 0x00010001 for the default speaker configuration.
        assert_eq!(call("XAudioGetSpeakerConfig", &[0x10200]), Ok(0));
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x10200))
                .unwrap(),
            0x0001_0001
        );
        assert_eq!(call("XAudioGetSpeakerConfig", &[0]), Ok(0x8007_0057));
    }

    #[test]
    fn xam_user_exports_report_a_signed_out_user_until_a_profile_is_set() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let call = |export: &str, arguments: &[u64]| {
            let id = runtime
                .modules
                .resolve("xam.xex", &KernelImportSymbol::Name(export.to_owned()))
                .unwrap()
                .syscall_id;
            runtime
                .exports
                .dispatch_syscall_with_context(context, id, arguments)
        };
        let read = |address: u32, length: usize| {
            runtime
                .processes
                .read_guest_bytes(process_id, GuestAddress(address), length)
                .unwrap()
        };
        assert_eq!(call("XamUserGetSigninState", &[0]), Ok(0));
        assert_eq!(call("XamUserGetXUID", &[0, 1, 0x2000]), Ok(0x8007_0525));
        assert_eq!(call("XamUserGetName", &[0, 0x2100, 16]), Ok(0x525));
        runtime.set_user_profile(Some(UserProfile {
            gamertag: "Galiard".to_owned(),
            xuid: 0xE000_1234_5678_9ABC,
        }));
        assert_eq!(call("XamUserGetSigninState", &[0]), Ok(1));
        assert_eq!(call("XamUserGetSigninState", &[1]), Ok(0));
        assert_eq!(call("XamUserGetXUID", &[0, 1, 0x2000]), Ok(0));
        assert_eq!(read(0x2000, 8), 0xE000_1234_5678_9ABC_u64.to_be_bytes());
        assert_eq!(call("XamUserGetXUID", &[2, 1, 0x2000]), Ok(0x8007_0525));
        // Console-observed masks: 1 and 7 answer, 2 and 4 are refused.
        assert_eq!(call("XamUserGetXUID", &[0, 7, 0x2000]), Ok(0));
        assert_eq!(call("XamUserGetXUID", &[0, 2, 0x2000]), Ok(0x8007_0525));
        assert_eq!(call("XamUserGetXUID", &[0, 4, 0x2000]), Ok(0x8007_0525));
        assert_eq!(call("XamUserGetSigninInfo", &[0, 0, 0x2400]), Ok(0));
        let info = read(0x2400, 0x28);
        assert_eq!(&info[..8], &0xE000_1234_5678_9ABC_u64.to_be_bytes());
        assert_eq!(&info[0x0C..0x10], &1_u32.to_be_bytes());
        assert_eq!(&info[0x14..0x18], &0xFE_u32.to_be_bytes());
        assert_eq!(&info[0x18..0x20], b"Galiard\0");
        assert_eq!(call("XamUserGetSigninInfo", &[0, 1, 0x2400]), Ok(0));
        assert_eq!(read(0x2400, 8), [0; 8]);

        assert_eq!(call("XamUserGetName", &[0, 0x2100, 16]), Ok(0));
        assert_eq!(read(0x2100, 8), *b"Galiard\0");
        // A short buffer truncates but stays NUL-terminated.
        assert_eq!(call("XamUserGetName", &[0, 0x2200, 4]), Ok(0));
        assert_eq!(read(0x2200, 4), *b"Gal\0");
        assert_eq!(call("XamUserCheckPrivilege", &[0, 0xFB, 0x2300]), Ok(0));
        assert_eq!(read(0x2300, 1), [1]);
        runtime.set_user_profile(None);
        // Signed out: the console still fills 0xFE at +0x14 and fails the call.
        assert_eq!(
            call("XamUserGetSigninInfo", &[0, 0, 0x2400]),
            Ok(0x8007_0525)
        );
        assert_eq!(read(0x2414, 4), [0, 0, 0, 0xFE]);
        assert_eq!(call("XamUserGetSigninState", &[0]), Ok(0));
        assert_eq!(
            call("XamUserCheckPrivilege", &[0, 0xFB, 0x2300]),
            Ok(0x8007_0525)
        );
    }

    #[test]
    fn xam_get_execution_id_points_at_the_title_execution_info() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let id = runtime
            .modules
            .resolve(
                "xam.xex",
                &KernelImportSymbol::Name("XamGetExecutionId".to_owned()),
            )
            .unwrap()
            .syscall_id;
        let call = |arguments: &[u64]| {
            runtime
                .exports
                .dispatch_syscall_with_context(context, id, arguments)
        };
        assert_eq!(call(&[0x2000]), Ok(0x8000_4005));
        let info = crate::loader::XexExecutionInfo {
            media_id: 1,
            version: 2,
            base_version: 3,
            title_id: 0x4D53_07D1,
            platform: 4,
            executable_type: 5,
            disc_number: 1,
            disc_count: 1,
            savegame_id: 9,
        };
        runtime.set_execution_info(info).unwrap();
        assert_eq!(call(&[0]), Ok(0x8007_0057));
        assert_eq!(call(&[0x2000]), Ok(0));
        let pointer = runtime
            .processes
            .read_memory(process_id, GuestAddress(0x2000))
            .unwrap();
        let bytes = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(pointer), 24)
            .unwrap();
        assert_eq!(bytes, info.to_guest_bytes());
        assert_eq!(&bytes[12..16], &0x4D53_07D1_u32.to_be_bytes());
        // Updating reuses the same guest address.
        runtime
            .set_execution_info(crate::loader::XexExecutionInfo {
                title_id: 0x1234_5678,
                ..info
            })
            .unwrap();
        assert_eq!(call(&[0x2004]), Ok(0));
        assert_eq!(
            runtime
                .processes
                .read_memory(process_id, GuestAddress(0x2004))
                .unwrap(),
            pointer
        );
        assert_eq!(
            runtime
                .processes
                .read_guest_bytes(process_id, GuestAddress(pointer + 12), 4)
                .unwrap(),
            0x1234_5678_u32.to_be_bytes()
        );
    }

    #[test]
    fn xam_content_packages_follow_the_console_overlapped_protocol() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x2000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let call = |export: &str, arguments: &[u64]| {
            let id = runtime
                .modules
                .resolve("xam.xex", &KernelImportSymbol::Name(export.to_owned()))
                .unwrap()
                .syscall_id;
            runtime
                .exports
                .dispatch_syscall_with_context(context, id, arguments)
        };
        let word = |address: u32| {
            runtime
                .processes
                .read_memory(process_id, GuestAddress(address))
                .unwrap()
        };
        // XCONTENT_DATA at 0x2000: device 1, saved game (type 1), file name "slot1" at +264.
        let mut data = vec![0_u8; 308];
        data[0..4].copy_from_slice(&1_u32.to_be_bytes());
        data[4..8].copy_from_slice(&1_u32.to_be_bytes());
        data[264..269].copy_from_slice(b"slot1");
        for (address, bytes) in [(0x2000, data.as_slice()), (0x2200, b"save\0".as_slice())] {
            runtime
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), bytes)
                .unwrap();
        }
        let (overlapped, disposition, license) = (0x2300_u64, 0x2400_u64, 0x2404_u64);
        let create = |user: u64, flags: u64| {
            call(
                "XamContentCreateEx",
                &[
                    user,
                    0x2200,
                    0x2000,
                    flags,
                    disposition,
                    license,
                    0,
                    0,
                    overlapped,
                ],
            )
        };
        // The non-Ex export takes the overlapped pointer in the seventh argument.
        let create_plain = |user: u64, flags: u64| {
            call(
                "XamContentCreate",
                &[
                    user,
                    0x2200,
                    0x2000,
                    flags,
                    disposition,
                    license,
                    overlapped,
                ],
            )
        };
        assert_eq!(create_plain(0, 4), Ok(0x3E5));
        assert_eq!(word(0x2300), 0x65B);
        // User 0 without a profile: pending, then 0x65B with ERROR_NO_SUCH_USER as the extended error.
        assert_eq!(create(0, 4), Ok(0x3E5));
        assert_eq!(word(0x2300), 0x65B);
        assert_eq!(word(0x2318), 0x8007_0525);
        // User 0xFE needs no profile; a new package reports disposition 1, length 1.
        assert_eq!(create(0xFE, 4), Ok(0x3E5));
        assert_eq!((word(0x2300), word(0x2304), word(0x2400)), (0, 1, 1));
        assert_eq!(
            call("XamGetOverlappedResult", &[overlapped, 0x2500, 1]),
            Ok(0)
        );
        assert_eq!(word(0x2500), 1);
        let file = runtime
            .vfs
            .open(process_id, "save:\\probe.dat", 0x4000_0000, 2)
            .unwrap();
        runtime
            .vfs
            .write_at(process_id, file.handle, None, b"saved bytes")
            .unwrap();
        runtime.vfs.close(process_id, file.handle).unwrap();
        assert_eq!(call("XamContentFlush", &[0x2200, overlapped]), Ok(0x3E5));
        assert_eq!(word(0x2300), 0);
        // The root is taken until closed; closing twice fails with the not-found HRESULT.
        assert_eq!(create(0xFE, 3), Ok(0x3E5));
        assert_eq!(word(0x2300), 0x65B);
        assert_eq!(call("XamContentClose", &[0x2200, overlapped]), Ok(0x3E5));
        assert_eq!(word(0x2300), 0);
        assert_eq!(call("XamContentClose", &[0x2200, overlapped]), Ok(0x3E5));
        assert_eq!((word(0x2300), word(0x2318)), (0x65B, 0x8007_0002));
        // Reopen: the existing package is disposition 2 and the file is still there.
        assert_eq!(create(0xFE, 3), Ok(0x3E5));
        assert_eq!((word(0x2300), word(0x2304), word(0x2400)), (0, 2, 2));
        let file = runtime
            .vfs
            .open(process_id, "save:\\probe.dat", 0x8000_0000, 1)
            .unwrap();
        assert_eq!(
            runtime
                .vfs
                .read_at(process_id, file.handle, None, 64)
                .unwrap(),
            b"saved bytes"
        );
        runtime.vfs.close(process_id, file.handle).unwrap();
        assert_eq!(call("XamContentClose", &[0x2200, 0]), Ok(0));
        // OPEN_EXISTING of an absent package fails; a profile's saves live apart from the 0xFE ones.
        runtime.set_user_profile(Some(UserProfile {
            gamertag: "P".to_owned(),
            xuid: 0xE000_0000_0000_0001,
        }));
        assert_eq!(create(0, 3), Ok(0x3E5));
        assert_eq!((word(0x2300), word(0x2318)), (0x65B, 0x8007_0002));
        assert_eq!(create(0, 4), Ok(0x3E5));
        assert_eq!((word(0x2300), word(0x2400)), (0, 1));
        assert_eq!(call("XamContentClose", &[0x2200, 0]), Ok(0));
        // A pending overlapped answers ERROR_IO_INCOMPLETE and leaves the length alone.
        runtime
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x2300), &0x3E5_u32.to_be_bytes())
            .unwrap();
        runtime
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0x2500),
                &0xA5A5_A5A5_u32.to_be_bytes(),
            )
            .unwrap();
        assert_eq!(
            call("XamGetOverlappedResult", &[overlapped, 0x2500, 0]),
            Ok(0x3E4)
        );
        assert_eq!(word(0x2500), 0xA5A5_A5A5);
    }

    #[test]
    fn cooperative_waits_retry_instead_of_blocking_the_host() {
        let runtime = KernelRuntime::new().unwrap();
        runtime.set_cooperative_waits(true);
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 7,
        };
        let call = |export: &str, arguments: &[u64]| {
            let id = runtime
                .modules
                .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(export.to_owned()))
                .unwrap()
                .syscall_id;
            runtime
                .exports
                .dispatch_syscall_with_context(context, id, arguments)
        };
        let word = |address: u32| {
            runtime
                .processes
                .read_memory(process_id, GuestAddress(address))
                .unwrap()
        };
        // An auto-reset event, not signaled: (handle*, attributes*, type 1, initial 0).
        assert_eq!(call("NtCreateEvent", &[0x2000, 0, 1, 0]), Ok(0));
        let event = u64::from(word(0x2000));
        // Wait forever: this returns at once, asking for the call to be retried.
        assert_eq!(
            call("NtWaitForSingleObjectEx", &[event, 1, 0, 0]),
            Ok(0x102)
        );
        assert!(runtime.cooperative.take_retry(7));
        // Signaled by another thread meanwhile: the retry now succeeds and consumes it.
        assert_eq!(call("NtSetEvent", &[event, 0]), Ok(0));
        assert_eq!(call("NtWaitForSingleObjectEx", &[event, 1, 0, 0]), Ok(0));
        assert!(!runtime.cooperative.take_retry(7));
        // A 100 ms relative timeout (-1_000_000 in 100 ns units) counts guest ticks.
        runtime
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0x2100),
                &(-1_000_000_i64).to_be_bytes(),
            )
            .unwrap();
        assert_eq!(
            call("NtWaitForSingleObjectEx", &[event, 1, 0, 0x2100]),
            Ok(0x102)
        );
        assert!(runtime.cooperative.take_retry(7), "before the deadline");
        // 100 ms is 5 000 000 ticks of the 50 MHz time base.
        runtime.guest_ticks.fetch_add(5_000_000, Ordering::AcqRel);
        assert_eq!(
            call("NtWaitForSingleObjectEx", &[event, 1, 0, 0x2100]),
            Ok(0x102)
        );
        assert!(
            !runtime.cooperative.take_retry(7),
            "after the deadline the timeout is real"
        );
    }

    #[test]
    fn xam_content_enumeration_and_delete_follow_the_console_protocol() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x4000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let call = |export: &str, arguments: &[u64]| {
            let id = runtime
                .modules
                .resolve("xam.xex", &KernelImportSymbol::Name(export.to_owned()))
                .unwrap()
                .syscall_id;
            runtime
                .exports
                .dispatch_syscall_with_context(context, id, arguments)
        };
        let word = |address: u32| {
            runtime
                .processes
                .read_memory(process_id, GuestAddress(address))
                .unwrap()
        };
        let write = |address: u32, bytes: &[u8]| {
            runtime
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), bytes)
                .unwrap()
        };
        // An XCONTENT_DATA: device 1, type 1, UTF-16BE display name, file name.
        let package = |address: u32, display: &str, file: &str| {
            let mut data = vec![0_u8; 308];
            data[0..4].copy_from_slice(&1_u32.to_be_bytes());
            data[4..8].copy_from_slice(&1_u32.to_be_bytes());
            for (index, unit) in display.encode_utf16().enumerate() {
                data[8 + index * 2..10 + index * 2].copy_from_slice(&unit.to_be_bytes());
            }
            data[264..264 + file.len()].copy_from_slice(file.as_bytes());
            write(address, &data);
        };
        write(0x2300, b"save\0");
        for (slot, display, file) in [(0x2400, "First", "SaveA"), (0x2600, "Second", "SaveB")] {
            package(slot, display, file);
            // (user 0xFE, root, data, OPEN_ALWAYS-style create 4, disposition*, license*, 0, 0, 0)
            assert_eq!(
                call(
                    "XamContentCreateEx",
                    &[0xFE, 0x2300, slot as u64, 4, 0x2010, 0, 0, 0, 0]
                ),
                Ok(0)
            );
            assert_eq!(call("XamContentClose", &[0x2300, 0]), Ok(0));
        }
        // (user, device 1, saved games = 1, flags, 16 items, &bytes, &handle).
        assert_eq!(
            call(
                "XamContentCreateEnumerator",
                &[0xFE, 1, 1, 0, 16, 0x2000, 0x2004]
            ),
            Ok(0)
        );
        assert_eq!(word(0x2000), 16 * 308);
        let handle = u64::from(word(0x2004));
        assert_eq!(
            call("XamEnumerate", &[handle, 0, 0x3000, 16 * 308, 0x2008, 0]),
            Ok(0)
        );
        assert_eq!(word(0x2008), 2);
        let items = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x3000), 2 * 308)
            .unwrap();
        assert_eq!(&items[4..8], &1_u32.to_be_bytes());
        assert_eq!(&items[8..12], &[0, b'F', 0, b'i']);
        // The file name keeps the case the title used, though the VFS folds it.
        assert_eq!(&items[264..269], b"SaveA");
        assert_eq!(&items[308 + 264..308 + 269], b"SaveB");
        assert_eq!(
            call("XamEnumerate", &[handle, 0, 0x3000, 16 * 308, 0x2008, 0]),
            Ok(0x12)
        );
        assert_eq!(word(0x2008), 0);
        // A buffer for one item takes them one pass at a time.
        assert_eq!(
            call(
                "XamContentCreateEnumerator",
                &[0xFE, 1, 1, 0, 16, 0x2000, 0x2004]
            ),
            Ok(0)
        );
        let small = u64::from(word(0x2004));
        assert_eq!(
            call("XamEnumerate", &[small, 0, 0x3000, 308, 0x2008, 0]),
            Ok(0)
        );
        assert_eq!(word(0x2008), 1);
        assert_eq!(
            call("XamEnumerate", &[small, 0, 0x3000, 308, 0x2008, 0]),
            Ok(0)
        );
        assert_eq!(
            call("XamEnumerate", &[small, 0, 0x3000, 308, 0x2008, 0]),
            Ok(0x12)
        );
        // Another user's area, and a signed-out user 0, list nothing / are refused.
        assert_eq!(
            call(
                "XamContentCreateEnumerator",
                &[0, 1, 1, 0, 16, 0x2000, 0x2004]
            ),
            Ok(0x525)
        );
        // Deleting a package that is still mounted is refused; after closing it works.
        assert_eq!(
            call(
                "XamContentCreateEx",
                &[0xFE, 0x2300, 0x2400, 3, 0x2010, 0, 0, 0, 0]
            ),
            Ok(0)
        );
        assert_eq!(call("XamContentDelete", &[0xFE, 0x2400, 0]), Ok(0x65B));
        assert_eq!(call("XamContentClose", &[0x2300, 0]), Ok(0));
        assert_eq!(call("XamContentDelete", &[0xFE, 0x2400, 0]), Ok(0));
        assert_eq!(call("XamContentDelete", &[0xFE, 0x2400, 0]), Ok(0x65B));
        // Through an overlapped it is pending on return and complete by the time it is read.
        assert_eq!(call("XamContentDelete", &[0xFE, 0x2600, 0x2800]), Ok(0x3E5));
        assert_eq!(word(0x2800), 0);
        assert_eq!(
            call(
                "XamContentCreateEnumerator",
                &[0xFE, 1, 1, 0, 16, 0x2000, 0x2004]
            ),
            Ok(0)
        );
        let after = u64::from(word(0x2004));
        assert_eq!(
            call("XamEnumerate", &[after, 0, 0x3000, 16 * 308, 0x2008, 0]),
            Ok(0x12)
        );
    }

    #[test]
    fn xam_device_enumeration_finds_the_hard_disk_the_way_the_xsdk_does() {
        let runtime = KernelRuntime::new().unwrap();
        let process_id = runtime.create_process(2, 0x8200_0000, 0x8200_1000).unwrap();
        runtime
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x2000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 0,
        };
        let call = |export: &str, arguments: &[u64]| {
            let id = runtime
                .modules
                .resolve("xam.xex", &KernelImportSymbol::Name(export.to_owned()))
                .unwrap()
                .syscall_id;
            runtime
                .exports
                .dispatch_syscall_with_context(context, id, arguments)
        };
        let word = |address: u32| {
            runtime
                .processes
                .read_memory(process_id, GuestAddress(address))
                .unwrap()
        };
        // (content_type 1, flags 0, 8 items, &bytes, &handle) as the XSDK calls it.
        assert_eq!(
            call(
                "XamContentCreateDeviceEnumerator",
                &[1, 0, 8, 0x2000, 0x2004]
            ),
            Ok(0)
        );
        assert_eq!(word(0x2000), 0x280);
        let handle = u64::from(word(0x2004));
        assert_eq!(
            call("XamEnumerate", &[handle, 0, 0x2100, 0x280, 0x2008, 0]),
            Ok(0)
        );
        assert_eq!(word(0x2008), 1);
        let entry = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x2100), 80)
            .unwrap();
        assert_eq!(
            (&entry[0..4], &entry[4..8]),
            (&[0, 0, 0, 1][..], &[0, 0, 0, 1][..])
        );
        assert_eq!(&entry[24..30], &[0, b'H', 0, b'a', 0, b'r']);
        // The next pass says there is nothing more, as the console's 0x103.
        assert_eq!(
            call("XamEnumerate", &[handle, 0, 0x2100, 0x280, 0x2008, 0]),
            Ok(0x103)
        );
        let close_id = runtime
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("NtClose".to_owned()),
            )
            .unwrap()
            .syscall_id;
        assert_eq!(
            runtime
                .exports
                .dispatch_syscall_with_context(context, close_id, &[handle]),
            Ok(0)
        );
        assert_eq!(call("XamContentGetDeviceData", &[1, 0x2200]), Ok(0));
        assert_eq!(word(0x2200), 1);
        assert_eq!(call("XamContentGetDeviceData", &[3, 0x2200]), Ok(0x48F));
        assert_eq!(call("XamContentGetDeviceName", &[1, 0x2300, 28]), Ok(0));
        assert_eq!(
            runtime
                .processes
                .read_guest_bytes(process_id, GuestAddress(0x2300), 22)
                .unwrap(),
            [
                0, b'H', 0, b'a', 0, b'r', 0, b'd', 0, b' ', 0, b'D', 0, b'r', 0, b'i', 0, b'v', 0,
                b'e', 0, 0
            ]
        );
        assert_eq!(call("XamContentGetDeviceState", &[1, 0]), Ok(0));
        assert_eq!(call("XamContentGetDeviceState", &[0x7F, 0x2400]), Ok(0x3E5));
        assert_eq!(word(0x2400), 0x65B);
        assert_eq!(call("XamContentGetDeviceState", &[1, 0x2400]), Ok(0x3E5));
        assert_eq!(word(0x2400), 0);
    }

    #[test]
    fn every_object_type_and_event_variable_canary_exports_is_backed_and_distinct() {
        let runtime = KernelRuntime::new().unwrap();
        let names = [
            "ExThreadObjectType",
            "ExEventObjectType",
            "ExMutantObjectType",
            "ExSemaphoreObjectType",
            "ExTimerObjectType",
            "IoCompletionObjectType",
            "IoDeviceObjectType",
            "IoFileObjectType",
            "ObDirectoryObjectType",
            "ObSymbolicLinkObjectType",
            "UsbdBootEnumerationDoneEvent",
            "UsbdDriverLoadRequiredEvent",
            "StfsDeviceErrorEvent",
        ];
        let mut addresses = Vec::new();
        for name in names {
            let ordinal = crate::kernel_exports::XBOXKRNL_EXPORTS
                .iter()
                .find(|export| export.name == name)
                .unwrap()
                .ordinal;
            addresses.push(
                runtime
                    .modules
                    .resolve_variable_address("xboxkrnl.exe", ordinal)
                    .unwrap_or_else(|_| panic!("{name} has no backing")),
            );
        }
        let mut sorted = addresses.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    #[test]
    fn xboxkrnl_real_variable_exports_are_backed_and_disjoint() {
        let runtime = KernelRuntime::new().unwrap();
        let object = runtime
            .modules
            .resolve_variable_address("xboxkrnl.exe", EX_THREAD_OBJECT_TYPE_ORDINAL)
            .unwrap();
        let command = runtime
            .modules
            .resolve_variable_address("xboxkrnl.exe", EX_LOADED_COMMAND_LINE_ORDINAL)
            .unwrap();
        let image = runtime
            .modules
            .resolve_variable_address("xboxkrnl.exe", EX_LOADED_IMAGE_NAME_ORDINAL)
            .unwrap();
        assert_ne!(object, command);
        assert_ne!(command, image);
        assert!(u64::from(object) + X_OBJECT_TYPE_SIZE as u64 <= u64::from(command));
        assert!(u64::from(command) + EX_LOADED_COMMAND_LINE_SIZE as u64 <= u64::from(image));
        let header = runtime
            .processes
            .read_shared_kernel_bytes(GuestAddress(object), X_OBJECT_TYPE_SIZE)
            .unwrap();
        assert_eq!(&header[0x18..0x1C], &0x6572_6854_u32.to_be_bytes());
        assert!(header[..0x18].iter().all(|byte| *byte == 0));
        let process_id = runtime
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        runtime
            .set_loaded_title_identity("hdd1:/apps/hbstore/homebrew_app_store.xex")
            .unwrap();
        let cmd = runtime
            .processes
            .read_guest_bytes(
                process_id,
                GuestAddress(command),
                EX_LOADED_COMMAND_LINE_SIZE,
            )
            .unwrap();
        assert!(cmd.starts_with(b"\"homebrew_app_store.xex\"\0"));
        let name = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(image), EX_LOADED_IMAGE_NAME_SIZE)
            .unwrap();
        assert!(name.starts_with(b"hdd1:/apps/hbstore/homebrew_app_store.xex\0"));
        assert_eq!(cmd[EX_LOADED_COMMAND_LINE_SIZE - 1], 0);
        assert_eq!(name[EX_LOADED_IMAGE_NAME_SIZE - 1], 0);
    }

    #[test]
    fn xsdk_triangle_xboxkrnl_version_has_canary_layout_and_guest_backing() {
        let runtime = KernelRuntime::new().unwrap();
        let address = runtime
            .modules
            .resolve_variable_address("xboxkrnl.exe", XBOX_KRNL_VERSION_ORDINAL)
            .unwrap();
        assert_eq!(
            runtime
                .processes
                .read_shared_kernel_bytes(GuestAddress(address), XBOX_KRNL_VERSION_BYTES.len())
                .unwrap(),
            XBOX_KRNL_VERSION_BYTES
        );
        let process = runtime
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        assert_eq!(
            runtime
                .processes
                .read_guest_bytes(process, GuestAddress(address), 8)
                .unwrap(),
            XBOX_KRNL_VERSION_BYTES
        );
        // Fail closed: adjacent ordinal is not silently treated as the version.
        assert!(
            runtime
                .modules
                .resolve_variable_address("xboxkrnl.exe", 0x0159)
                .is_err()
        );
    }

    #[test]
    fn xboxkrnl_loaded_title_identity_rejects_invalid_names_without_overwriting_data() {
        let runtime = KernelRuntime::new().unwrap();
        let image = runtime
            .modules
            .resolve_variable_address("xboxkrnl.exe", EX_LOADED_IMAGE_NAME_ORDINAL)
            .unwrap();
        let before = runtime
            .processes
            .read_shared_kernel_bytes(GuestAddress(image), EX_LOADED_IMAGE_NAME_SIZE)
            .unwrap();
        assert_eq!(
            runtime.set_loaded_title_identity(&"x".repeat(EX_LOADED_IMAGE_NAME_SIZE)),
            Err(KernelError::InvalidParameter)
        );
        assert_eq!(
            runtime.set_loaded_title_identity("bad\0path"),
            Err(KernelError::InvalidParameter)
        );
        assert_eq!(
            runtime
                .processes
                .read_shared_kernel_bytes(GuestAddress(image), EX_LOADED_IMAGE_NAME_SIZE)
                .unwrap(),
            before
        );
    }

    #[test]
    fn xenon_execution_loop_runs_one_bounded_round_on_all_six_processors() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x1000),
                0x1000,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        let code = 0x6000_0000_u32.to_be_bytes().repeat(0x400);
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x1000), &code)
            .unwrap();

        let mut expected = [0_u32; XENON_HARDWARE_THREADS as usize];
        for cpu in 0..XENON_HARDWARE_THREADS {
            let thread_id = 0x700 + cpu as u32;
            expected[cpu as usize] = thread_id;
            kernel
                .create_thread(
                    process_id,
                    GuestThread::new(
                        thread_id,
                        0x30000 + cpu as u32 * 0x5000,
                        0x4000,
                        0x1000,
                        0,
                        8,
                        1 << cpu,
                    )
                    .unwrap(),
                )
                .unwrap();
            kernel.scheduler.make_ready(thread_id).unwrap();
        }

        let mut execution = XenonExecutionLoop::new(kernel.clone(), 2).unwrap();
        let results = execution
            .run_round(|_, _, _| Err(STATUS_NOT_SUPPORTED))
            .unwrap();
        for cpu in 0..XENON_HARDWARE_THREADS {
            assert_eq!(results[cpu as usize], Some((expected[cpu as usize], 2)));
            assert_eq!(
                kernel
                    .scheduler
                    .thread(expected[cpu as usize])
                    .unwrap()
                    .context
                    .pc,
                0x1008
            );
            assert_eq!(
                kernel
                    .scheduler
                    .thread(expected[cpu as usize])
                    .unwrap()
                    .state,
                GuestThreadState::Ready
            );
            assert!(execution.interpreter(cpu).is_some());
        }
    }

    #[test]
    fn zero_period_timer_is_normalized_to_one_shot_without_division() {
        let table = ObjectTable::new();
        let timer = table.create_timer(true, None).unwrap();
        table
            .arm_timer(timer, Duration::ZERO, Some(Duration::ZERO))
            .unwrap();

        assert_eq!(table.timer_armed(timer), Ok(false));
        assert_eq!(table.signal_state(timer), Ok(1));
        assert_eq!(table.timer_armed(timer), Ok(false));
    }

    #[test]
    fn periodic_timer_deadline_advances_from_previous_deadline_without_drift() {
        let now = Instant::now();
        let period = Duration::from_millis(10);
        let original_due = now.checked_sub(Duration::from_millis(35)).unwrap();
        let mut timer = DispatcherObject::Timer {
            manual_reset: true,
            signaled: false,
            due_at: Some(original_due),
            period: Some(period),
            dpc_address: None,
            guest_timer_address: None,
            process_id: None,
        };

        assert_eq!(refresh_timer_state(&mut timer, now), None);
        let DispatcherObject::Timer {
            due_at: Some(next_due),
            signaled,
            ..
        } = timer
        else {
            panic!("periodic timer must remain armed");
        };
        assert!(signaled);
        assert_eq!(next_due, original_due + period * 4);
        assert!(next_due > now);
    }

    #[test]
    fn equal_priority_threads_rotate_after_each_quantum() {
        let scheduler = GuestScheduler::new();
        for id in [10, 20] {
            let mut thread =
                GuestThread::new(id, 0x10_0000 + id * 0x1000, 0x1000, 0x8200_1000, 0, 8, 1)
                    .unwrap();
            thread.make_ready().unwrap();
            scheduler.register_thread(thread).unwrap();
        }

        assert_eq!(scheduler.schedule_next(0).unwrap(), Some(10));
        scheduler.yield_thread(10).unwrap();
        assert_eq!(scheduler.schedule_next(0).unwrap(), Some(20));
        scheduler.yield_thread(20).unwrap();
        assert_eq!(scheduler.schedule_next(0).unwrap(), Some(10));
    }

    #[test]
    fn dynamic_priority_boost_decays_to_base_without_crossing_it() {
        let scheduler = GuestScheduler::new();
        let mut thread = GuestThread::new(30, 0x20000, 0x1000, 0x8200_1000, 0, 8, 1).unwrap();
        thread.make_ready().unwrap();
        scheduler.register_thread(thread).unwrap();

        assert_eq!(scheduler.set_dynamic_priority(30, 12), Ok(8));
        assert_eq!(scheduler.thread(30).unwrap().priority, 12);
        assert_eq!(scheduler.decay_priority(30), Ok(12));
        assert_eq!(scheduler.thread(30).unwrap().priority, 8);
        for _ in 0..8 {
            scheduler.decay_priority(30).unwrap();
        }
        assert_eq!(scheduler.thread(30).unwrap().priority, 8);
        assert_eq!(scheduler.decay_priority(30), Ok(8));
        assert_eq!(scheduler.thread(30).unwrap().priority, 8);

        scheduler.set_priority(30, 6).unwrap();
        assert_eq!(scheduler.thread(30).unwrap().base_priority, 6);
        assert_eq!(scheduler.thread(30).unwrap().priority, 6);
    }

    #[test]
    fn guest_thread_object_becomes_signaled_when_thread_terminates() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let thread = GuestThread::new(91, 0x30000, 0x4000, 0x8200_1000, 0, 8, 0x3F).unwrap();
        let handle = kernel
            .create_thread_at(process, GuestAddress(0x8000), thread)
            .unwrap();
        let guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_thread.thread_id(), 91);
        assert_eq!(guest_thread.start_address(), 0x8200_1000);
        assert_eq!(guest_thread.stack_limit(), 0x30000);
        assert_eq!(guest_thread.stack_base(), 0x34000);
        assert_eq!(
            guest_thread.thread_state(),
            Some(GuestKThreadState::Initialized)
        );
        assert_eq!(
            kernel.wait_guest_object(handle, 1, Some(Duration::ZERO)),
            Ok(WaitResult::Timeout)
        );
        kernel
            .terminate_guest_thread(handle, STATUS_SUCCESS)
            .unwrap();
        assert_eq!(
            kernel.wait_guest_object(handle, 1, Some(Duration::ZERO)),
            Ok(WaitResult::Signaled(0))
        );
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0x8000))
                .unwrap()
                .signal_state,
            1
        );
        let guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            guest_thread.thread_state(),
            Some(GuestKThreadState::Terminated)
        );
        assert_eq!(guest_thread.exit_status(), STATUS_SUCCESS);
    }

    #[test]
    fn kernel_runtime_synchronizes_scheduler_state_into_guest_kthread() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let thread = GuestThread::new(101, 0x50000, 0x4000, 0x8200_1000, 0, 8, 0x3F).unwrap();
        let handle = kernel
            .create_thread_at(process, GuestAddress(0xA000), thread)
            .unwrap();

        let read_guest_thread = || {
            GuestKThread::decode(
                &kernel
                    .processes
                    .read_guest_bytes(process, GuestAddress(0xA000), GUEST_KTHREAD_SIZE)
                    .unwrap(),
            )
            .unwrap()
        };

        kernel.make_thread_ready(101).unwrap();
        assert_eq!(
            read_guest_thread().thread_state(),
            Some(GuestKThreadState::Ready)
        );
        assert_eq!(kernel.schedule_next(0), Ok(Some(101)));
        let running_guest_thread = read_guest_thread();
        assert_eq!(
            running_guest_thread.thread_state(),
            Some(GuestKThreadState::Running)
        );
        assert_eq!(running_guest_thread.current_cpu(), 0);

        kernel.suspend_thread(101).unwrap();
        let suspended = read_guest_thread();
        assert_eq!(suspended.thread_state(), Some(GuestKThreadState::Waiting));
        assert_eq!(suspended.suspend_count(), 1);

        kernel.resume_thread(101).unwrap();
        let resumed = read_guest_thread();
        assert_eq!(resumed.thread_state(), Some(GuestKThreadState::Ready));
        assert_eq!(resumed.suspend_count(), 0);

        assert_eq!(kernel.schedule_next(0), Ok(Some(101)));
        kernel.yield_thread(101).unwrap();
        assert_eq!(
            read_guest_thread().thread_state(),
            Some(GuestKThreadState::Ready)
        );

        kernel
            .terminate_guest_thread(handle, STATUS_SUCCESS)
            .unwrap();
        assert_eq!(
            read_guest_thread().thread_state(),
            Some(GuestKThreadState::Terminated)
        );
    }

    #[test]
    fn kernel_runtime_keeps_guest_event_header_in_sync() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0x1234, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x3000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let event = kernel
            .create_event(process, GuestAddress(0x3000), false, false)
            .unwrap();
        let header = kernel
            .processes
            .read_dispatcher_header(process, GuestAddress(0x3000))
            .unwrap();
        assert_eq!(header.wait_list_forward, 0x3008);
        assert_eq!(header.wait_list_backward, 0x3008);
        assert_eq!(header.signal_state, 0);
        assert_eq!(kernel.set_guest_event(event), Ok(false));
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0x3000))
                .unwrap()
                .signal_state,
            1
        );
        assert_eq!(
            kernel.wait_guest_object(event, 9, Some(Duration::ZERO)),
            Ok(WaitResult::Signaled(0))
        );
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0x3000))
                .unwrap()
                .signal_state,
            0
        );
        assert_eq!(kernel.reset_guest_event(event), Ok(false));
        kernel.close_guest_object(event).unwrap();
    }

    #[test]
    fn kernel_runtime_synchronizes_guest_semaphore_counts() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x5000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let semaphore = kernel
            .create_semaphore(process, GuestAddress(0x5000), 1, 3)
            .unwrap();
        assert_eq!(kernel.release_guest_semaphore(semaphore, 2), Ok(1));
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0x5000))
                .unwrap()
                .signal_state,
            3
        );
        assert_eq!(
            kernel.wait_guest_object(semaphore, 10, Some(Duration::ZERO)),
            Ok(WaitResult::Signaled(0))
        );
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0x5000))
                .unwrap()
                .signal_state,
            2
        );
    }

    #[test]
    fn kernel_runtime_synchronizes_guest_mutant_ownership() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x6000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let mutant = kernel
            .create_mutant(process, GuestAddress(0x6000), None)
            .unwrap();
        assert_eq!(
            kernel.wait_guest_object(mutant, 11, Some(Duration::ZERO)),
            Ok(WaitResult::Signaled(0))
        );
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0x6000))
                .unwrap()
                .signal_state,
            0
        );
        assert!(kernel.release_guest_mutant(mutant, 11).unwrap());
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0x6000))
                .unwrap()
                .signal_state,
            1
        );
    }

    #[test]
    fn kernel_runtime_arms_guest_timers_and_updates_signal_state() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x7000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let timer = kernel
            .create_timer(process, GuestAddress(0x7000), false)
            .unwrap();
        kernel
            .arm_guest_timer(timer, Duration::from_millis(1), None)
            .unwrap();
        assert_eq!(
            kernel.wait_guest_object(timer, 12, Some(Duration::from_secs(1))),
            Ok(WaitResult::Signaled(0))
        );
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0x7000))
                .unwrap()
                .signal_state,
            0
        );
    }

    #[test]
    fn kernel_runtime_rolls_back_event_creation_on_guest_memory_failure() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        assert_eq!(
            kernel.create_event(process, GuestAddress(0x4000), true, false),
            Err(KernelError::AddressSpace(
                AddressSpaceError::UnmappedAddress
            ))
        );
    }

    #[test]
    fn scheduler_migrates_kpcr_and_prcb_processor_state_between_cores() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let thread_id = 77;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x8000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x8200_1000, 0, 8, 0x3F).unwrap(),
            )
            .unwrap();
        let cpu0_kpcr = kernel
            .allocate_and_attach_thread_kpcr(process_id, thread_id, GuestAddress(0x8000))
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.schedule_next(2).unwrap(), Some(thread_id));
        let cpu2_kpcr =
            GuestAddress(kernel.scheduler.load_context(thread_id).unwrap().gpr[13] as u32);
        assert_ne!(cpu2_kpcr, cpu0_kpcr);
        assert_eq!(kernel.schedule_next(2).unwrap(), Some(thread_id));
        let cpu0_state = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, cpu0_kpcr, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cpu0_state.current_thread(), 0);

        kernel.scheduler.yield_thread(thread_id).unwrap();
        assert_eq!(kernel.schedule_next(4).unwrap(), Some(thread_id));
        let cpu4_kpcr =
            GuestAddress(kernel.scheduler.load_context(thread_id).unwrap().gpr[13] as u32);
        assert_ne!(cpu4_kpcr, cpu2_kpcr);
        let kpcr = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, cpu4_kpcr, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(kpcr.current_cpu(), 4);
        let previous_cpu_kpcr = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, cpu2_kpcr, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(previous_cpu_kpcr.current_thread(), 0);
        let prcb = crate::kernel_abi::GuestKprcb::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(kpcr.prcb_pointer()),
                    crate::kernel_abi::GUEST_KPRCB_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(prcb.current_cpu(), 4);
        assert_eq!(prcb.processor_mask(), 1 << 4);
        let guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_thread.current_cpu(), 4);

        let mut previous_kpcr = cpu4_kpcr;
        let mut seen_kpcrs = vec![cpu0_kpcr, cpu2_kpcr, cpu4_kpcr];
        for cpu in [1u8, 3, 5] {
            kernel.scheduler.yield_thread(thread_id).unwrap();
            assert_eq!(kernel.schedule_next(cpu).unwrap(), Some(thread_id));
            let kpcr_address =
                GuestAddress(kernel.scheduler.load_context(thread_id).unwrap().gpr[13] as u32);
            assert!(!seen_kpcrs.contains(&kpcr_address));
            let previous = GuestKpcr::decode(
                &kernel
                    .processes
                    .read_guest_bytes(
                        process_id,
                        previous_kpcr,
                        crate::kernel_abi::GUEST_KPCR_SIZE,
                    )
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(previous.current_thread(), 0);
            let kpcr = GuestKpcr::decode(
                &kernel
                    .processes
                    .read_guest_bytes(process_id, kpcr_address, crate::kernel_abi::GUEST_KPCR_SIZE)
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(kpcr.current_cpu(), cpu);
            let prcb = crate::kernel_abi::GuestKprcb::decode(
                &kernel
                    .processes
                    .read_guest_bytes(
                        process_id,
                        GuestAddress(kpcr.prcb_pointer()),
                        crate::kernel_abi::GUEST_KPRCB_SIZE,
                    )
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(prcb.current_cpu(), cpu);
            assert_eq!(prcb.processor_mask(), 1 << cpu);
            seen_kpcrs.push(kpcr_address);
            previous_kpcr = kpcr_address;
        }
        assert_eq!(seen_kpcrs.len(), XENON_HARDWARE_THREADS as usize);
    }

    #[test]
    fn per_cpu_kpcr_is_shared_across_processes_and_tracks_current_thread() {
        let kernel = KernelRuntime::new().unwrap();
        let first_process = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let second_process = kernel.create_process(2, 0x8300_0000, 0x8300_1000).unwrap();
        kernel
            .processes
            .map_memory(
                first_process,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                second_process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let first_thread = 101;
        let second_thread = 102;
        kernel
            .create_thread_at(
                first_process,
                GuestAddress(0x8000),
                GuestThread::new(first_thread, 0x30000, 0x4000, 0x8200_1000, 0, 8, 0x3F).unwrap(),
            )
            .unwrap();
        kernel
            .create_thread_at(
                second_process,
                GuestAddress(0x9000),
                GuestThread::new(second_thread, 0x40000, 0x4000, 0x8300_1000, 0, 8, 0x3F).unwrap(),
            )
            .unwrap();

        kernel.scheduler.make_ready(first_thread).unwrap();
        assert_eq!(kernel.schedule_next(1).unwrap(), Some(first_thread));
        let processor_kpcr =
            GuestAddress(kernel.scheduler.load_context(first_thread).unwrap().gpr[13] as u32);
        kernel.scheduler.yield_thread(first_thread).unwrap();
        kernel.scheduler.suspend_thread(first_thread).unwrap();

        kernel.scheduler.make_ready(second_thread).unwrap();
        assert_eq!(kernel.schedule_next(1).unwrap(), Some(second_thread));
        assert_eq!(
            kernel.scheduler.load_context(second_thread).unwrap().gpr[13],
            processor_kpcr.0 as u64
        );
        let first_view = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    first_process,
                    processor_kpcr,
                    crate::kernel_abi::GUEST_KPCR_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        let second_view = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    second_process,
                    processor_kpcr,
                    crate::kernel_abi::GUEST_KPCR_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(first_view.current_thread(), 0x9000);
        assert_eq!(second_view.current_thread(), 0x9000);
        assert_eq!(second_view.current_cpu(), 1);
        let prcb = crate::kernel_abi::GuestKprcb::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    second_process,
                    GuestAddress(second_view.prcb_pointer()),
                    crate::kernel_abi::GUEST_KPRCB_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(prcb.current_thread(), 0x9000);
        assert_eq!(prcb.processor_mask(), 1 << 1);

        kernel
            .terminate_process(second_process, STATUS_SUCCESS)
            .unwrap();
        let cleared_kpcr = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    first_process,
                    processor_kpcr,
                    crate::kernel_abi::GUEST_KPCR_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cleared_kpcr.current_thread(), 0);
    }

    #[test]
    fn automatic_kpcr_attachment_allocates_prcb_and_binds_guest_r13() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let thread_id = 76;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x8000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x8200_1000, 0, 8, 0x3F).unwrap(),
            )
            .unwrap();

        let kpcr_address = kernel
            .allocate_and_attach_thread_kpcr(process_id, thread_id, GuestAddress(0x8000))
            .unwrap();
        assert_eq!(
            kernel
                .allocate_and_attach_thread_kpcr(process_id, thread_id, GuestAddress(0x8000))
                .unwrap(),
            kpcr_address
        );
        let kpcr = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, kpcr_address, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(kpcr.pcr_pointer(), kpcr_address.0 as u64);
        assert_eq!(
            kpcr.prcb_pointer(),
            kpcr_address.0 + crate::kernel_abi::GUEST_KPCR_PRCB_DATA_OFFSET as u32
        );
        assert_eq!(kpcr.current_thread(), 0x8000);
        assert_eq!(kpcr.current_cpu(), 0);
        assert_eq!(kpcr.current_irql(), 0);

        let prcb_address = GuestAddress(kpcr.prcb_pointer());
        let prcb = crate::kernel_abi::GuestKprcb::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    prcb_address,
                    crate::kernel_abi::GUEST_KPRCB_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(prcb.current_thread(), 0x8000);
        assert_eq!(prcb.current_cpu(), 0);
        assert_eq!(prcb.processor_mask(), 1);
        assert_eq!(prcb.dpc_active(), 0);
        assert_eq!(
            kernel.scheduler.load_context(thread_id).unwrap().gpr[13],
            kpcr_address.0 as u64
        );

        kernel.terminate_thread(thread_id, STATUS_SUCCESS).unwrap();
        assert_eq!(
            kernel
                .processes
                .query_memory(process_id, kpcr_address)
                .unwrap()
                .base,
            kpcr_address
        );
        assert!(kernel.kpcr_by_processor.lock().unwrap().contains_key(&0));
    }

    #[test]
    fn kernel_runtime_connects_process_threads_and_scheduler() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0x1234, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let thread = GuestThread::new(77, 0x10000, 0x4000, 0x8200_1000, 0, 8, 0x3F).unwrap();
        kernel.create_thread(process, thread).unwrap();
        kernel.make_thread_ready(77).unwrap();
        assert_eq!(kernel.schedule_next(0), Ok(Some(77)));
        assert_eq!(kernel.processes.thread_owner(77), Some(process));
        kernel.terminate_thread(77, STATUS_SUCCESS).unwrap();
        assert_eq!(
            kernel.scheduler.thread(77).unwrap().state,
            GuestThreadState::Terminated
        );
        assert_eq!(kernel.processes.thread_owner(77), None);
        assert!(
            kernel
                .processes
                .process(process)
                .unwrap()
                .threads
                .is_empty()
        );
    }

    #[test]
    fn process_termination_prevalidates_all_threads_before_mutating_scheduler() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(901, 8, 0x3F))
            .unwrap();
        // Simulate a stale process-table entry that has no scheduler context.
        kernel.processes.attach_thread(process, 902).unwrap();

        assert_eq!(
            kernel.terminate_process(process, STATUS_SUCCESS),
            Err(KernelError::InvalidParameter)
        );
        assert_eq!(
            kernel.scheduler.thread(901).unwrap().state,
            GuestThreadState::Ready
        );
        assert_eq!(
            kernel.processes.process(process).unwrap().state,
            GuestProcessState::Created
        );
        assert_eq!(kernel.processes.thread_owner(901), Some(process));
    }

    #[test]
    fn guest_wait_any_consumes_only_the_selected_auto_reset_signal() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x200,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(904, 8, 0x3F),
            )
            .unwrap();
        kernel.schedule_next(0).unwrap();
        let first = kernel
            .create_event(process, GuestAddress(0xA000), false, false)
            .unwrap();
        let second = kernel
            .create_event(process, GuestAddress(0xA100), false, false)
            .unwrap();
        kernel.set_guest_event(second).unwrap();

        assert_eq!(
            kernel.wait_guest_objects(&[first, second], 904, false, Some(Duration::ZERO)),
            Ok(WaitResult::Signaled(1))
        );
        assert_eq!(kernel.objects.signal_state(first), Ok(0));
        assert_eq!(kernel.objects.signal_state(second), Ok(0));
        assert_eq!(
            kernel.scheduler.thread(904).unwrap().state,
            GuestThreadState::Ready
        );
    }

    #[test]
    fn guest_wait_all_timeout_does_not_consume_partial_signals() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x200,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let first = kernel
            .create_event(process, GuestAddress(0xA000), false, false)
            .unwrap();
        let second = kernel
            .create_event(process, GuestAddress(0xA100), false, false)
            .unwrap();
        kernel.set_guest_event(first).unwrap();

        assert_eq!(
            kernel.wait_guest_objects(&[first, second], 905, true, Some(Duration::ZERO)),
            Ok(WaitResult::Timeout)
        );
        assert_eq!(kernel.objects.signal_state(first), Ok(1));
        assert_eq!(kernel.objects.signal_state(second), Ok(0));
    }

    #[test]
    fn guest_wait_timeout_restores_scheduler_and_kthread_ready_state() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let thread = scheduler_thread(903, 8, 0x3F);
        kernel
            .create_thread_at(process, GuestAddress(0x9000), thread)
            .unwrap();
        kernel.schedule_next(0).unwrap();

        let event = kernel
            .create_event(process, GuestAddress(0xA000), false, false)
            .unwrap();
        assert_eq!(
            kernel.wait_guest_object(event, 903, Some(Duration::ZERO)),
            Ok(WaitResult::Timeout)
        );
        assert_eq!(
            kernel.scheduler.thread(903).unwrap().state,
            GuestThreadState::Ready
        );
        let bytes = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
            .unwrap();
        let guest_thread = GuestKThread::decode(&bytes).unwrap();
        assert_eq!(guest_thread.thread_state(), Some(GuestKThreadState::Ready));
    }

    #[test]
    fn terminating_process_signals_all_guest_thread_objects() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let thread = GuestThread::new(88, 0x40000, 0x4000, 0x8200_1000, 0, 4, 0x3F).unwrap();
        let handle = kernel
            .create_thread_at(process, GuestAddress(0x9000), thread)
            .unwrap();
        kernel.terminate_process(process, STATUS_SUCCESS).unwrap();
        let guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            guest_thread.thread_state(),
            Some(GuestKThreadState::Terminated)
        );
        assert_eq!(guest_thread.exit_status(), STATUS_SUCCESS);
        assert_eq!(
            kernel.wait_guest_object(handle, 2, Some(Duration::ZERO)),
            Ok(WaitResult::Signaled(0))
        );
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0x9000))
                .unwrap()
                .signal_state,
            1
        );
    }

    #[test]
    fn kernel_runtime_terminates_all_threads_with_the_process() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0x5678, 0x8300_0000, 0x8300_1000)
            .unwrap();
        for id in [80, 81] {
            let thread =
                GuestThread::new(id, 0x20000 + id * 0x4000, 0x4000, 0x8300_1000, 0, 4, 0x3F)
                    .unwrap();
            kernel.create_thread(process, thread).unwrap();
        }
        kernel.terminate_process(process, STATUS_SUCCESS).unwrap();
        assert_eq!(
            kernel.scheduler.thread(80).unwrap().state,
            GuestThreadState::Terminated
        );
        assert_eq!(
            kernel.scheduler.thread(81).unwrap().state,
            GuestThreadState::Terminated
        );
        assert_eq!(
            kernel.processes.process(process).unwrap().state,
            GuestProcessState::Terminated
        );
    }

    #[test]
    fn manual_event_stays_signaled_until_reset() {
        let table = ObjectTable::new();
        let event = table.create_event(true, false, None).unwrap();
        assert_eq!(
            table.wait_one(event, 1, Some(Duration::ZERO)).unwrap(),
            WaitResult::Timeout
        );
        table.set_event(event).unwrap();
        assert_eq!(
            table.wait_one(event, 1, Some(Duration::ZERO)).unwrap(),
            WaitResult::Signaled(0)
        );
        assert_eq!(
            table.wait_one(event, 1, Some(Duration::ZERO)).unwrap(),
            WaitResult::Signaled(0)
        );
        table.reset_event(event).unwrap();
        assert_eq!(
            table.wait_one(event, 1, Some(Duration::ZERO)).unwrap(),
            WaitResult::Timeout
        );
    }

    #[test]
    fn synchronization_event_is_consumed_once() {
        let table = ObjectTable::new();
        let event = table.create_event(false, true, None).unwrap();
        assert_eq!(
            table.wait_one(event, 1, Some(Duration::ZERO)).unwrap(),
            WaitResult::Signaled(0)
        );
        assert_eq!(
            table.wait_one(event, 1, Some(Duration::ZERO)).unwrap(),
            WaitResult::Timeout
        );
    }

    #[test]
    fn semaphore_enforces_maximum_and_returns_previous_count() {
        let table = ObjectTable::new();
        let sem = table.create_semaphore(1, 2, None).unwrap();
        assert_eq!(table.release_semaphore(sem, 1), Ok(1));
        assert_eq!(
            table.release_semaphore(sem, 1),
            Err(KernelError::SemaphoreLimitExceeded)
        );
        assert_eq!(
            table.wait_one(sem, 7, Some(Duration::ZERO)).unwrap(),
            WaitResult::Signaled(0)
        );
        assert_eq!(
            table.wait_one(sem, 7, Some(Duration::ZERO)).unwrap(),
            WaitResult::Signaled(0)
        );
        assert_eq!(
            table.wait_one(sem, 7, Some(Duration::ZERO)).unwrap(),
            WaitResult::Timeout
        );
    }

    #[test]
    fn mutant_is_owned_and_recursive() {
        let table = ObjectTable::new();
        let mutant = table.create_mutant(None, None).unwrap();
        assert_eq!(
            table.wait_one(mutant, 10, Some(Duration::ZERO)).unwrap(),
            WaitResult::Signaled(0)
        );
        assert_eq!(
            table.wait_one(mutant, 11, Some(Duration::ZERO)).unwrap(),
            WaitResult::Timeout
        );
        table.wait_one(mutant, 10, Some(Duration::ZERO)).unwrap();
        assert!(table.release_mutant(mutant, 10).unwrap());
        assert!(table.release_mutant(mutant, 10).unwrap());
        assert!(!table.release_mutant(mutant, 10).unwrap());
    }

    #[test]
    fn handles_reject_stale_generation_after_close() {
        let table = ObjectTable::new();
        let first = table.create_event(false, false, None).unwrap();
        table.close(first).unwrap();
        assert_eq!(table.set_event(first), Err(KernelError::InvalidHandle));
        let second = table.create_event(false, false, None).unwrap();
        assert_ne!(first, second);
    }

    #[test]
    fn named_objects_are_resolved_and_removed_on_close() {
        let table = ObjectTable::new();
        let handle = table
            .create_event(true, false, Some("Global\\Ready"))
            .unwrap();
        assert_eq!(table.lookup_name("global\\ready"), Some(handle));
        assert_eq!(
            table.create_event(true, false, Some("GLOBAL\\READY")),
            Err(KernelError::InvalidParameter)
        );
        table.close(handle).unwrap();
        assert_eq!(table.lookup_name("Global\\Ready"), None);
    }

    #[test]
    fn wait_all_does_not_consume_partial_signals() {
        let table = ObjectTable::new();
        let a = table.create_event(false, true, None).unwrap();
        let b = table.create_event(false, false, None).unwrap();
        assert_eq!(
            table
                .wait_many(&[a, b], 1, true, Some(Duration::ZERO))
                .unwrap(),
            WaitResult::Timeout
        );
        table.set_event(b).unwrap();
        assert_eq!(
            table
                .wait_many(&[a, b], 1, true, Some(Duration::ZERO))
                .unwrap(),
            WaitResult::Signaled(0)
        );
        assert_eq!(
            table.wait_one(a, 1, Some(Duration::ZERO)).unwrap(),
            WaitResult::Timeout
        );
    }

    #[test]
    fn interruptible_wait_wakes_when_apc_notification_arrives() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let table = Arc::new(ObjectTable::new());
        let event = table.create_event(true, false, None).unwrap();
        let interrupted = Arc::new(AtomicBool::new(false));
        let waiter_table = Arc::clone(&table);
        let waiter_interrupted = Arc::clone(&interrupted);
        let waiter = thread::spawn(move || {
            waiter_table.wait_one_interruptible(event, 1, None, || {
                waiter_interrupted.load(Ordering::Acquire)
            })
        });

        thread::sleep(Duration::from_millis(10));
        interrupted.store(true, Ordering::Release);
        table.notify_waiters();

        assert_eq!(waiter.join().unwrap(), Ok(WaitResult::UserApc));
    }

    #[test]
    fn waits_wake_when_another_host_thread_signals() {
        let table = ObjectTable::new();
        let event = table.create_event(true, false, None).unwrap();
        let signaling = table.clone();
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            signaling.set_event(event).unwrap();
        });
        assert_eq!(
            table
                .wait_one(event, 3, Some(Duration::from_secs(1)))
                .unwrap(),
            WaitResult::Signaled(0)
        );
        worker.join().unwrap();
    }

    #[test]
    fn invalid_timer_deadline_does_not_disarm_existing_timer() {
        let table = ObjectTable::new();
        let timer = table.create_timer(false, None).unwrap();
        table
            .arm_timer(timer, Duration::from_secs(60), None)
            .unwrap();
        assert_eq!(
            table.arm_timer(timer, Duration::MAX, None),
            Err(KernelError::InvalidParameter)
        );
        assert_eq!(table.timer_armed(timer), Ok(true));
        assert_eq!(table.cancel_timer(timer), Ok(true));
        assert_eq!(table.timer_armed(timer), Ok(false));
    }

    #[test]
    fn timer_fires_and_auto_reset_timer_consumes_signal() {
        let table = ObjectTable::new();
        let timer = table.create_timer(false, None).unwrap();
        table
            .arm_timer(timer, Duration::from_millis(1), None)
            .unwrap();
        assert_eq!(
            table
                .wait_one(timer, 1, Some(Duration::from_secs(1)))
                .unwrap(),
            WaitResult::Signaled(0)
        );
        assert_eq!(
            table.wait_one(timer, 1, Some(Duration::ZERO)).unwrap(),
            WaitResult::Timeout
        );
    }

    #[test]
    fn guest_thread_lifecycle_validates_transitions() {
        let mut thread = GuestThread::new(1, 0x10000, 0x4000, 0x8200, 0x1234, 8, 0x3F).unwrap();
        assert_eq!(thread.state, GuestThreadState::Initialized);
        thread.make_ready().unwrap();
        assert_eq!(thread.state, GuestThreadState::Ready);
        thread.terminate(STATUS_SUCCESS);
        assert_eq!(thread.exit_status, Some(STATUS_SUCCESS));
        assert_eq!(thread.make_ready(), Err(KernelError::InvalidParameter));
    }

    #[test]
    fn module_registry_resolves_names_and_ordinals_case_insensitively() {
        let modules = KernelModuleRegistry::new();
        modules.register_module("xboxkrnl.exe").unwrap();
        let export = KernelExportDescriptor {
            name: "KeSetEvent".to_owned(),
            ordinal: 0x123,
            kind: KernelExportKind::Function,
            syscall_id: 7,
            implemented: true,
        };
        modules
            .register_export("XBOXKRNL.EXE", export.clone())
            .unwrap();
        assert_eq!(
            modules.resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("kesetevent".to_owned())
            ),
            Ok(export.clone())
        );
        assert_eq!(
            modules.resolve("XBOXKRNL.EXE", &KernelImportSymbol::Ordinal(0x123)),
            Ok(export)
        );
        assert_eq!(modules.module_count(), 1);
        assert_eq!(
            modules.register_module("XboxKrnl.Exe"),
            Err(KernelError::DuplicateModule)
        );
    }

    #[test]
    fn reference_catalog_registers_all_xboxkrnl_and_xam_exports() {
        let modules = KernelModuleRegistry::new();
        modules.register_reference_catalog().unwrap();
        assert_eq!(modules.module_count(), 2);
        assert_eq!(XBOXKRNL_EXPORTS.len(), 922);
        assert_eq!(XAM_EXPORTS.len(), 1741);

        let known = XBOXKRNL_EXPORTS
            .iter()
            .find(|export| export.name == "KeSetEvent")
            .unwrap();
        let resolved = modules
            .resolve("XBOXKRNL.EXE", &KernelImportSymbol::Ordinal(known.ordinal))
            .unwrap();
        assert_eq!(resolved.name, "KeSetEvent");
        assert_eq!(resolved.kind, KernelExportKind::Function);
        assert!(!resolved.implemented);
        assert_eq!(resolved.syscall_id, (1 << 16) | known.ordinal as u32);
    }

    #[test]
    fn module_registry_reports_missing_modules_and_exports() {
        let modules = KernelModuleRegistry::new();
        assert_eq!(
            modules.resolve("xam.xex", &KernelImportSymbol::Ordinal(1)),
            Err(KernelError::ModuleNotFound)
        );
        modules.register_module("xam.xex").unwrap();
        assert_eq!(
            modules.resolve("xam.xex", &KernelImportSymbol::Name("Missing".to_owned())),
            Err(KernelError::ExportNotFound)
        );
    }

    #[test]
    fn process_table_allocates_protects_and_releases_virtual_regions() {
        let processes = ProcessTable::new();
        let process = processes
            .create_process(1, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let base = processes
            .allocate_memory(
                process,
                None,
                0x3000,
                0x10000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        assert_eq!(base, GuestAddress(0x10000));
        assert_eq!(
            processes.query_memory(process, GuestAddress(0x10020)),
            Ok(crate::address_space::GuestMemoryRegionInfo {
                base,
                size: 0x3000,
                allocation_permissions: MemoryPermissions::READ_WRITE,
                permissions: MemoryPermissions::READ_WRITE,
            })
        );
        processes.write_memory(process, base, 0x1234_5678).unwrap();
        processes
            .protect_memory(process, base, MemoryPermissions::READ_ONLY)
            .unwrap();
        assert_eq!(
            processes.write_memory(process, base, 0x8765_4321),
            Err(KernelError::AddressSpace(
                AddressSpaceError::PermissionDenied
            ))
        );
        assert_eq!(processes.read_memory(process, base), Ok(0x1234_5678));
        processes.unmap_memory(process, base).unwrap();
        assert_eq!(
            processes.read_memory(process, base),
            Err(KernelError::AddressSpace(
                AddressSpaceError::UnmappedAddress
            ))
        );
    }

    #[test]
    fn shared_kernel_memory_is_visible_and_coherent_across_processes() {
        let processes = ProcessTable::new();
        let first = processes
            .create_process(1, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let second = processes
            .create_process(2, 0x8300_0000, 0x8300_1000)
            .unwrap();
        let shared = processes
            .allocate_shared_kernel_memory(0x1000, 0x1000, MemoryPermissions::READ_WRITE)
            .unwrap();
        processes.write_memory(first, shared, 0x1234_5678).unwrap();
        assert_eq!(processes.read_memory(second, shared), Ok(0x1234_5678));
        assert_eq!(processes.query_memory(second, shared).unwrap().base, shared);
        assert_eq!(
            processes.fetch_instruction(second, shared),
            Err(KernelError::AddressSpace(
                AddressSpaceError::PermissionDenied
            ))
        );
        assert_eq!(
            processes.map_memory(
                second,
                GuestAddress(0xF000_0000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            ),
            Err(KernelError::AddressSpace(
                AddressSpaceError::AddressRangeOverflow
            ))
        );
    }

    #[test]
    fn processes_have_isolated_guest_address_spaces() {
        let processes = ProcessTable::new();
        let first = processes
            .create_process(0x1234, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let second = processes
            .create_process(0x5678, 0x8300_0000, 0x8300_1000)
            .unwrap();
        processes
            .map_memory(
                first,
                GuestAddress(0x1000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        processes
            .map_memory(
                second,
                GuestAddress(0x1000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        processes
            .write_memory(first, GuestAddress(0x1000), 0x1234_ABCD)
            .unwrap();
        assert_eq!(
            processes.read_memory(first, GuestAddress(0x1000)),
            Ok(0x1234_ABCD)
        );
        assert_eq!(processes.read_memory(second, GuestAddress(0x1000)), Ok(0));
        assert_eq!(processes.process_count(), 2);
    }

    #[test]
    fn process_table_reads_and_writes_guest_dispatcher_headers() {
        let processes = ProcessTable::new();
        let process = processes
            .create_process(1, 0x8200_0000, 0x8200_1000)
            .unwrap();
        processes
            .map_memory(
                process,
                GuestAddress(0x1000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let header = GuestDispatcherHeader {
            object_type: 0,
            flags: 0,
            size_or_hand: 4,
            inserted_or_debug_active: 0,
            signal_state: 1,
            wait_list_forward: 0x1000,
            wait_list_backward: 0x1000,
        };
        processes
            .write_dispatcher_header(process, GuestAddress(0x1000), header)
            .unwrap();
        assert_eq!(
            processes.read_dispatcher_header(process, GuestAddress(0x1000)),
            Ok(header)
        );
    }

    #[test]
    fn process_table_reads_and_writes_guest_object_headers() {
        let processes = ProcessTable::new();
        let process = processes
            .create_process(1, 0x8200_0000, 0x8200_1000)
            .unwrap();
        processes
            .map_memory(
                process,
                GuestAddress(0x2000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let header = GuestObjectHeader {
            pointer_count: 1,
            handle_count: 2,
            object_type_pointer: 0x8200_0100,
            flags: 0,
            hash_index: -1,
            padding: 0,
        };
        processes
            .write_object_header(process, GuestAddress(0x2000), header)
            .unwrap();
        assert_eq!(
            processes.read_object_header(process, GuestAddress(0x2000)),
            Ok(header)
        );
    }

    #[test]
    fn process_lifecycle_and_thread_ownership_are_validated() {
        let processes = ProcessTable::new();
        let process = processes
            .create_process(0xCAFE, 0x8200_0000, 0x8200_2000)
            .unwrap();
        processes.attach_thread(process, 10).unwrap();
        assert_eq!(
            processes.attach_thread(process, 10),
            Err(KernelError::InvalidParameter)
        );
        assert_eq!(processes.start_process(process), Ok(()));
        assert_eq!(processes.detach_thread(process, 10), Ok(true));
        assert_eq!(processes.detach_thread(process, 10), Ok(false));
        processes.attach_thread(process, 11).unwrap();
        processes
            .terminate_process(process, STATUS_SUCCESS)
            .unwrap();
        assert_eq!(
            processes.process(process).unwrap().state,
            GuestProcessState::Terminated
        );
        assert_eq!(
            processes.attach_thread(process, 12),
            Err(KernelError::InvalidParameter)
        );
        assert_eq!(
            processes.map_memory(
                process,
                GuestAddress(0x2000),
                0x100,
                MemoryPermissions::READ_WRITE
            ),
            Err(KernelError::InvalidParameter)
        );
    }

    fn scheduler_thread(id: u32, priority: i8, affinity: u32) -> GuestThread {
        let mut thread = GuestThread::new(
            id,
            0x10000 + id * 0x5000,
            0x4000,
            0x8000 + id * 4,
            0,
            priority,
            affinity,
        )
        .unwrap();
        thread.make_ready().unwrap();
        thread
    }

    #[test]
    fn scheduler_selects_highest_priority_eligible_thread() {
        let scheduler = GuestScheduler::new();
        scheduler
            .register_thread(scheduler_thread(1, 4, 0b000001))
            .unwrap();
        scheduler
            .register_thread(scheduler_thread(2, 12, 0b000001))
            .unwrap();
        scheduler
            .register_thread(scheduler_thread(3, 20, 0b000010))
            .unwrap();
        assert_eq!(scheduler.schedule_next(0), Ok(Some(2)));
        assert_eq!(scheduler.schedule_next(1), Ok(Some(3)));
        assert_eq!(scheduler.running_thread(0), Ok(Some(2)));
        assert_eq!(scheduler.running_thread(1), Ok(Some(3)));
    }

    #[test]
    fn scheduler_preemption_yield_and_suspend_update_states() {
        let scheduler = GuestScheduler::new();
        scheduler
            .register_thread(scheduler_thread(1, 4, 0b000001))
            .unwrap();
        scheduler
            .register_thread(scheduler_thread(2, 12, 0b000001))
            .unwrap();
        assert_eq!(scheduler.schedule_next(0), Ok(Some(2)));
        assert_eq!(scheduler.preempt(0), Ok(Some(2)));
        scheduler.suspend_thread(2).unwrap();
        assert_eq!(scheduler.schedule_next(0), Ok(Some(1)));
        scheduler.resume_thread(2).unwrap();
        assert_eq!(scheduler.preempt(0), Ok(Some(2)));
        scheduler.yield_thread(2).unwrap();
        assert_eq!(scheduler.thread(2).unwrap().state, GuestThreadState::Ready);
    }

    #[test]
    fn scheduler_wait_and_wake_transition_guest_thread_states() {
        let scheduler = GuestScheduler::new();
        scheduler
            .register_thread(scheduler_thread(44, 8, 0b000001))
            .unwrap();
        assert_eq!(scheduler.schedule_next(0), Ok(Some(44)));
        scheduler.wait_thread(44).unwrap();
        assert_eq!(
            scheduler.thread(44).unwrap().state,
            GuestThreadState::Waiting
        );
        assert_eq!(scheduler.running_thread(0), Ok(None));
        scheduler.wake_thread(44).unwrap();
        assert_eq!(scheduler.thread(44).unwrap().state, GuestThreadState::Ready);
    }

    #[test]
    fn scheduler_enforces_affinity_and_terminates_running_threads() {
        let scheduler = GuestScheduler::new();
        scheduler
            .register_thread(scheduler_thread(7, 8, 0b000001))
            .unwrap();
        assert_eq!(scheduler.schedule_next(0), Ok(Some(7)));
        assert_eq!(scheduler.set_affinity(7, 0b000010), Ok(0b000001));
        assert_eq!(scheduler.running_thread(0), Ok(None));
        assert_eq!(scheduler.schedule_next(1), Ok(Some(7)));
        scheduler.terminate_thread(7, STATUS_SUCCESS).unwrap();
        assert_eq!(
            scheduler.thread(7).unwrap().state,
            GuestThreadState::Terminated
        );
        assert_eq!(scheduler.running_thread(1), Ok(None));
        assert_eq!(
            scheduler.schedule_next(6),
            Err(KernelError::InvalidParameter)
        );
    }

    #[test]
    fn canonical_exports_bind_to_syscalls_and_update_implementation_state() {
        let registry = KernelModuleRegistry::new();
        registry.register_reference_catalog().unwrap();
        let symbol = KernelImportSymbol::Name("KeSetEvent".to_owned());
        let descriptor = registry.resolve("xboxkrnl.exe", &symbol).unwrap();
        assert!(!descriptor.implemented);

        let exports = KernelExportTable::default();
        let bound = exports
            .bind_export(
                &registry,
                "xboxkrnl.exe",
                &symbol,
                Arc::new(|args| Ok(args.first().copied().unwrap_or_default() + 1)),
            )
            .unwrap();
        assert!(bound.implemented);
        assert_eq!(
            exports.dispatch_syscall(descriptor.syscall_id, &[41]),
            Ok(42)
        );
        assert!(
            registry
                .resolve("xboxkrnl.exe", &symbol)
                .unwrap()
                .implemented
        );
    }

    #[test]
    fn export_binding_rejects_variable_symbols() {
        let registry = KernelModuleRegistry::new();
        registry.register_reference_catalog().unwrap();
        let variable = XBOXKRNL_EXPORTS
            .iter()
            .find(|export| export.kind == KernelExportKind::Variable)
            .unwrap();
        let exports = KernelExportTable::default();
        assert_eq!(
            exports.bind_export(
                &registry,
                "xboxkrnl.exe",
                &KernelImportSymbol::Ordinal(variable.ordinal),
                Arc::new(|_| Ok(0)),
            ),
            Err(KernelError::ObjectTypeMismatch)
        );
    }

    #[test]
    fn kernel_syscall_ids_dispatch_native_shims() {
        let exports = KernelExportTable::default();
        exports
            .register_syscall(
                0x1_0123,
                Arc::new(|args| {
                    if args.len() != 2 {
                        return Err(STATUS_INVALID_PARAMETER);
                    }
                    Ok(args[0] + args[1])
                }),
            )
            .unwrap();
        assert_eq!(exports.dispatch_syscall(0x1_0123, &[10, 20]), Ok(30));
        assert_eq!(
            exports.dispatch_syscall(0x1_0123, &[10]),
            Err(STATUS_INVALID_PARAMETER)
        );
        assert_eq!(
            exports.dispatch_syscall(0x2_0123, &[]),
            Err(STATUS_NOT_SUPPORTED)
        );
        assert_eq!(
            exports.register_syscall(0x1_0123, Arc::new(|_| Ok(0))),
            Err(KernelError::DuplicateSyscall)
        );
    }

    #[test]
    fn ppc_call_argument_reader_uses_xenia_stack_slots_and_declared_widths() {
        let mut context = PpcState::default();
        for index in 0..8 {
            context.gpr[index + 3] = 0x1_0000_0000 + index as u64;
        }
        context.gpr[1] = 0x10000;
        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0x10000), 0x100);
        memory
            .write_u32_be(GuestAddress(0x10054), 0xDEAD_BEEF)
            .unwrap();
        memory
            .write_u64_be(GuestAddress(0x1005C), 0x1122_3344_5566_7788)
            .unwrap();
        let widths = [
            PpcArgumentWidth::U32,
            PpcArgumentWidth::U32,
            PpcArgumentWidth::U32,
            PpcArgumentWidth::U32,
            PpcArgumentWidth::U32,
            PpcArgumentWidth::U32,
            PpcArgumentWidth::U32,
            PpcArgumentWidth::U32,
            PpcArgumentWidth::U32,
            PpcArgumentWidth::U64,
        ];
        let arguments = collect_ppc_call_arguments(&context, &memory, &widths).unwrap();
        assert_eq!(&arguments[..8], &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(arguments[8], 0xDEAD_BEEF);
        assert_eq!(arguments[9], 0x1122_3344_5566_7788);
    }

    #[test]
    fn ppc_call_argument_reader_rejects_unmapped_stack_arguments() {
        let mut context = PpcState::default();
        context.gpr[1] = 0x20000;
        let memory = crate::memory::GuestMemory::new(GuestAddress(0x10000), 0x100);
        let result = collect_ppc_call_arguments(&context, &memory, &[PpcArgumentWidth::U32; 9]);
        assert!(matches!(
            result,
            Err(PpcCallArgumentError::GuestMemory(
                crate::memory::MemoryError::OutOfBounds
            ))
        ));
    }

    #[test]
    fn ppc_syscall_bridge_marshals_register_arguments_and_return_value() {
        let kernel = KernelRuntime::new().unwrap();
        kernel
            .exports
            .register_syscall(
                0x1_2345,
                Arc::new(|arguments| {
                    assert_eq!(arguments, &[1, 2, 3, 4, 5, 6, 7, 8]);
                    Ok(arguments.iter().sum())
                }),
            )
            .unwrap();

        let mut context = PpcState::default();
        for (index, register) in (3..11).enumerate() {
            context.gpr[register] = index as u64 + 1;
        }
        kernel.dispatch_ppc_syscall(&mut context, 0x1_2345);
        assert_eq!(context.gpr[3], 36);
    }

    #[test]
    fn kernel_runtime_persists_guest_context_after_thread_syscall() {
        let kernel = KernelRuntime::new().unwrap();
        kernel
            .exports
            .register_syscall(
                0x1_234A,
                Arc::new(|arguments| Ok(arguments[0] + arguments[1])),
            )
            .unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(925, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 19;
        context.gpr[4] = 23;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 925, 0x1_234A);
        assert_eq!(context.gpr[3], 42);
        assert_eq!(kernel.scheduler.load_context(925).unwrap(), context);
    }

    #[test]
    fn ppc_trap_completion_dispatches_typed_stack_arguments() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let thread_id = 74;
        kernel
            .create_thread(process_id, scheduler_thread(thread_id, 8, 0x3F))
            .unwrap();
        kernel
            .exports
            .register_contextual_syscall(
                0x1234,
                Arc::new(move |call, arguments| {
                    assert_eq!(call.process_id, process_id);
                    assert_eq!(call.thread_id, thread_id);
                    assert_eq!(arguments.len(), 9);
                    Ok(arguments[0] + arguments[8])
                }),
            )
            .unwrap();
        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0x10000), 0x100);
        memory.write_u32_be(GuestAddress(0x10054), 90).unwrap();
        let mut gpr = [0; 32];
        for index in 0..8 {
            gpr[index + 3] = (index as u64 + 1) * 10;
        }
        gpr[1] = 0x10000;
        let mut context = PpcState {
            pc: 0x1000,
            lr: 0x2000,
            gpr,
            ..PpcState::default()
        };

        kernel
            .complete_ppc_trap_for_thread_with_memory(
                &mut context,
                &memory,
                thread_id,
                0x1000,
                0,
                0x1234,
                &[PpcArgumentWidth::U32; 9],
            )
            .unwrap();

        assert_eq!(context.gpr[3], 100);
        assert_eq!(context.pc, 0x1004);
        assert_eq!(
            kernel.scheduler.load_context(thread_id).unwrap().gpr[3],
            100
        );
    }

    #[test]
    fn ppc_syscall_bridge_returns_ntstatus_in_guest_r3() {
        let kernel = KernelRuntime::new().unwrap();
        kernel
            .exports
            .register_syscall(0x1_2346, Arc::new(|_| Err(STATUS_INVALID_PARAMETER)))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xDEAD_BEEF;
        kernel.dispatch_ppc_syscall(&mut context, 0x1_2346);
        assert_eq!(context.gpr[3], STATUS_INVALID_PARAMETER as u32 as u64);
    }

    #[test]
    fn kernel_runtime_queries_system_time_into_guest_big_endian_memory() {
        let kernel = KernelRuntime::new().unwrap();
        let query = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeQuerySystemTime".to_owned()),
            )
            .unwrap();
        assert!(query.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(915, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 915, query.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        let bytes = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0xA000), 8)
            .unwrap();
        let ticks = u64::from_be_bytes(bytes.try_into().unwrap());
        assert!(ticks > 116_444_736_000_000_000);

        context.gpr[3] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 915, query.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
    }

    #[test]
    fn kernel_runtime_binds_and_dispatches_legacy_timer_aliases() {
        let kernel = KernelRuntime::new().unwrap();
        let initialize = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeInitializeTimerEx".to_owned()),
            )
            .unwrap();
        let set = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetTimer".to_owned()),
            )
            .unwrap();
        let cancel = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeCancelTimer".to_owned()),
            )
            .unwrap();
        assert!(initialize.implemented);
        assert!(set.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x200,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process,
                GuestAddress(0xA100),
                &(-10_000_000_i64).to_be_bytes(),
            )
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(914, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 914, initialize.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);

        context.gpr[3] = 0xA000;
        context.gpr[4] = 0xA100;
        context.gpr[5] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 914, set.syscall_id);
        assert_eq!(context.gpr[3], 0);

        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 914, cancel.syscall_id);
        assert_eq!(context.gpr[3], 1);
    }

    #[test]
    fn kernel_runtime_suspends_and_resumes_guest_thread_with_nested_counts() {
        let kernel = KernelRuntime::new().unwrap();
        let suspend = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSuspendThread".to_owned()),
            )
            .unwrap();
        let resume = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeResumeThread".to_owned()),
            )
            .unwrap();
        assert!(suspend.implemented);
        assert!(resume.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(929, 8, 0x3F),
            )
            .unwrap();
        kernel.schedule_next(0).unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0x9000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 929, suspend.syscall_id);
        assert_eq!(context.gpr[3], 0);
        assert_eq!(
            kernel.scheduler.thread(929).unwrap().state,
            GuestThreadState::Suspended
        );

        context.gpr[3] = 0x9000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 929, suspend.syscall_id);
        assert_eq!(context.gpr[3], 1);
        let guest_thread = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
            .unwrap();
        assert_eq!(
            GuestKThread::decode(&guest_thread).unwrap().suspend_count(),
            2
        );

        context.gpr[3] = 0x9000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 929, resume.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        assert_eq!(
            kernel.scheduler.thread(929).unwrap().state,
            GuestThreadState::Suspended
        );

        context.gpr[3] = 0x9000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 929, resume.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        assert_eq!(
            kernel.scheduler.thread(929).unwrap().state,
            GuestThreadState::Ready
        );
        let guest_thread = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
            .unwrap();
        assert_eq!(
            GuestKThread::decode(&guest_thread).unwrap().suspend_count(),
            0
        );
    }

    #[test]
    fn kernel_runtime_sets_guest_thread_affinity_and_reports_previous_active_cpu() {
        let kernel = KernelRuntime::new().unwrap();
        let set_affinity = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetAffinityThread".to_owned()),
            )
            .unwrap();
        assert!(set_affinity.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(928, 8, 0x3F),
            )
            .unwrap();
        kernel.schedule_next(1).unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0x9000;
        context.gpr[4] = 1;
        context.gpr[5] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 928, set_affinity.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        let previous_affinity = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0xA000), 4)
            .unwrap();
        assert_eq!(u32::from_be_bytes(previous_affinity.try_into().unwrap()), 2);
        let thread = kernel.scheduler.thread(928).unwrap();
        assert_eq!(thread.affinity_mask, 1);
        assert_eq!(thread.state, GuestThreadState::Ready);
        assert_eq!(kernel.scheduler.running_thread(1).unwrap(), None);
    }

    #[test]
    fn kernel_runtime_reports_platform_guest_tick_frequency() {
        let kernel = KernelRuntime::new().unwrap();
        let frequency = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeQueryPerformanceFrequency".to_owned()),
            )
            .unwrap();
        assert!(frequency.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(927, 8, 0x3F))
            .unwrap();
        let mut context = PpcState::default();
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 927, frequency.syscall_id);
        assert_eq!(context.gpr[3], DEFAULT_GUEST_TICK_FREQUENCY);
    }

    #[test]
    fn kernel_runtime_stalls_guest_processor_for_requested_microseconds() {
        let kernel = KernelRuntime::new().unwrap();
        let stall = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeStallExecutionProcessor".to_owned()),
            )
            .unwrap();
        assert!(stall.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(924, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 10;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 924, stall.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
    }

    #[test]
    fn kernel_runtime_queries_and_sets_guest_thread_base_priority() {
        let kernel = KernelRuntime::new().unwrap();
        let query = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeQueryBasePriorityThread".to_owned()),
            )
            .unwrap();
        let set = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetBasePriorityThread".to_owned()),
            )
            .unwrap();
        let set_priority = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetPriorityThread".to_owned()),
            )
            .unwrap();
        let set_disable_boost = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetDisableBoostThread".to_owned()),
            )
            .unwrap();
        assert!(query.implemented);
        assert!(set.implemented);
        assert!(set_priority.implemented);
        assert!(set_disable_boost.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(923, 8, 0x3F),
            )
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0x9000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, query.syscall_id);
        assert_eq!(context.gpr[3], 8);

        context.gpr[3] = 0x9000;
        context.gpr[4] = 12;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, set.syscall_id);
        assert_eq!(context.gpr[3], 8);
        assert_eq!(kernel.scheduler.thread(923).unwrap().priority, 12);
        let guest_thread = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
            .unwrap();
        assert_eq!(GuestKThread::decode(&guest_thread).unwrap().priority(), 12);

        context.gpr[3] = 0x9000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, query.syscall_id);
        assert_eq!(context.gpr[3], 12);

        context.gpr[3] = 0x9000;
        context.gpr[4] = 14;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, set_priority.syscall_id);
        assert_eq!(context.gpr[3], 12);
        assert_eq!(kernel.scheduler.thread(923).unwrap().priority, 14);
        context.gpr[3] = 0x9000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, query.syscall_id);
        assert_eq!(context.gpr[3], 14);

        context.gpr[3] = 0x9000;
        context.gpr[4] = 1;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, set_disable_boost.syscall_id);
        assert_eq!(context.gpr[3], 0);
        let guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_thread.boost_disabled(), 1);

        context.gpr[3] = 0x9000;
        context.gpr[4] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, set_disable_boost.syscall_id);
        assert_eq!(context.gpr[3], 1);
        let guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_thread.boost_disabled(), 0);
    }

    #[test]
    fn nt_yield_execution_releases_the_current_guest_cpu() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x30000),
                0x4000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let thread_id = 91;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x8000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x8200_1000, 0, 8, 0x3F).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        let descriptor = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("NtYieldExecution".to_owned()),
            )
            .unwrap();
        assert!(descriptor.implemented);

        let mut context = PpcState::default();
        kernel.dispatch_ppc_syscall_for_thread(&mut context, thread_id, descriptor.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
        assert_eq!(kernel.scheduler.active_cpu(thread_id), None);
    }

    #[test]
    fn rtl_initialize_critical_section_writes_guest_layout_and_rejects_bad_pointers() {
        let kernel = KernelRuntime::new().unwrap();
        let descriptor = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("RtlInitializeCriticalSection".to_owned()),
            )
            .unwrap();
        assert_eq!(descriptor.ordinal, 0x012E);
        assert!(descriptor.implemented);
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(922, 8, 0x3F))
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(process, GuestAddress(0xA000), &[0xAA; 0x100])
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA020;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 922, descriptor.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        let bytes = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0xA020), 0x1C)
            .unwrap();
        assert_eq!(bytes[0], 1);
        assert_eq!(&bytes[1..0x10], &[0; 15]);
        assert_eq!(&bytes[0x10..0x14], &(-1_i32).to_be_bytes());
        assert_eq!(&bytes[0x14..], &[0; 8]);
        assert_eq!(
            kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0xA01F), 1)
                .unwrap(),
            vec![0xAA]
        );
        assert_eq!(
            kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0xA03C), 1)
                .unwrap(),
            vec![0xAA]
        );

        for address in [0_u64, 0xA001, 0xA0F0, 0xB000, 0x1_0000_A020] {
            context.gpr[3] = address;
            kernel.dispatch_ppc_syscall_for_thread(&mut context, 922, descriptor.syscall_id);
            assert_eq!(context.gpr[3] as u32, STATUS_INVALID_PARAMETER as u32);
        }
    }

    #[test]
    fn nt_virtual_memory_allocates_without_a_base_for_commit_alone_with_nozero() {
        // The D3D runtime of a real title calls NtAllocateVirtualMemory(base 0, 0x100030,
        // 0x60801000 = COMMIT | NOZERO | LARGE_PAGES | HEAP, READWRITE): Canary allocates a fresh
        // range, and the title skips its whole initialization step when this fails.
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let thread_id = 918;
        kernel
            .create_thread(process_id, scheduler_thread(thread_id, 8, 0x3F))
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let (pointer_base, pointer_size) = (GuestAddress(0xC000), GuestAddress(0xC004));
        kernel
            .processes
            .write_memory(process_id, pointer_base, 0)
            .unwrap();
        kernel
            .processes
            .write_memory(process_id, pointer_size, 0x0010_0030)
            .unwrap();
        let allocate = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("NtAllocateVirtualMemory".to_owned()),
            )
            .unwrap();
        let result = kernel.exports.dispatch_syscall_with_context(
            KernelCallContext {
                process_id,
                thread_id,
            },
            allocate.syscall_id,
            &[0xC000, 0xC004, 0x6080_1000, 4, 0],
        );
        assert_eq!(result, Ok(0));
        let base = kernel
            .processes
            .read_memory(process_id, pointer_base)
            .unwrap();
        assert_ne!(base, 0);
        assert!(
            kernel
                .processes
                .query_memory(process_id, GuestAddress(base))
                .unwrap()
                .permissions
                .write
        );
        // COMMIT alone at a base that was never reserved is still refused.
        kernel
            .processes
            .write_memory(process_id, pointer_base, 0x7000_0000)
            .unwrap();
        let committed_unreserved = kernel.exports.dispatch_syscall_with_context(
            KernelCallContext {
                process_id,
                thread_id,
            },
            allocate.syscall_id,
            &[0xC000, 0xC004, 0x1000, 4, 0],
        );
        assert!(committed_unreserved.is_err());
    }

    #[test]
    fn nt_virtual_memory_commits_small_sbrk_pages_inside_large_reservation() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let thread_id = 917;
        kernel
            .create_thread(process_id, scheduler_thread(thread_id, 8, 0x3F))
            .unwrap();
        let pointer_base = GuestAddress(0xC000);
        let pointer_size = GuestAddress(0xC004);
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_memory(process_id, pointer_base, 0)
            .unwrap();
        kernel
            .processes
            .write_memory(process_id, pointer_size, 0x1F00_0000)
            .unwrap();
        let allocate = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("NtAllocateVirtualMemory".to_owned()),
            )
            .unwrap();
        let invoke = |flags: u64| {
            kernel.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id,
                },
                allocate.syscall_id,
                &[0xC000, 0xC004, flags, 4, 0],
            )
        };
        assert_eq!(invoke(0x2000), Ok(0));
        let base = kernel
            .processes
            .read_memory(process_id, pointer_base)
            .unwrap();
        assert_eq!(
            kernel
                .processes
                .query_memory(process_id, GuestAddress(base))
                .unwrap()
                .size,
            0x1F00_0000
        );
        kernel
            .processes
            .write_memory(process_id, pointer_size, 0x1_0000)
            .unwrap();
        assert_eq!(invoke(0x1000), Ok(0));
        assert!(
            kernel
                .processes
                .query_memory(process_id, GuestAddress(base))
                .unwrap()
                .permissions
                .write
        );
        let next = base + 0x10000;
        kernel
            .processes
            .write_memory(process_id, pointer_base, next)
            .unwrap();
        assert_eq!(invoke(0x1000), Ok(0));
        assert!(
            kernel
                .processes
                .query_memory(process_id, GuestAddress(next))
                .unwrap()
                .permissions
                .write
        );
        assert!(
            !kernel
                .processes
                .query_memory(process_id, GuestAddress(next + 0x10000))
                .unwrap()
                .permissions
                .read
        );
        kernel
            .processes
            .write_memory(process_id, pointer_base, base)
            .unwrap();
        let release = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("NtFreeVirtualMemory".to_owned()),
            )
            .unwrap();
        assert_eq!(
            kernel.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id,
                },
                release.syscall_id,
                &[0xC000, 0xC004, 0x8000, 0],
            ),
            Ok(0)
        );
        assert_eq!(
            kernel
                .processes
                .read_memory(process_id, pointer_size)
                .unwrap(),
            0x1F00_0000
        );
        assert!(
            kernel
                .processes
                .query_memory(process_id, GuestAddress(next))
                .is_err()
        );
    }

    #[test]
    fn nt_allocate_virtual_memory_reserves_then_commits_guest_region() {
        let kernel = KernelRuntime::new().unwrap();
        let descriptor = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("NtAllocateVirtualMemory".to_owned()),
            )
            .unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(918, 8, 0x3F))
            .unwrap();
        kernel
            .processes
            .write_memory(process, GuestAddress(0xA000), 0)
            .unwrap();
        kernel
            .processes
            .write_memory(process, GuestAddress(0xA004), 0x2000)
            .unwrap();

        let mut state = PpcState::default();
        state.gpr[3] = 0xA000;
        state.gpr[4] = 0xA004;
        state.gpr[5] = 0x2000;
        state.gpr[6] = 0x04;
        kernel.dispatch_ppc_syscall_for_thread(&mut state, 918, descriptor.syscall_id);
        assert_eq!(state.gpr[3], STATUS_SUCCESS as u32 as u64);
        let base = kernel
            .processes
            .read_memory(process, GuestAddress(0xA000))
            .unwrap();
        let size = kernel
            .processes
            .read_memory(process, GuestAddress(0xA004))
            .unwrap();
        assert_eq!(size, 0x10000);
        let reserved = kernel
            .processes
            .query_memory(process, GuestAddress(base))
            .unwrap();
        assert_eq!(reserved.size, size as usize);
        assert!(!reserved.permissions.read);
        assert!(!reserved.permissions.write);

        state.gpr[3] = 0xA000;
        state.gpr[4] = 0xA004;
        state.gpr[5] = 0x1000;
        state.gpr[6] = 0x04;
        kernel.dispatch_ppc_syscall_for_thread(&mut state, 918, descriptor.syscall_id);
        assert_eq!(state.gpr[3], STATUS_SUCCESS as u32 as u64);
        let committed = kernel
            .processes
            .query_memory(process, GuestAddress(base))
            .unwrap();
        assert!(committed.permissions.read);
        assert!(committed.permissions.write);
    }

    #[test]
    fn ppc_guest_pointers_allow_canonical_sign_extension_only() {
        assert_eq!(guest_ppc_pointer(0x8239_CEB4), Ok(0x8239_CEB4));
        assert_eq!(guest_ppc_pointer(0xFFFF_FFFF_8239_CEB4), Ok(0x8239_CEB4));
        assert_eq!(
            guest_ppc_pointer(0x0000_0001_8239_CEB4),
            Err(STATUS_INVALID_PARAMETER)
        );
    }

    #[test]
    fn rtl_critical_section_recursion_and_memory_statistics_follow_guest_abi() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(919, 8, 0x3F),
            )
            .unwrap();
        let invoke = |name: &str, argument: u64| -> u64 {
            let descriptor = kernel
                .modules
                .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(name.to_owned()))
                .unwrap();
            assert!(descriptor.implemented);
            let mut state = PpcState::default();
            state.gpr[3] = argument;
            kernel.dispatch_ppc_syscall_for_thread(&mut state, 919, descriptor.syscall_id);
            state.gpr[3]
        };
        assert_eq!(invoke("RtlInitializeCriticalSection", 0xA000), 0);
        assert_eq!(invoke("RtlTryEnterCriticalSection", 0xA000), 1);
        assert_eq!(invoke("RtlEnterCriticalSection", 0xA000), 0);
        let bytes = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0xA000), 0x1C)
            .unwrap();
        assert_eq!(&bytes[0x10..0x14], &1_i32.to_be_bytes());
        assert_eq!(&bytes[0x14..0x18], &2_u32.to_be_bytes());
        assert_eq!(&bytes[0x18..0x1C], &0x9000_u32.to_be_bytes());
        assert_eq!(invoke("RtlLeaveCriticalSection", 0xA000), 0);
        assert_eq!(invoke("RtlLeaveCriticalSection", 0xA000), 0);
        let bytes = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0xA000), 0x1C)
            .unwrap();
        assert_eq!(&bytes[0x10..0x14], &(-1_i32).to_be_bytes());
        assert_eq!(&bytes[0x18..0x1C], &[0; 4]);
        assert_eq!(
            invoke("RtlLeaveCriticalSection", 0xA000) as u32,
            STATUS_MUTANT_NOT_OWNED as u32
        );

        kernel
            .processes
            .write_guest_bytes(process, GuestAddress(0xA100), &(104_u32).to_be_bytes())
            .unwrap();
        assert_eq!(invoke("MmQueryStatistics", 0xA100), 0);
        let stats = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0xA100), 104)
            .unwrap();
        assert_eq!(&stats[0..4], &104_u32.to_be_bytes());
        assert_eq!(&stats[4..8], &0x20000_u32.to_be_bytes());
        assert_eq!(&stats[100..104], &0x1FFFF_u32.to_be_bytes());
        assert_eq!(
            invoke("MmQueryStatistics", 0) as u32,
            STATUS_INVALID_PARAMETER as u32
        );
    }

    #[test]
    fn kernel_runtime_manages_thread_local_storage_per_guest_thread() {
        let kernel = KernelRuntime::new().unwrap();
        let allocate = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeTlsAlloc".to_owned()),
            )
            .unwrap();
        let free = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeTlsFree".to_owned()),
            )
            .unwrap();
        let get = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeTlsGetValue".to_owned()),
            )
            .unwrap();
        let set = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeTlsSetValue".to_owned()),
            )
            .unwrap();
        assert!(allocate.implemented);
        assert!(free.implemented);
        assert!(get.implemented);
        assert!(set.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(920, 8, 0x3F))
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(921, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 920, allocate.syscall_id);
        assert_eq!(context.gpr[3], 0);
        let slot = context.gpr[3];

        context.gpr[4] = 0xDEAD_BEEF;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 920, set.syscall_id);
        assert_eq!(context.gpr[3], 1);

        context.gpr[3] = slot;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 920, get.syscall_id);
        assert_eq!(context.gpr[3], 0xDEAD_BEEF);

        context.gpr[3] = slot;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 921, get.syscall_id);
        assert_eq!(context.gpr[3], 0);

        context.gpr[3] = slot;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 920, free.syscall_id);
        assert_eq!(context.gpr[3], 1);

        context.gpr[3] = slot;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 920, get.syscall_id);
        assert_eq!(context.gpr[3], 0);

        context.gpr[3] = u32::MAX as u64;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 920, free.syscall_id);
        assert_eq!(context.gpr[3], 0);
    }

    #[test]
    fn kernel_runtime_gets_and_sets_current_process_type() {
        let kernel = KernelRuntime::new().unwrap();
        let get = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeGetCurrentProcessType".to_owned()),
            )
            .unwrap();
        let set = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetCurrentProcessType".to_owned()),
            )
            .unwrap();
        assert!(get.implemented);
        assert!(set.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(917, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 917, get.syscall_id);
        assert_eq!(context.gpr[3], 0);

        context.gpr[3] = 2;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 917, set.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);

        context.gpr[3] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 917, get.syscall_id);
        assert_eq!(context.gpr[3], 2);

        context.gpr[3] = 3;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 917, set.syscall_id);
        assert_eq!(context.gpr[3], STATUS_INVALID_PARAMETER as u32 as u64);
    }

    #[test]
    fn kernel_runtime_terminates_guest_thread_through_runtime_api() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(917, 8, 0x3F),
            )
            .unwrap();

        kernel.terminate_thread(917, STATUS_SUCCESS).unwrap();
        assert_eq!(
            kernel.scheduler.thread(917).unwrap().state,
            GuestThreadState::Terminated
        );
        assert!(
            !kernel
                .processes
                .process(process)
                .unwrap()
                .threads
                .contains(&917)
        );
        let guest_thread = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
            .unwrap();
        let guest_thread = GuestKThread::decode(&guest_thread).unwrap();
        assert_eq!(
            guest_thread.thread_state(),
            Some(GuestKThreadState::Terminated)
        );
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0x9000))
                .unwrap()
                .signal_state,
            1
        );
    }

    #[test]
    fn kernel_runtime_exposes_system_and_interrupt_time_shims() {
        let kernel = KernelRuntime::new().unwrap();
        let system_time = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeQuerySystemTime".to_owned()),
            )
            .unwrap();
        let interrupt_time = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeQueryInterruptTime".to_owned()),
            )
            .unwrap();
        assert!(system_time.implemented);
        assert!(interrupt_time.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                8,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(916, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 916, system_time.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        let bytes = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0xA000), 8)
            .unwrap();
        let system_ticks = i64::from_be_bytes(bytes.try_into().unwrap());
        assert!(system_ticks > 116_444_736_000_000_000);
        let timestamp_bundle = kernel
            .processes
            .read_shared_kernel_bytes(KE_TIMESTAMP_BUNDLE_ADDRESS, KE_TIMESTAMP_BUNDLE_SIZE)
            .unwrap();
        let shared_system_ticks = u64::from_be_bytes(timestamp_bundle[8..16].try_into().unwrap());
        // The host clock tick may refresh the shared kernel timestamp
        // concurrently after KeQuerySystemTime returns, so exact equality
        // is not guaranteed. Both values must remain ordered and close.
        assert!(shared_system_ticks >= system_ticks as u64);
        assert!(shared_system_ticks - (system_ticks as u64) < 10_000_000);
        assert_eq!(&timestamp_bundle[20..24], &[0; 4]);

        context.gpr[3] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 916, interrupt_time.syscall_id);
        let first = context.gpr[3];
        let interrupt_bundle = kernel
            .processes
            .read_shared_kernel_bytes(KE_TIMESTAMP_BUNDLE_ADDRESS, 8)
            .unwrap();
        let shared_interrupt_ticks = u64::from_be_bytes(interrupt_bundle.try_into().unwrap());
        assert!(shared_interrupt_ticks >= first);
        assert!(shared_interrupt_ticks - first < 10_000_000);
        std::thread::sleep(Duration::from_millis(2));
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 916, interrupt_time.syscall_id);
        assert!(context.gpr[3] > first);
    }

    #[test]
    fn clock_millisecond_scaling_matches_canary_reference_boundaries() {
        // Derived from Clock::ScaleGuestDurationMillis in
        // canary_experimental/src/xenia/base/clock.cc: 0 and UINT32_MAX
        // are sentinels; other values truncate after scalar multiplication.
        for (numerator, denominator, input, expected) in [
            (1, 1, 0, 0),
            (1, 1, 400, 400),
            (1, 2, 1, 0),
            (3, 2, 5, 7),
            (2, 1, 500, 1000),
            (2, 1, u32::MAX - 1, u32::MAX),
            (3, 2, u32::MAX, u32::MAX),
        ] {
            let clock = KernelClock::new(1_000_000_000, numerator, denominator).unwrap();
            assert_eq!(
                clock.scale_guest_millis(input),
                expected,
                "scalar={numerator}/{denominator}, input={input}"
            );
        }
    }

    #[test]
    fn guest_clock_scalar_scales_relative_absolute_and_periodic_timeouts() {
        let processes = ProcessTable::new();
        let process_id = processes
            .create_process(1, 0x8200_0000, 0x8200_1000)
            .unwrap();
        processes
            .map_memory(
                process_id,
                GuestAddress(0xA000),
                8,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let clock = KernelClock::new(1_000_000_000, 2, 1).unwrap();

        processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0xA000),
                &(-100_000_i64).to_be_bytes(),
            )
            .unwrap();
        assert_eq!(
            nt_timeout_from_guest(&processes, &clock, process_id, 0xA000).unwrap(),
            Some(Duration::from_millis(20))
        );

        let absolute_due = clock.system_time_100ns() + 100_000;
        processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0xA000),
                &(absolute_due as i64).to_be_bytes(),
            )
            .unwrap();
        let absolute_timeout =
            nt_timeout_from_guest(&processes, &clock, process_id, 0xA000).unwrap();
        assert!(absolute_timeout.is_some_and(|duration| {
            (Duration::from_millis(19)..=Duration::from_millis(21)).contains(&duration)
        }));
        assert_eq!(clock.scale_guest_millis(5), 10);
        assert_eq!(clock.scale_guest_millis(u32::MAX), u32::MAX);
        let half_speed_clock = KernelClock::new(1_000_000_000, 1, 2).unwrap();
        assert_eq!(half_speed_clock.scale_guest_millis(u32::MAX), u32::MAX);
        assert_eq!(half_speed_clock.scale_guest_millis(5), 2);
    }

    #[test]
    fn clock_tick_decays_only_threads_scheduled_during_the_twenty_tick_interval() {
        let processes = ProcessTable::new();
        processes
            .map_shared_kernel_memory_at(
                KE_TIMESTAMP_BUNDLE_ADDRESS,
                KE_TIMESTAMP_BUNDLE_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let clock = KernelClock::new(1_000_000_000, 1, 1).unwrap();
        let scheduler = GuestScheduler::new();
        let guest_objects = Arc::new(Mutex::new(HashMap::new()));
        for thread_id in [0xA11, 0xA12] {
            let mut thread = GuestThread::new(
                thread_id,
                0x30000 + thread_id * 0x1000,
                0x4000,
                0x1000,
                0,
                8,
                1,
            )
            .unwrap();
            thread.make_ready().unwrap();
            scheduler.register_thread(thread).unwrap();
            scheduler.set_dynamic_priority(thread_id, 12).unwrap();
        }
        assert_eq!(scheduler.schedule_next(0), Ok(Some(0xA11)));

        let mut ticks_until_decay = 0;
        for _ in 0..20 {
            run_kernel_clock_tick(
                &processes,
                &clock,
                &scheduler,
                &guest_objects,
                &mut ticks_until_decay,
            );
        }

        let scheduled = scheduler.thread(0xA11).unwrap();
        let never_scheduled = scheduler.thread(0xA12).unwrap();
        assert_eq!(scheduled.priority, 8);
        assert_eq!(never_scheduled.priority, 12);
    }

    #[test]
    fn delayed_host_clock_ticks_preserve_elapsed_cadence_without_extra_cpu_decay() {
        let processes = ProcessTable::new();
        processes
            .map_shared_kernel_memory_at(
                KE_TIMESTAMP_BUNDLE_ADDRESS,
                KE_TIMESTAMP_BUNDLE_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let clock = KernelClock::new(1_000_000_000, 1, 1).unwrap();
        let scheduler = GuestScheduler::new();
        let bindings = Arc::new(Mutex::new(HashMap::new()));
        let mut thread = GuestThread::new(0xA13, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap();
        thread.make_ready().unwrap();
        scheduler.register_thread(thread).unwrap();
        scheduler.set_dynamic_priority(0xA13, 12).unwrap();
        scheduler.schedule_next(0).unwrap();

        let mut remainder = 0;
        run_kernel_clock_ticks(
            &processes,
            &clock,
            &scheduler,
            &bindings,
            &mut remainder,
            19,
        );
        assert_eq!(scheduler.thread(0xA13).unwrap().priority, 12);
        assert_eq!(remainder, 19);

        run_kernel_clock_ticks(&processes, &clock, &scheduler, &bindings, &mut remainder, 1);
        assert_eq!(scheduler.thread(0xA13).unwrap().priority, 8);
        assert_eq!(remainder, 0);

        // Host suspension advances the time counter, but does not imply
        // another CPU quantum or a second priority decay.
        run_kernel_clock_ticks(
            &processes,
            &clock,
            &scheduler,
            &bindings,
            &mut remainder,
            100,
        );
        assert_eq!(scheduler.thread(0xA13).unwrap().priority, 8);
        assert_eq!(remainder, 0);
    }

    #[test]
    fn timestamp_bundle_refreshes_without_guest_quanta() {
        let kernel = KernelRuntime::new().unwrap();
        let before = kernel
            .processes
            .read_shared_kernel_bytes(KE_TIMESTAMP_BUNDLE_ADDRESS, KE_TIMESTAMP_BUNDLE_SIZE)
            .unwrap();
        let before_interrupt = u64::from_be_bytes(before[0..8].try_into().unwrap());
        let before_system = u64::from_be_bytes(before[8..16].try_into().unwrap());
        // The clock worker is scheduled by the host; a fixed 5 ms sleep
        // does not guarantee it was dispatched on a loaded Windows runner.
        // Bound the wait while still requiring genuine autonomous progress.
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let after = kernel
                .processes
                .read_shared_kernel_bytes(KE_TIMESTAMP_BUNDLE_ADDRESS, KE_TIMESTAMP_BUNDLE_SIZE)
                .unwrap();
            let after_interrupt = u64::from_be_bytes(after[0..8].try_into().unwrap());
            let after_system = u64::from_be_bytes(after[8..16].try_into().unwrap());
            assert!(after_interrupt >= before_interrupt);
            assert!(after_system >= before_system);
            if after_interrupt > before_interrupt && after_system > before_system {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "kernel clock did not advance autonomously within one second"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn kernel_clock_uses_configured_guest_tick_frequency_for_all_tick_queries() {
        assert_eq!(
            KernelRuntime::with_tick_frequency(0).err(),
            Some(KernelError::InvalidParameter)
        );
        let kernel = KernelRuntime::with_tick_frequency(1_000_000_000).unwrap();
        let frequency = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeQueryPerformanceFrequency".to_owned()),
            )
            .unwrap();
        let interrupt_time = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeQueryInterruptTime".to_owned()),
            )
            .unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(1, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 1, frequency.syscall_id);
        assert_eq!(context.gpr[3], 1_000_000_000);

        kernel.dispatch_ppc_syscall_for_thread(&mut context, 1, interrupt_time.syscall_id);
        let first = context.gpr[3];
        std::thread::sleep(Duration::from_millis(2));
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 1, interrupt_time.syscall_id);
        assert!(context.gpr[3] > first);
        assert!(context.gpr[3] - first >= 1_000_000);
    }

    #[test]
    fn kernel_runtime_delays_guest_thread_and_restores_kthread_state() {
        let kernel = KernelRuntime::new().unwrap();
        let delay = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeDelayExecutionThread".to_owned()),
            )
            .unwrap();
        assert!(delay.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process,
                GuestAddress(0xA000),
                &(-1_000_000_i64).to_be_bytes(),
            )
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(915, 8, 0x3F),
            )
            .unwrap();
        kernel.schedule_next(0).unwrap();

        let worker_kernel = kernel.clone();
        let worker = std::thread::spawn(move || {
            let mut context = PpcState::default();
            context.gpr[3] = 0;
            context.gpr[4] = 0;
            context.gpr[5] = 0xA000;
            worker_kernel.dispatch_ppc_syscall_for_thread(&mut context, 915, delay.syscall_id);
            context.gpr[3]
        });

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut observed_waiting = false;
        while Instant::now() < deadline {
            let scheduler_waiting = kernel
                .scheduler
                .thread(915)
                .is_some_and(|thread| thread.state == GuestThreadState::Waiting);
            let guest_thread = kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
                .unwrap();
            let guest_waiting = GuestKThread::decode(&guest_thread).unwrap().thread_state()
                == Some(GuestKThreadState::Waiting);
            if scheduler_waiting && guest_waiting {
                observed_waiting = true;
                break;
            }
            std::thread::yield_now();
        }
        assert!(observed_waiting, "guest thread never entered Waiting state");
        assert_eq!(worker.join().unwrap(), STATUS_SUCCESS as u32 as u64);
        assert_eq!(
            kernel.scheduler.thread(915).unwrap().state,
            GuestThreadState::Ready
        );
        // A 100 ms sleep is 5,000,000 ticks of the 50 MHz time base, handed
        // to the interpreter on the next trap completion (and only once).
        assert_eq!(kernel.time_base_credit.swap(0, Ordering::AcqRel), 5_000_000);
        let guest_thread = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
            .unwrap();
        assert_eq!(
            GuestKThread::decode(&guest_thread).unwrap().thread_state(),
            Some(GuestKThreadState::Ready)
        );
    }

    #[test]
    fn terminating_guest_thread_interrupts_an_infinite_delay_wait() {
        let kernel = KernelRuntime::new().unwrap();
        let delay = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeDelayExecutionThread".to_owned()),
            )
            .unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                8,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(process, GuestAddress(0xA000), &i64::MIN.to_be_bytes())
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(917, 8, 0x3F),
            )
            .unwrap();
        kernel.schedule_next(0).unwrap();

        let worker_kernel = kernel.clone();
        let worker = std::thread::spawn(move || {
            let mut context = PpcState::default();
            context.gpr[3] = 0;
            context.gpr[4] = 0;
            context.gpr[5] = 0xA000;
            worker_kernel.dispatch_ppc_syscall_for_thread(&mut context, 917, delay.syscall_id);
            context.gpr[3]
        });

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut observed_waiting = false;
        while Instant::now() < deadline {
            if kernel
                .scheduler
                .thread(917)
                .is_some_and(|thread| thread.state == GuestThreadState::Waiting)
            {
                observed_waiting = true;
                break;
            }
            std::thread::yield_now();
        }
        assert!(
            observed_waiting,
            "guest thread did not enter the delay wait"
        );
        kernel.terminate_thread(917, STATUS_SUCCESS).unwrap();
        assert_eq!(
            worker.join().unwrap(),
            STATUS_THREAD_IS_TERMINATING as u32 as u64
        );
        assert_eq!(
            kernel.scheduler.thread(917).unwrap().state,
            GuestThreadState::Terminated
        );
        let guest_thread = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0x9000), GUEST_KTHREAD_SIZE)
            .unwrap();
        assert_eq!(
            GuestKThread::decode(&guest_thread).unwrap().thread_state(),
            Some(GuestKThreadState::Terminated)
        );
    }

    #[test]
    fn terminating_guest_process_interrupts_its_blocked_thread_wait() {
        let kernel = KernelRuntime::new().unwrap();
        let delay = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeDelayExecutionThread".to_owned()),
            )
            .unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                8,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(process, GuestAddress(0xA000), &i64::MIN.to_be_bytes())
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(918, 8, 0x3F),
            )
            .unwrap();
        kernel.schedule_next(0).unwrap();

        let worker_kernel = kernel.clone();
        let worker = std::thread::spawn(move || {
            let mut context = PpcState::default();
            context.gpr[3] = 0;
            context.gpr[4] = 0;
            context.gpr[5] = 0xA000;
            worker_kernel.dispatch_ppc_syscall_for_thread(&mut context, 918, delay.syscall_id);
            context.gpr[3]
        });

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut observed_waiting = false;
        while Instant::now() < deadline {
            if kernel
                .scheduler
                .thread(918)
                .is_some_and(|thread| thread.state == GuestThreadState::Waiting)
            {
                observed_waiting = true;
                break;
            }
            std::thread::yield_now();
        }
        assert!(
            observed_waiting,
            "guest process thread did not enter the delay wait"
        );
        kernel.terminate_process(process, STATUS_SUCCESS).unwrap();
        assert_eq!(
            worker.join().unwrap(),
            STATUS_THREAD_IS_TERMINATING as u32 as u64
        );
        assert_eq!(
            kernel.scheduler.thread(918).unwrap().state,
            GuestThreadState::Terminated
        );
    }

    #[test]
    fn kernel_runtime_dispatches_ke_wait_for_multiple_objects_wait_any() {
        let kernel = KernelRuntime::new().unwrap();
        let wait_multiple = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeWaitForMultipleObjects".to_owned()),
            )
            .unwrap();
        assert!(wait_multiple.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x400,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process,
                GuestAddress(0xA200),
                &[0x00, 0x00, 0xA0, 0x00, 0x00, 0x00, 0xA1, 0x00],
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(process, GuestAddress(0xA300), &0_i64.to_be_bytes())
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(914, 8, 0x3F),
            )
            .unwrap();
        kernel.schedule_next(0).unwrap();
        let first = kernel
            .create_event(process, GuestAddress(0xA000), false, false)
            .unwrap();
        let second = kernel
            .create_event(process, GuestAddress(0xA100), false, false)
            .unwrap();
        kernel.set_guest_event(second).unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 2;
        context.gpr[4] = 0xA200;
        context.gpr[5] = 1;
        context.gpr[6] = 0;
        context.gpr[7] = 0;
        context.gpr[8] = 0;
        context.gpr[9] = 0xA300;
        context.gpr[10] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 914, wait_multiple.syscall_id);
        assert_eq!(context.gpr[3], 1);
        assert_eq!(kernel.objects.signal_state(first), Ok(0));
        assert_eq!(kernel.objects.signal_state(second), Ok(0));
        assert_eq!(
            kernel.scheduler.thread(914).unwrap().state,
            GuestThreadState::Ready
        );
    }

    #[test]
    fn kernel_runtime_materializes_guest_wait_blocks_for_multiple_object_waits() {
        let kernel = KernelRuntime::new().unwrap();
        let wait_multiple = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeWaitForMultipleObjects".to_owned()),
            )
            .unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x500,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process,
                GuestAddress(0xA200),
                &[0x00, 0x00, 0xA0, 0x00, 0x00, 0x00, 0xA1, 0x00],
            )
            .unwrap();
        let original_blocks = vec![0xCC; GUEST_KWAIT_BLOCK_SIZE * 2];
        kernel
            .processes
            .write_guest_bytes(process, GuestAddress(0xA400), &original_blocks)
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(918, 8, 0x3F),
            )
            .unwrap();
        kernel.schedule_next(0).unwrap();
        let _first = kernel
            .create_event(process, GuestAddress(0xA000), false, false)
            .unwrap();
        let second = kernel
            .create_event(process, GuestAddress(0xA100), false, false)
            .unwrap();

        let waiting_kernel = kernel.clone();
        let wait_id = wait_multiple.syscall_id;
        let waiter = std::thread::spawn(move || {
            let mut context = PpcState::default();
            context.gpr[3] = 2;
            context.gpr[4] = 0xA200;
            context.gpr[5] = 1;
            context.gpr[6] = 0;
            context.gpr[7] = 0;
            context.gpr[8] = 0;
            context.gpr[9] = 0;
            context.gpr[10] = 0xA400;
            waiting_kernel.dispatch_ppc_syscall_for_thread(&mut context, 918, wait_id);
            context.gpr[3]
        });

        let mut live_blocks = None;
        for _ in 0..1000 {
            let bytes = kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0xA400), GUEST_KWAIT_BLOCK_SIZE * 2)
                .unwrap();
            if bytes != original_blocks {
                live_blocks = Some(bytes);
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let live_blocks = live_blocks.expect("guest wait blocks should be visible while waiting");
        let first_block = GuestKWaitBlock::decode(&live_blocks[..GUEST_KWAIT_BLOCK_SIZE]).unwrap();
        let second_block = GuestKWaitBlock::decode(&live_blocks[GUEST_KWAIT_BLOCK_SIZE..]).unwrap();
        assert_eq!(first_block.thread, 0x9000);
        assert_eq!(first_block.object, 0xA000);
        assert_eq!(first_block.next_wait_block, 0xA418);
        assert_eq!(first_block.wait_type, 1);
        assert_eq!(second_block.object, 0xA100);
        assert_eq!(second_block.next_wait_block, 0xA400);

        kernel.set_guest_event(second).unwrap();
        assert_eq!(waiter.join().unwrap(), 1);
        assert_eq!(
            kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0xA400), GUEST_KWAIT_BLOCK_SIZE * 2)
                .unwrap(),
            original_blocks
        );
    }

    #[test]
    fn terminating_guest_mutant_owner_marks_abi_abandoned_and_transfers_on_wait() {
        let kernel = KernelRuntime::new().unwrap();
        let initialize = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeInitializeMutant".to_owned()),
            )
            .unwrap();
        let wait = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeWaitForSingleObject".to_owned()),
            )
            .unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread_at(process, GuestAddress(0x8000), scheduler_thread(915, 8, 0x1))
            .unwrap();
        kernel
            .create_thread_at(process, GuestAddress(0x9000), scheduler_thread(916, 8, 0x2))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 1;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 915, initialize.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        kernel.terminate_thread(915, STATUS_SUCCESS).unwrap();

        let abandoned = GuestKMutant::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_KMUTANT_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(abandoned.owner(), 0);
        assert!(abandoned.abandoned());
        assert_eq!(abandoned.dispatcher_header().unwrap().signal_state, 1);

        assert_eq!(kernel.schedule_next(1).unwrap(), Some(916));
        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        context.gpr[7] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 916, wait.syscall_id);
        assert_eq!(context.gpr[3], STATUS_ABANDONED_WAIT_0 as u32 as u64);
        let acquired = GuestKMutant::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_KMUTANT_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(acquired.owner(), 0x9000);
        assert!(!acquired.abandoned());
        assert_eq!(acquired.dispatcher_header().unwrap().signal_state, 0);
    }

    #[test]
    fn kernel_runtime_initializes_sets_and_cancels_guest_timers() {
        let kernel = KernelRuntime::new().unwrap();
        let initialize = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeInitializeTimerEx".to_owned()),
            )
            .unwrap();
        let set = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetTimerEx".to_owned()),
            )
            .unwrap();
        let cancel = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeCancelTimer".to_owned()),
            )
            .unwrap();
        let wait = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeWaitForSingleObject".to_owned()),
            )
            .unwrap();
        assert!(initialize.implemented);
        assert!(set.implemented);
        assert!(cancel.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x200,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process,
                GuestAddress(0xA100),
                &(-10_000_000_i64).to_be_bytes(),
            )
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(913, 8, 0x3F),
            )
            .unwrap();
        kernel.schedule_next(0).unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 913, initialize.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        let initialized_timer = GuestKTimer::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_KTIMER_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(initialized_timer.due_time(), 0);
        assert_eq!(initialized_timer.dpc(), 0);
        assert_eq!(initialized_timer.period(), 0);
        assert_eq!(
            initialized_timer.table_bucket_entry().unwrap(),
            GuestListEntry {
                forward: 0xA018,
                backward: 0xA018,
            }
        );

        context.gpr[3] = 0xA000;
        context.gpr[4] = 0xA100;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 913, set.syscall_id);
        assert_eq!(context.gpr[3], 0);
        let armed_timer = GuestKTimer::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_KTIMER_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(armed_timer.due_time(), (-10_000_000_i64) as u64);
        assert_eq!(armed_timer.period(), 0);
        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 913, cancel.syscall_id);
        let cancelled_timer = GuestKTimer::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_KTIMER_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cancelled_timer.due_time(), 0);
        assert_eq!(context.gpr[3], 1);
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0xA000))
                .unwrap()
                .signal_state,
            0
        );

        kernel
            .processes
            .write_guest_bytes(process, GuestAddress(0xA100), &0_i64.to_be_bytes())
            .unwrap();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 0xA100;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 913, set.syscall_id);
        assert_eq!(context.gpr[3], 0);

        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        context.gpr[7] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 913, wait.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0xA000))
                .unwrap()
                .signal_state,
            1
        );
        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 913, cancel.syscall_id);
        assert_eq!(context.gpr[3], 0);
    }

    #[test]
    fn guest_title_thread_enables_fpu_and_vmx_without_changing_cpu_reset_state() {
        let thread = GuestThread::new(935, 0x10000, 0x4000, 0x8200_1000, 0, 8, 0x3F).unwrap();
        assert_eq!(
            thread.context.msr & (PPC_MSR_FP | PPC_MSR_VP),
            PPC_MSR_FP | PPC_MSR_VP
        );
        assert_eq!(PpcState::default().msr, 0);
        let scheduler = GuestScheduler::new();
        scheduler.register_thread(thread).unwrap();
        let mut interpreter = PpcInterpreter::default();
        scheduler
            .load_interpreter_state(935, &mut interpreter)
            .unwrap();
        assert_eq!(
            interpreter.state.msr & (PPC_MSR_FP | PPC_MSR_VP),
            PPC_MSR_FP | PPC_MSR_VP
        );
    }

    #[test]
    fn guest_threads_initialize_and_preserve_ppc_context_across_scheduling() {
        let thread = scheduler_thread(930, 8, 0x3F);
        assert_eq!(thread.context.pc, thread.start_address);
        assert_eq!(
            thread.context.gpr[1],
            (thread.stack_base + thread.stack_size) as u64 & !0xF
        );
        assert_eq!(thread.context.gpr[3], thread.start_context as u64);

        let scheduler = GuestScheduler::default();
        scheduler.register_thread(thread).unwrap();
        let scheduled = scheduler.schedule_next(0).unwrap().unwrap();
        assert_eq!(scheduled, 930);

        let mut saved = scheduler.load_context(930).unwrap();
        saved.gpr[7] = 0x1234_5678;
        saved.fpr[3] = 3.5;
        saved.vr[4] = [0xA5; 16];
        scheduler.save_context(930, saved.clone()).unwrap();
        assert_eq!(scheduler.load_context(930).unwrap(), saved);
    }

    #[test]
    fn kernel_runtime_tracks_irql_per_guest_thread() {
        let kernel = KernelRuntime::new().unwrap();
        let raise = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KfRaiseIrql".to_owned()),
            )
            .unwrap();
        let lower = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KfLowerIrql".to_owned()),
            )
            .unwrap();
        let raise_dpc = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeRaiseIrqlToDpcLevel".to_owned()),
            )
            .unwrap();
        assert!(raise.implemented);
        assert!(lower.implemented);
        assert!(raise_dpc.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(921, 8, 0x3F))
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(922, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 2;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 921, raise.syscall_id);
        assert_eq!(context.gpr[3], 0);
        context.gpr[3] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 922, raise.syscall_id);
        assert_eq!(context.gpr[3], 0);

        context.gpr[3] = 2;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 922, raise_dpc.syscall_id);
        assert_eq!(context.gpr[3], 0);
        context.gpr[3] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 922, lower.syscall_id);
        assert_eq!(context.gpr[3], 0);

        context.gpr[3] = 3;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 921, raise.syscall_id);
        assert_eq!(context.gpr[3], 2);
        context.gpr[3] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 921, lower.syscall_id);
        assert_eq!(context.gpr[3], 0);
    }

    #[test]
    fn guest_priority_clamps_negative_base_like_canary() {
        let scheduler = GuestScheduler::new();
        let thread = GuestThread::new(0x5A4, 0x20000, 0x1000, 0x1000, 0, -3, 1).unwrap();
        assert_eq!(thread.base_priority, 0);
        assert_eq!(thread.priority, 0);
        scheduler.register_thread(thread).unwrap();
        assert_eq!(scheduler.set_priority(0x5A4, -10), Ok(0));
        assert_eq!(scheduler.thread(0x5A4).unwrap().base_priority, 0);
        assert_eq!(scheduler.thread(0x5A4).unwrap().priority, 0);
    }

    #[test]
    fn priority_boosts_cannot_cross_into_realtime_band() {
        let scheduler = GuestScheduler::new();
        let mut variable = GuestThread::new(0x5A1, 0x20000, 0x1000, 0x1000, 0, 8, 1).unwrap();
        variable.make_ready().unwrap();
        scheduler.register_thread(variable).unwrap();
        assert_eq!(scheduler.set_dynamic_priority(0x5A1, 31), Ok(8));
        assert_eq!(scheduler.thread(0x5A1).unwrap().priority, 17);
        assert_eq!(scheduler.decay_priority(0x5A1), Ok(17));
        assert_eq!(scheduler.thread(0x5A1).unwrap().priority, 8);

        let mut realtime = GuestThread::new(0x5A2, 0x30000, 0x1000, 0x1000, 0, 20, 1).unwrap();
        realtime.make_ready().unwrap();
        scheduler.register_thread(realtime).unwrap();
        assert_eq!(scheduler.set_dynamic_priority(0x5A2, 30), Ok(20));
        assert_eq!(scheduler.thread(0x5A2).unwrap().priority, 20);
        assert_eq!(scheduler.decay_priority(0x5A2), Ok(20));
        assert_eq!(scheduler.thread(0x5A2).unwrap().priority, 20);
    }

    #[test]
    fn irql_transitions_follow_canary_kpcr_write_semantics() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(923, 8, 0x3F))
            .unwrap();
        let raise = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KfRaiseIrql".to_owned()),
            )
            .unwrap();
        let lower = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KfLowerIrql".to_owned()),
            )
            .unwrap();
        let dpc = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeRaiseIrqlToDpcLevel".to_owned()),
            )
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 2;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, raise.syscall_id);
        assert_eq!(context.gpr[3], 0);
        assert_eq!(kernel.current_irql(923), 2);

        // Canary logs an inverted raise but still sets the requested KPCR IRQL.
        context.gpr[3] = 1;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, raise.syscall_id);
        assert_eq!(context.gpr[3], 2);
        assert_eq!(kernel.current_irql(923), 1);

        // KfLowerIrql is void in Canary; an inverted lower still writes KPCR.
        context.gpr[3] = 3;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, lower.syscall_id);
        assert_eq!(context.gpr[3], 0);
        assert_eq!(kernel.current_irql(923), 3);

        // Canary's KeRaiseIrqlToDpcLevel sets 2 even if old IRQL is higher.
        context.gpr[3] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, dpc.syscall_id);
        assert_eq!(context.gpr[3], 3);
        assert_eq!(kernel.current_irql(923), 2);

        // Values outside the supported Xenon IRQL band remain rejected.
        context.gpr[3] = 32;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, raise.syscall_id);
        assert_eq!(context.gpr[3], STATUS_INVALID_PARAMETER as u32 as u64);
        assert_eq!(kernel.current_irql(923), 2);

        context.gpr[3] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 923, lower.syscall_id);
        assert_eq!(kernel.current_irql(923), 0);
    }

    #[test]
    fn kernel_runtime_initializes_and_releases_guest_mutants_with_thread_ownership() {
        let kernel = KernelRuntime::new().unwrap();
        let initialize = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeInitializeMutant".to_owned()),
            )
            .unwrap();
        let release = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeReleaseMutant".to_owned()),
            )
            .unwrap();
        let wait = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeWaitForSingleObject".to_owned()),
            )
            .unwrap();
        assert!(initialize.implemented);
        assert!(release.implemented);
        assert!(wait.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread_at(process, GuestAddress(0x8000), scheduler_thread(911, 8, 0x1))
            .unwrap();
        kernel
            .create_thread_at(process, GuestAddress(0x9000), scheduler_thread(912, 8, 0x2))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 1;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 911, initialize.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0xA000))
                .unwrap()
                .signal_state,
            0
        );
        let initialized_mutant = GuestKMutant::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_KMUTANT_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(initialized_mutant.owner(), 0x8000);
        assert!(!initialized_mutant.abandoned());
        assert_eq!(
            initialized_mutant.list_entry().unwrap(),
            GuestListEntry {
                forward: 0xA010,
                backward: 0xA010,
            }
        );

        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 911, release.syscall_id);
        assert_eq!(context.gpr[3], 0);
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0xA000))
                .unwrap()
                .signal_state,
            1
        );
        let released_mutant = GuestKMutant::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_KMUTANT_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(released_mutant.owner(), 0);

        assert_eq!(kernel.schedule_next(1).unwrap(), Some(912));
        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        context.gpr[7] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 912, wait.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        let acquired_mutant = GuestKMutant::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_KMUTANT_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(acquired_mutant.owner(), 0x9000);
        assert!(!acquired_mutant.abandoned());

        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 911, release.syscall_id);
        assert_eq!(context.gpr[3], STATUS_MUTANT_NOT_OWNED as u32 as u64);
        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 912, release.syscall_id);
        assert_eq!(context.gpr[3], 0);
        let released_by_waiter = GuestKMutant::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_KMUTANT_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(released_by_waiter.owner(), 0);
        assert_eq!(
            kernel.objects.signal_state(
                guest_object_binding_at(&kernel.guest_objects, process, GuestAddress(0xA000))
                    .unwrap()
                    .0
            ),
            Ok(1)
        );
    }

    #[test]
    fn guest_wait_updates_kthread_wait_mode_reason_and_result_fields() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread_at(process, GuestAddress(0x8000), scheduler_thread(917, 8, 1))
            .unwrap();
        let initialize = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeInitializeEvent".to_owned()),
            )
            .unwrap();
        let wait = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeWaitForSingleObject".to_owned()),
            )
            .unwrap();
        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 1;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 917, initialize.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        assert_eq!(kernel.schedule_next(0).unwrap(), Some(917));
        context.gpr[3] = 0xA000;
        context.gpr[4] = 5;
        context.gpr[5] = 1;
        context.gpr[6] = 1;
        context.gpr[7] = 0;
        context.gpr[8] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 917, wait.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);

        let thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(thread.wait_result(), STATUS_SUCCESS);
        assert_eq!(thread.wait_irql(), 0);
        assert_eq!(thread.processor_mode(), 1);
        assert_eq!(thread.wait_reason(), 5);
        assert!(!thread.wait_next());
        assert!(!thread.alertable());
        assert_eq!(thread.wait_blocks(), 0);
    }

    #[test]
    fn kernel_runtime_initializes_and_releases_guest_semaphore_through_native_shims() {
        let kernel = KernelRuntime::new().unwrap();
        let initialize = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeInitializeSemaphore".to_owned()),
            )
            .unwrap();
        let release = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeReleaseSemaphore".to_owned()),
            )
            .unwrap();
        assert!(initialize.implemented);
        assert!(release.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(910, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 1;
        context.gpr[5] = 3;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 910, initialize.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0xA000))
                .unwrap()
                .signal_state,
            1
        );
        let initialized_semaphore = GuestKSemaphore::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_KSEMAPHORE_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(initialized_semaphore.limit(), 3);

        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 1;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 910, release.syscall_id);
        assert_eq!(context.gpr[3], 1);
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0xA000))
                .unwrap()
                .signal_state,
            2
        );

        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 2;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 910, release.syscall_id);
        assert_eq!(context.gpr[3], STATUS_TOO_MANY_POSTS as u32 as u64);
        assert_eq!(
            kernel.objects.signal_state(
                guest_object_binding_at(&kernel.guest_objects, process, GuestAddress(0xA000))
                    .unwrap()
                    .0
            ),
            Ok(2)
        );
    }

    #[test]
    fn kernel_runtime_initializes_guest_event_through_ke_initialize_event() {
        let kernel = KernelRuntime::new().unwrap();
        let initialize = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeInitializeEvent".to_owned()),
            )
            .unwrap();
        let reset = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeResetEvent".to_owned()),
            )
            .unwrap();
        assert!(initialize.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(909, 8, 0x3F))
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 1;
        context.gpr[5] = 1;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 909, initialize.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        let header = kernel
            .processes
            .read_dispatcher_header(process, GuestAddress(0xA000))
            .unwrap();
        assert_eq!(
            header.object_type,
            GuestObjectType::EventSynchronization as u8
        );
        assert_eq!(header.signal_state, 1);

        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 909, reset.syscall_id);
        assert_eq!(context.gpr[3], 1);
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0xA000))
                .unwrap()
                .signal_state,
            0
        );
    }

    #[test]
    fn kernel_runtime_binds_ke_wait_for_single_object_with_guest_timeout_and_state_sync() {
        let kernel = KernelRuntime::new().unwrap();
        let wait_single = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeWaitForSingleObject".to_owned()),
            )
            .unwrap();
        assert!(wait_single.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x200,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(process, GuestAddress(0xA100), &0_i64.to_be_bytes())
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x9000),
                scheduler_thread(908, 8, 0x3F),
            )
            .unwrap();
        kernel.schedule_next(0).unwrap();
        let event = kernel
            .create_event(process, GuestAddress(0xA000), false, false)
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        context.gpr[7] = 0xA100;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 908, wait_single.syscall_id);
        assert_eq!(context.gpr[3], STATUS_TIMEOUT as u32 as u64);
        assert_eq!(
            kernel.scheduler.thread(908).unwrap().state,
            GuestThreadState::Ready
        );

        kernel.set_guest_event(event).unwrap();
        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 908, wait_single.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        assert_eq!(kernel.objects.signal_state(event), Ok(0));
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0xA000))
                .unwrap()
                .signal_state,
            0
        );
    }

    #[test]
    fn xam_loader_terminate_title_stops_process_without_guest_return() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(981, 8, 0x3F))
            .unwrap();
        let export = kernel
            .modules
            .resolve("xam.xex", &KernelImportSymbol::Ordinal(0x01A9))
            .unwrap();
        assert_eq!(export.name, "XamLoaderTerminateTitle");
        assert!(export.implemented);
        let mut context = PpcState {
            pc: 0x8211_04B0,
            lr: 0x8234_5970,
            ..PpcState::default()
        };
        kernel
            .complete_ppc_trap_for_thread(&mut context, 981, 0x8211_04B0, 2, export.syscall_id)
            .unwrap();
        assert_eq!(context.pc, 0x8211_04B0);
        let guest_process = kernel.processes.process(process).unwrap();
        assert_eq!(guest_process.state, GuestProcessState::Terminated);
        assert_eq!(guest_process.exit_status, Some(STATUS_SUCCESS));
        assert_eq!(
            kernel.scheduler.thread(981).unwrap().state,
            GuestThreadState::Terminated
        );
    }

    #[test]
    fn xecrypt_random_writes_only_the_requested_guest_bytes() {
        let kernel = KernelRuntime::new().unwrap();
        let by_name = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("XeCryptRandom".to_owned()),
            )
            .unwrap();
        let by_ordinal = kernel
            .modules
            .resolve("xboxkrnl.exe", &KernelImportSymbol::Ordinal(0x018A))
            .unwrap();
        assert!(by_name.implemented);
        assert_eq!(by_name.syscall_id, by_ordinal.syscall_id);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(980, 8, 0x3F))
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(process, GuestAddress(0xA000), &[0xA5; 0x100])
            .unwrap();

        let mut context = PpcState::default();
        context.gpr[3] = 0xA010;
        context.gpr[4] = 0x80;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 980, by_ordinal.syscall_id);
        assert_eq!(context.gpr[3], 0);
        let bytes = kernel
            .processes
            .read_guest_bytes(process, GuestAddress(0xA000), 0x100)
            .unwrap();
        assert!(bytes[..0x10].iter().all(|byte| *byte == 0xA5));
        assert!(bytes[0x90..].iter().all(|byte| *byte == 0xA5));
        assert!(bytes[0x10..0x90].iter().any(|byte| *byte != 0xA5));

        context.gpr[3] = 0;
        context.gpr[4] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 980, by_name.syscall_id);
        assert_eq!(context.gpr[3], 0);
        context.gpr[3] = 0xFFFF_FFF0;
        context.gpr[4] = 0x80;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 980, by_name.syscall_id);
        assert_eq!(context.gpr[3], STATUS_INVALID_PARAMETER as u32 as u64);
        assert_eq!(
            kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0xA000), 0x100)
                .unwrap(),
            bytes
        );
    }

    #[test]
    fn kernel_runtime_binds_contextual_ke_set_and_reset_event_shims() {
        let kernel = KernelRuntime::new().unwrap();
        let set_event = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetEvent".to_owned()),
            )
            .unwrap();
        let reset_event = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeResetEvent".to_owned()),
            )
            .unwrap();
        let boost_event = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetEventBoostPriority".to_owned()),
            )
            .unwrap();
        assert!(set_event.implemented);
        assert!(reset_event.implemented);
        assert!(boost_event.implemented);

        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x30000),
                0x4000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread_at(
                process,
                GuestAddress(0x8000),
                GuestThread::new(906, 0x30000, 0x4000, 0x8200_1000, 0, 8, 0x3F).unwrap(),
            )
            .unwrap();
        kernel
            .create_event(process, GuestAddress(0xA000), false, false)
            .unwrap();
        kernel.scheduler.make_ready(906).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(906));

        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 906, set_event.syscall_id);
        assert_eq!(context.gpr[3], 0);
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0xA000))
                .unwrap()
                .signal_state,
            1
        );

        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 906, reset_event.syscall_id);
        assert_eq!(context.gpr[3], 1);
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process, GuestAddress(0xA000))
                .unwrap()
                .signal_state,
            0
        );

        context.gpr[3] = 0xA000;
        context.gpr[4] = 4;
        context.gpr[5] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 906, boost_event.syscall_id);
        assert_eq!(context.gpr[3], 0);
        let wait = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeWaitForSingleObject".to_owned()),
            )
            .unwrap();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        context.gpr[7] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 906, wait.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        assert_eq!(kernel.scheduler.thread(906).unwrap().priority, 12);
        let guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_thread.priority(), 12);
        assert_eq!(guest_thread.base_priority(), 8);

        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(906));
        let disable_boost = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetDisableBoostThread".to_owned()),
            )
            .unwrap();
        context.gpr[3] = 0x8000;
        context.gpr[4] = 1;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 906, disable_boost.syscall_id);
        assert_eq!(context.gpr[3], 0);
        context.gpr[3] = 0xA000;
        context.gpr[4] = 5;
        context.gpr[5] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 906, boost_event.syscall_id);
        assert_eq!(context.gpr[3], 0);
        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        context.gpr[7] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 906, wait.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        assert_eq!(kernel.scheduler.thread(906).unwrap().priority, 12);

        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(906));
        // A concurrent clock quantum may already have decayed the earlier
        // temporary boost. Normalize to base priority so that the following
        // PriorityDecrement check is deterministic on both CI hosts.
        kernel.scheduler.decay_priority(906).unwrap();
        kernel.sync_guest_thread_state(906).unwrap();
        assert_eq!(kernel.scheduler.thread(906).unwrap().priority, 8);
        context.gpr[3] = 0x8000;
        context.gpr[4] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 906, disable_boost.syscall_id);
        assert_eq!(context.gpr[3], 1);
        let mut guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        guest_thread.set_priority_decrement(1);
        kernel
            .processes
            .write_guest_bytes(process, GuestAddress(0x8000), &guest_thread.encode())
            .unwrap();
        context.gpr[3] = 0xA000;
        context.gpr[4] = 6;
        context.gpr[5] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 906, boost_event.syscall_id);
        context.gpr[3] = 0xA000;
        context.gpr[4] = 0;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        context.gpr[7] = 0;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 906, wait.syscall_id);
        assert_eq!(context.gpr[3], STATUS_SUCCESS as u32 as u64);
        // The previous temporary boost decayed after the next quantum,
        // and a nonzero PriorityDecrement prevents another event boost.
        assert_eq!(kernel.scheduler.thread(906).unwrap().priority, 8);
        let guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_thread.priority(), 8);
        assert_eq!(guest_thread.priority_decrement(), 1);
    }

    #[test]
    fn kernel_runtime_rejects_contextual_event_shims_from_another_process() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        let other_process = kernel
            .create_process(0xBEEF, 0x8300_0000, 0x8300_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                other_process,
                GuestAddress(0xA000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(907, 8, 0x3F))
            .unwrap();
        let event = kernel
            .create_event(other_process, GuestAddress(0xA000), false, false)
            .unwrap();
        let set_event = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeSetEvent".to_owned()),
            )
            .unwrap();
        let mut context = PpcState::default();
        context.gpr[3] = 0xA000;
        kernel.dispatch_ppc_syscall_for_thread(&mut context, 907, set_event.syscall_id);
        assert_eq!(context.gpr[3], STATUS_INVALID_HANDLE as u32 as u64);
        assert_eq!(kernel.objects.signal_state(event), Ok(0));
    }

    #[test]
    fn kernel_runtime_completes_level_zero_ppc_syscalls_and_advances_pc() {
        let kernel = KernelRuntime::new().unwrap();
        kernel
            .exports
            .register_syscall(0x1_2347, Arc::new(|args| Ok(args[0] + args[1])))
            .unwrap();
        let mut context = PpcState::default();
        context.gpr[3] = 10;
        context.gpr[4] = 32;

        kernel
            .complete_ppc_trap(&mut context, 0x8200_1000, 0, 0x1_2347)
            .unwrap();
        assert_eq!(context.gpr[3], 42);
        assert_eq!(context.pc, 0x8200_1004);
    }

    #[test]
    fn kernel_runtime_completes_contextual_ppc_traps_and_persists_thread_context() {
        let kernel = KernelRuntime::new().unwrap();
        kernel
            .exports
            .register_syscall(0x1_234B, Arc::new(|args| Ok(args[0] + args[1])))
            .unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .create_thread(process, scheduler_thread(926, 8, 0x3F))
            .unwrap();

        let mut context = kernel.scheduler.load_context(926).unwrap();
        context.pc = 0x8200_1000;
        context.gpr[3] = 10;
        context.gpr[4] = 32;
        let instruction_pc = context.pc;
        kernel
            .complete_ppc_trap_for_thread(&mut context, 926, instruction_pc, 0, 0x1_234B)
            .unwrap();
        assert_eq!(context.gpr[3], 42);
        assert_eq!(context.pc, 0x8200_1004);
        assert_eq!(kernel.scheduler.load_context(926).unwrap(), context);
    }

    #[test]
    fn kernel_runtime_completes_level_two_import_traps_through_lr() {
        let kernel = KernelRuntime::new().unwrap();
        kernel
            .exports
            .register_syscall(0x1_2348, Arc::new(|_| Ok(0xCAFE)))
            .unwrap();
        let mut context = PpcState {
            lr: 0x8200_2004,
            ..PpcState::default()
        };

        kernel
            .complete_ppc_trap(&mut context, 0x8200_1000, 2, 0x1_2348)
            .unwrap();
        assert_eq!(context.gpr[3], 0xCAFE);
        assert_eq!(context.pc, 0x8200_2004);
    }

    #[test]
    fn kernel_runtime_rejects_unknown_ppc_trap_levels_without_mutating_context() {
        let kernel = KernelRuntime::new().unwrap();
        let mut context = PpcState::default();
        context.gpr[3] = 0x1234;
        context.pc = 0x8200_1000;

        let instruction_pc = context.pc;
        assert_eq!(
            kernel.complete_ppc_trap(&mut context, instruction_pc, 1, 0x1_2349),
            Err(STATUS_NOT_SUPPORTED)
        );
        assert_eq!(context.gpr[3], 0x1234);
        assert_eq!(context.pc, 0x8200_1000);
    }

    #[test]
    fn kernel_exports_dispatch_registered_guest_calls() {
        let exports = KernelExportTable::default();
        exports
            .register(
                "NtClose",
                Arc::new(|args| {
                    if args.len() != 1 {
                        return Err(STATUS_INVALID_PARAMETER);
                    }
                    Ok(args[0] ^ 0x55AA)
                }),
            )
            .unwrap();
        assert_eq!(exports.dispatch("NtClose", &[0x1234]), Ok(0x1234 ^ 0x55AA));
        assert_eq!(exports.dispatch("Missing", &[]), Err(STATUS_NOT_SUPPORTED));
        assert_eq!(
            exports.dispatch("NtClose", &[]),
            Err(STATUS_INVALID_PARAMETER)
        );
    }
}
#[cfg(test)]
mod mutant_abandonment_tests {
    use super::{ObjectTable, WaitResult};
    use std::time::Duration;

    #[test]
    fn terminating_owner_abandons_mutant_and_wakes_next_owner() {
        let objects = ObjectTable::new();
        let mutant = objects.create_mutant(Some(41), None).unwrap();

        assert_eq!(objects.abandon_mutants_owned_by(41), 1);
        assert_eq!(objects.abandon_mutants_owned_by(41), 0);
        assert_eq!(objects.release_mutant(mutant, 41), Ok(false));
        assert_eq!(
            objects.wait_one(mutant, 42, Some(Duration::ZERO)),
            Ok(WaitResult::Abandoned(0))
        );
        assert_eq!(objects.release_mutant(mutant, 42), Ok(true));
        assert_eq!(objects.signal_state(mutant), Ok(1));
    }
}

#[cfg(test)]
mod alertable_wait_tests {
    use super::{ObjectTable, WaitResult};
    use std::time::Duration;

    #[test]
    fn alertable_wait_can_be_interrupted_by_a_user_apc() {
        let objects = ObjectTable::new();
        let event = objects.create_event(false, false, None).unwrap();
        assert_eq!(
            objects.wait_one_interruptible(event, 17, Some(Duration::from_secs(1)), || true),
            Ok(WaitResult::UserApc)
        );
        assert_eq!(
            objects.wait_duration_interruptible(Duration::from_secs(1), || true),
            Ok(WaitResult::UserApc)
        );
    }

    #[test]
    fn signaled_dispatcher_object_takes_precedence_over_pending_user_apc() {
        let objects = ObjectTable::new();
        let event = objects.create_event(false, true, None).unwrap();
        assert_eq!(
            objects.wait_one_interruptible(event, 18, Some(Duration::ZERO), || true),
            Ok(WaitResult::Signaled(0))
        );
    }

    #[test]
    fn non_alertable_wait_does_not_consume_pending_user_apc() {
        let objects = ObjectTable::new();
        let event = objects.create_event(false, false, None).unwrap();
        assert_eq!(
            objects.wait_one_interruptible(event, 19, Some(Duration::ZERO), || false),
            Ok(WaitResult::Timeout)
        );
    }

    #[test]
    fn apc_notification_cannot_be_lost_between_predicate_and_condvar_wait() {
        use std::sync::{
            Arc, Barrier,
            atomic::{AtomicBool, Ordering},
        };

        let objects = ObjectTable::new();
        let event = objects.create_event(false, false, None).unwrap();
        let waiter_objects = objects.clone();
        let ready = Arc::new(Barrier::new(2));
        let ready_waiter = ready.clone();
        let first_check = Arc::new(AtomicBool::new(true));
        let first_waiter = first_check.clone();
        let pending = Arc::new(AtomicBool::new(false));
        let pending_waiter = pending.clone();

        let waiter = std::thread::spawn(move || {
            waiter_objects.wait_one_interruptible(event, 20, None, || {
                if first_waiter.swap(false, Ordering::SeqCst) {
                    ready_waiter.wait();
                }
                pending_waiter.load(Ordering::SeqCst)
            })
        });

        ready.wait();
        pending.store(true, Ordering::SeqCst);
        objects.notify_waiters();
        assert_eq!(waiter.join().unwrap(), Ok(WaitResult::UserApc));
    }
}

#[cfg(test)]
mod wait_many_duplicate_handle_tests {
    use super::{KernelError, ObjectTable, WaitResult};
    use std::time::Duration;

    #[test]
    fn wait_all_rejects_duplicate_handles_without_consuming_signal_twice() {
        let objects = ObjectTable::new();
        let semaphore = objects.create_semaphore(1, 2, None).unwrap();

        assert_eq!(
            objects.wait_many(&[semaphore, semaphore], 7, true, Some(Duration::ZERO)),
            Err(KernelError::InvalidParameter)
        );
        assert_eq!(objects.signal_state(semaphore), Ok(1));
        assert_eq!(
            objects.wait_one(semaphore, 7, Some(Duration::ZERO)),
            Ok(WaitResult::Signaled(0))
        );
        assert_eq!(objects.signal_state(semaphore), Ok(0));
    }

    #[test]
    fn wait_any_rejects_duplicate_handles() {
        let objects = ObjectTable::new();
        let event = objects.create_event(true, true, None).unwrap();

        assert_eq!(
            objects.wait_many(&[event, event], 7, false, Some(Duration::ZERO)),
            Err(KernelError::InvalidParameter)
        );
        assert_eq!(objects.signal_state(event), Ok(1));
    }
}

#[cfg(test)]
mod interpreter_context_tests {
    use super::*;
    use crate::cpu::PpcException;

    #[test]
    fn scheduler_round_trips_interpreter_registers_and_pending_exceptions() {
        let scheduler = GuestScheduler::new();
        scheduler
            .register_thread(GuestThread::new(73, 0x1000, 0x1000, 0x2000, 0, 8, 0x3F).unwrap())
            .unwrap();

        let mut interpreter = PpcInterpreter::default();
        interpreter.state.pc = 0x8123_4560;
        interpreter.state.gpr[3] = 0x1122_3344;
        interpreter.restore_pending_exception(Some(PpcException::FloatingPointUnavailable {
            instruction_pc: 0x8123_4560,
        }));
        scheduler.save_interpreter_state(73, &interpreter).unwrap();

        interpreter.state.pc = 0x9000_0000;
        interpreter.state.gpr[3] = 0;
        interpreter.restore_pending_exception(None);
        scheduler
            .load_interpreter_state(73, &mut interpreter)
            .unwrap();

        assert_eq!(interpreter.state.pc, 0x8123_4560);
        assert_eq!(interpreter.state.gpr[3], 0x1122_3344);
        assert_eq!(
            interpreter.pending_exception(),
            Some(PpcException::FloatingPointUnavailable {
                instruction_pc: 0x8123_4560,
            })
        );
    }

    #[test]
    fn scheduled_guest_quantum_restores_steps_and_yields_thread_context() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let thread_id = 73;
        kernel
            .create_thread(
                process_id,
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 0x3F).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();

        let mut code = crate::memory::GuestMemory::new(GuestAddress(0x1000), 8);
        code.write_u32_be(GuestAddress(0x1000), 0x3863_0001)
            .unwrap();
        code.write_u32_be(GuestAddress(0x1004), 0x3863_0001)
            .unwrap();
        let mut code = Some(code);
        let mut interpreter = PpcInterpreter::default();

        assert_eq!(
            kernel
                .run_next_guest_quantum(
                    0,
                    &mut interpreter,
                    2,
                    |_| Ok(code.take().unwrap()),
                    |_, _| Err(STATUS_NOT_SUPPORTED),
                )
                .unwrap(),
            Some((thread_id, 2))
        );
        assert_eq!(interpreter.state.pc, 0x1008);
        assert_eq!(interpreter.state.gpr[3], 2);
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
        let saved = kernel.scheduler.load_context(thread_id).unwrap();
        assert_eq!(saved.pc, 0x1008);
        assert_eq!(saved.gpr[3], 2);
    }

    #[test]
    fn timed_quantum_yields_at_instruction_boundary_and_saves_context() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let thread_id = 75;
        kernel
            .create_thread(
                process_id,
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        let mut code = crate::memory::GuestMemory::new(GuestAddress(0x1000), 8);
        code.write_u32_be(GuestAddress(0x1000), 0x3863_0001)
            .unwrap();
        code.write_u32_be(GuestAddress(0x1004), 0x3863_0001)
            .unwrap();
        let mut code = Some(code);
        let mut interpreter = PpcInterpreter::default();

        assert_eq!(
            kernel
                .run_next_guest_quantum_timed(
                    0,
                    &mut interpreter,
                    2,
                    Duration::ZERO,
                    |_| Ok(code.take().unwrap()),
                    |_, _| Err(STATUS_NOT_SUPPORTED),
                )
                .unwrap(),
            Some((thread_id, 1))
        );
        assert_eq!(interpreter.state.pc, 0x1004);
        assert_eq!(interpreter.state.gpr[3], 1);
        assert_eq!(kernel.scheduler.active_cpu(thread_id), None);
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
        let saved = kernel.scheduler.load_context(thread_id).unwrap();
        assert_eq!(saved.pc, 0x1004);
        assert_eq!(saved.gpr[3], 1);
    }

    #[test]
    fn integrated_guest_quantum_fetches_from_owning_process_address_space() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x1000),
                0x100,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0x1000),
                &0x3863_0001u32.to_be_bytes(),
            )
            .unwrap();
        let thread_id = 73;
        kernel
            .create_thread(
                process_id,
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 5, 8, 0x3F).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        let mut interpreter = PpcInterpreter::default();

        assert_eq!(
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| { Err(STATUS_NOT_SUPPORTED) })
                .unwrap(),
            Some((thread_id, 1))
        );
        let saved = kernel.scheduler.load_context(thread_id).unwrap();
        assert_eq!(saved.pc, 0x1004);
        assert_eq!(saved.gpr[3], 6);
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
    }

    #[test]
    fn all_six_xenon_processors_run_bounded_guest_quanta_and_preserve_migrated_context() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x1000),
                0x1000,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        let code = 0x3863_0001u32.to_be_bytes().repeat(6);
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x1000), &code)
            .unwrap();
        let thread_id = 75;
        kernel
            .create_thread(
                process_id,
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 5, 8, 0x3F).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        let mut interpreters: [PpcInterpreter; XENON_HARDWARE_THREADS as usize] =
            std::array::from_fn(|_| PpcInterpreter::default());

        let results = kernel
            .run_guest_quanta_all_processors(&mut interpreters, 1, |_, _, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(
            results,
            [Some((thread_id, 1)); XENON_HARDWARE_THREADS as usize]
        );
        let saved = kernel.scheduler.load_context(thread_id).unwrap();
        assert_eq!(saved.pc, 0x1018);
        assert_eq!(saved.gpr[3], 11);
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
        assert_eq!(kernel.scheduler.active_cpu(thread_id), None);
        for (cpu, interpreter) in interpreters.iter().enumerate() {
            assert_eq!(interpreter.state.pc, 0x1004 + (cpu as u32 * 4));
        }
    }

    #[test]
    fn scheduled_guest_quantum_releases_thread_if_memory_provider_fails() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let thread_id = 74;
        kernel
            .create_thread(
                process_id,
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 0x3F).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        let mut interpreter = PpcInterpreter::default();

        assert!(
            kernel
                .run_next_guest_quantum::<crate::memory::GuestMemory, _, _>(
                    0,
                    &mut interpreter,
                    1,
                    |_| Err(KernelExecutionError::Kernel(KernelError::InvalidParameter)),
                    |_, _| Err(STATUS_NOT_SUPPORTED),
                )
                .is_err()
        );
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
        assert_eq!(kernel.scheduler.active_cpu(thread_id), None);
    }

    #[test]
    fn failed_syscall_quantum_releases_cpu_and_keeps_retryable_pc() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let thread_id = 0x5A3;
        kernel
            .create_thread(
                process_id,
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        let mut code = crate::memory::GuestMemory::new(GuestAddress(0x1000), 4);
        code.write_u32_be(GuestAddress(0x1000), 0x4400_0002)
            .unwrap();
        let mut interpreter = PpcInterpreter::default();
        let mut code = Some(code);

        assert!(matches!(
            kernel.run_next_guest_quantum_timed(
                0,
                &mut interpreter,
                8,
                Duration::from_millis(10),
                |_| Ok(code.take().unwrap()),
                |_, _| Err(STATUS_NOT_SUPPORTED),
            ),
            Err(KernelExecutionError::Status(STATUS_NOT_SUPPORTED))
        ));
        assert_eq!(kernel.scheduler.active_cpu(thread_id), None);
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
        assert_eq!(kernel.scheduler.load_context(thread_id).unwrap().pc, 0x1000);
    }

    #[test]
    fn guest_cpu_step_routes_system_call_and_saves_thread_context() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let thread_id = 74;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x8000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 0x3F).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));

        let descriptor = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeQueryPerformanceFrequency".to_owned()),
            )
            .unwrap();
        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0x1000), 4);
        memory
            .write_u32_be(GuestAddress(0x1000), 0x4400_0002)
            .unwrap();
        let mut interpreter = PpcInterpreter::default();
        interpreter.state.pc = 0x1000;

        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |pc, level| {
                assert_eq!(pc, 0x1000);
                assert_eq!(level, 0);
                Ok(descriptor.syscall_id)
            })
            .unwrap();

        assert_eq!(interpreter.state.pc, 0x1004);
        assert_eq!(interpreter.state.gpr[3], DEFAULT_GUEST_TICK_FREQUENCY);
        assert_eq!(kernel.scheduler.load_context(thread_id).unwrap().pc, 0x1004);
    }
}

#[cfg(test)]
mod apc_dpc_queue_tests {
    use super::{GuestScheduler, GuestThread, KernelApc, KernelDpc, XENON_HARDWARE_THREADS};

    fn scheduler_with_thread() -> GuestScheduler {
        let scheduler = GuestScheduler::new();
        scheduler
            .register_thread(GuestThread::new(7, 0x1000, 0x1000, 0x2000, 0, 8, 0x3F).unwrap())
            .unwrap();
        scheduler
    }

    #[test]
    fn apc_queue_rejects_duplicates_and_preserves_fifo_order() {
        let scheduler = scheduler_with_thread();
        let apc = |address| KernelApc {
            apc_address: address,
            thread_id: 7,
            kernel_routine: 0x3000,
            rundown_routine: 0,
            normal_routine: 0x4000,
            normal_context: 0,
            argument1: 1,
            argument2: 2,
            processor_mode: 1,
        };
        assert_eq!(scheduler.insert_apc(apc(0x5000)), Ok(true));
        assert_eq!(scheduler.insert_apc(apc(0x5000)), Ok(false));
        assert_eq!(scheduler.insert_apc(apc(0x6000)), Ok(true));
        assert_eq!(scheduler.pending_apc_count(7), Ok(2));
        assert_eq!(scheduler.dequeue_apc(7), Ok(Some(apc(0x5000))));
        assert_eq!(scheduler.remove_apc(7, 0x6000), Ok(true));
        assert_eq!(scheduler.pending_apc_count(7), Ok(0));
    }

    #[test]
    fn dpc_queue_orders_importance_and_keeps_fifo_for_ties() {
        let scheduler = scheduler_with_thread();
        let dpc = |address, importance| KernelDpc {
            dpc_address: address,
            target_cpu: 2,
            importance,
            routine: 0x7000,
            context: 0,
            argument1: 0,
            argument2: 0,
        };
        assert_eq!(scheduler.insert_dpc(dpc(0x8000, 0)), Ok(true));
        assert_eq!(scheduler.insert_dpc(dpc(0x9000, 2)), Ok(true));
        assert_eq!(scheduler.insert_dpc(dpc(0xA000, 2)), Ok(true));
        assert_eq!(scheduler.insert_dpc(dpc(0x8000, 3)), Ok(false));
        assert_eq!(scheduler.pending_dpc_count(2), Ok(3));
        assert_eq!(
            scheduler.dequeue_dpc(2).unwrap().unwrap().dpc_address,
            0x9000
        );
        assert_eq!(
            scheduler.dequeue_dpc(2).unwrap().unwrap().dpc_address,
            0xA000
        );
        assert_eq!(
            scheduler.dequeue_dpc(2).unwrap().unwrap().dpc_address,
            0x8000
        );
        assert_eq!(scheduler.remove_dpc(0x8000), Ok(false));
        assert_eq!(scheduler.pending_dpc_count(2), Ok(0));
    }

    #[test]
    fn dpc_queues_are_isolated_across_all_six_xenon_processors() {
        let scheduler = scheduler_with_thread();
        for cpu in 0..XENON_HARDWARE_THREADS {
            assert_eq!(
                scheduler.insert_dpc(KernelDpc {
                    dpc_address: 0x8000 + cpu as u32 * 0x1000,
                    target_cpu: cpu,
                    importance: 0,
                    routine: 0x7000,
                    context: cpu as u32,
                    argument1: 0,
                    argument2: 0,
                }),
                Ok(true)
            );
        }
        for cpu in 0..XENON_HARDWARE_THREADS {
            assert_eq!(scheduler.pending_dpc_count(cpu), Ok(1));
        }
        for cpu in 0..XENON_HARDWARE_THREADS {
            let dpc = scheduler.dequeue_dpc(cpu).unwrap().unwrap();
            assert_eq!(dpc.target_cpu, cpu);
            assert_eq!(dpc.context, cpu as u32);
            assert_eq!(dpc.dpc_address, 0x8000 + cpu as u32 * 0x1000);
            assert_eq!(scheduler.pending_dpc_count(cpu), Ok(0));
        }
    }

    #[test]
    fn invalid_dpc_cpu_and_missing_apc_thread_are_rejected() {
        let scheduler = scheduler_with_thread();
        assert_eq!(
            scheduler.pending_dpc_count(6),
            Err(super::KernelError::InvalidParameter)
        );
        assert_eq!(
            scheduler.insert_apc(KernelApc {
                apc_address: 0x5000,
                thread_id: 99,
                kernel_routine: 0,
                rundown_routine: 0,
                normal_routine: 0,
                normal_context: 0,
                argument1: 0,
                argument2: 0,
                processor_mode: 0,
            }),
            Err(super::KernelError::InvalidParameter)
        );
    }
}

#[cfg(test)]
mod guest_apc_dpc_export_tests {
    use super::*;

    fn runtime_with_thread() -> (KernelRuntime, u32, ThreadId) {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x8000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x9000),
                crate::kernel_abi::GUEST_APC_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA000),
                crate::kernel_abi::GUEST_DPC_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA100),
                crate::kernel_abi::GUEST_DPC_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x30000),
                0x4000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let thread_id = 91;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x8000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x8200_1000, 0, 8, 0x3F).unwrap(),
            )
            .unwrap();
        (kernel, process_id, thread_id)
    }

    fn call_export_result(
        kernel: &KernelRuntime,
        process_id: u32,
        thread_id: ThreadId,
        name: &str,
        arguments: &[u64],
    ) -> Result<u64, NtStatus> {
        let descriptor = kernel
            .modules
            .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(name.to_owned()))
            .unwrap();
        kernel.exports.dispatch_syscall_with_context(
            KernelCallContext {
                process_id,
                thread_id,
            },
            descriptor.syscall_id,
            arguments,
        )
    }

    fn call_export(
        kernel: &KernelRuntime,
        process_id: u32,
        thread_id: ThreadId,
        name: &str,
        arguments: &[u64],
    ) -> u64 {
        call_export_result(kernel, process_id, thread_id, name, arguments)
            .unwrap_or_else(|status| panic!("{name} failed with NTSTATUS {status:#010X}"))
    }

    #[test]
    fn video_interrupt_callback_export_validates_registration_and_unregisters() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xB000),
                0x1000,
                MemoryPermissions::READ_EXECUTE,
            )
            .unwrap();

        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "VdSetGraphicsInterruptCallback",
                &[0xB000, 0xAABB_CCDD],
            ),
            Ok(0)
        );
        let registered = kernel.gpu.snapshot().interrupt.unwrap();
        assert_eq!(
            registered,
            crate::gpu::GpuInterruptCallback {
                process_id,
                callback: 0xB000,
                argument: 0xAABB_CCDD,
            }
        );

        for (callback, expected) in [
            (0xB002, STATUS_INVALID_PARAMETER),
            (0x8000, STATUS_ACCESS_DENIED),
            (0xC000, STATUS_INVALID_PARAMETER),
        ] {
            assert_eq!(
                call_export_result(
                    &kernel,
                    process_id,
                    thread_id,
                    "VdSetGraphicsInterruptCallback",
                    &[callback, 0],
                ),
                Err(expected)
            );
            assert_eq!(kernel.gpu.snapshot().interrupt, Some(registered));
        }

        assert!(kernel.queue_graphics_interrupt(3, 2).unwrap());
        assert_eq!(kernel.pending_graphics_interrupts.lock().unwrap().len(), 1);
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "VdSetGraphicsInterruptCallback",
                &[0, 0],
            ),
            Ok(0)
        );
        assert_eq!(kernel.gpu.snapshot().interrupt, None);
        assert!(
            kernel
                .pending_graphics_interrupts
                .lock()
                .unwrap()
                .is_empty()
        );
        assert!(!kernel.queue_graphics_interrupt(3, 2).unwrap());
    }

    #[test]
    fn graphics_interrupt_callback_runs_at_dpc_level_and_restores_context() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xB000),
                0x1000,
                MemoryPermissions::READ_EXECUTE,
            )
            .unwrap();
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "VdSetGraphicsInterruptCallback",
                &[0xB000, 0x1234_5678],
            ),
            Ok(0)
        );

        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.schedule_next(2).unwrap(), Some(thread_id));
        let kpcr_address =
            GuestAddress(kernel.scheduler.load_context(thread_id).unwrap().gpr[13] as u32);
        let mut interpreter = PpcInterpreter::default();
        interpreter.state.msr |= crate::cpu::PPC_MSR_EE;
        interpreter.state.pc = 0x1000;
        interpreter.state.lr = 0x2000;
        interpreter.state.gpr[10] = 0xCAFE;

        assert!(kernel.queue_graphics_interrupt(0x55, u32::MAX).unwrap());
        assert!(
            kernel
                .dispatch_next_dpc(&mut interpreter, thread_id, 2)
                .unwrap()
        );
        assert_eq!(interpreter.state.pc, 0xB000);
        assert_eq!(interpreter.state.lr, DPC_RETURN_TRAMPOLINE as u64);
        assert_eq!(interpreter.state.gpr[3], 0x55);
        assert_eq!(interpreter.state.gpr[4], 0x1234_5678);
        assert_eq!(kernel.current_irql(thread_id), 2);
        assert_eq!(*kernel.process_type.lock().unwrap(), 1);
        let active_kpcr = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, kpcr_address, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(active_kpcr.dpc_active(), 1);

        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0xB000), 4);
        memory
            .write_u32_be(GuestAddress(0xB000), 0x4E80_0020)
            .unwrap();
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, DPC_RETURN_TRAMPOLINE);
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();

        assert_eq!(interpreter.state.pc, 0x1000);
        assert_eq!(interpreter.state.lr, 0x2000);
        assert_eq!(interpreter.state.gpr[10], 0xCAFE);
        assert_eq!(kernel.current_irql(thread_id), 0);
        assert_eq!(*kernel.process_type.lock().unwrap(), 0);
        let restored_kpcr = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, kpcr_address, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(restored_kpcr.dpc_active(), 0);
        assert!(
            kernel
                .pending_graphics_interrupts
                .lock()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn audio_client_callbacks_arrive_as_dpc_calls_with_a_context_pointer() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        for (base, permissions) in [
            (0x31_0000, MemoryPermissions::READ_WRITE),
            (0x32_0000, MemoryPermissions::READ_EXECUTE),
        ] {
            kernel
                .processes
                .map_memory(process_id, GuestAddress(base), 0x1000, permissions)
                .unwrap();
        }
        let mut registration = Vec::new();
        registration.extend_from_slice(&0x32_0000_u32.to_be_bytes());
        registration.extend_from_slice(&0xC0DE_F00D_u32.to_be_bytes());
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x31_0000), &registration)
            .unwrap();
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "XAudioRegisterRenderDriverClient",
                &[0x31_0000, 0x31_0100],
            ),
            Ok(0)
        );
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.schedule_next(2).unwrap(), Some(thread_id));
        let mut interpreter = PpcInterpreter::default();
        interpreter.state.msr |= crate::cpu::PPC_MSR_EE;
        interpreter.state.pc = 0x1000;
        interpreter.state.lr = 0x2000;

        // Off until opted in.
        kernel.raise_audio_callbacks(2).unwrap();
        assert!(
            kernel
                .pending_graphics_interrupts
                .lock()
                .unwrap()
                .is_empty()
        );
        kernel.set_audio_callbacks_enabled(true);
        kernel.raise_audio_callbacks(2).unwrap();
        assert_eq!(kernel.pending_graphics_interrupts.lock().unwrap().len(), 1);
        // A request already outstanding is not stacked.
        kernel.raise_audio_callbacks(2).unwrap();
        assert_eq!(kernel.pending_graphics_interrupts.lock().unwrap().len(), 1);
        assert!(
            kernel
                .dispatch_next_dpc(&mut interpreter, thread_id, 2)
                .unwrap()
        );
        assert_eq!(interpreter.state.pc, 0x32_0000);
        // r3 points at a word holding the client's context, as the XSDK expects.
        let context = interpreter.state.gpr[3] as u32;
        assert_eq!(
            kernel
                .processes
                .read_shared_kernel_bytes(GuestAddress(context), 4)
                .unwrap(),
            0xC0DE_F00D_u32.to_be_bytes()
        );
        assert_eq!(kernel.current_irql(thread_id), 2);
    }

    #[test]
    fn deterministic_interrupts_follow_guest_ticks_not_the_host_clock() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        for (base, permissions) in [
            (0x31_0000, MemoryPermissions::READ_WRITE),
            (0x32_0000, MemoryPermissions::READ_EXECUTE),
        ] {
            kernel
                .processes
                .map_memory(process_id, GuestAddress(base), 0x1000, permissions)
                .unwrap();
        }
        let mut registration = Vec::new();
        registration.extend_from_slice(&0x32_0000_u32.to_be_bytes());
        registration.extend_from_slice(&1_u32.to_be_bytes());
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x31_0000), &registration)
            .unwrap();
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "XAudioRegisterRenderDriverClient",
                &[0x31_0000, 0x31_0100],
            ),
            Ok(0)
        );
        kernel.set_audio_callbacks_enabled(true);
        kernel.set_deterministic_interrupts(true);
        let queued = || kernel.pending_graphics_interrupts.lock().unwrap().len();
        let drain = || kernel.pending_graphics_interrupts.lock().unwrap().clear();
        kernel.raise_audio_callbacks(2).unwrap();
        assert_eq!(queued(), 1);
        drain();
        // Wall-clock time passing changes nothing...
        std::thread::sleep(Duration::from_millis(20));
        kernel.raise_audio_callbacks(2).unwrap();
        assert_eq!(queued(), 0);
        // ...guest time does: one 256-sample frame is tick_frequency * 256 / 48000.
        let period = (XENON_TIME_BASE_HZ * 256).div_ceil(48_000);
        kernel.guest_ticks.fetch_add(period - 1, Ordering::AcqRel);
        kernel.raise_audio_callbacks(2).unwrap();
        assert_eq!(queued(), 0);
        kernel.guest_ticks.fetch_add(1, Ordering::AcqRel);
        kernel.raise_audio_callbacks(2).unwrap();
        assert_eq!(queued(), 1);
    }

    #[test]
    fn vd_call_graphics_notification_routines_matches_canary_display_event() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        let export = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("VdCallGraphicsNotificationRoutines".to_owned()),
            )
            .unwrap();
        assert!(export.implemented);
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "VdCallGraphicsNotificationRoutines",
                &[1, 0xDEAD_BEEF],
            ),
            Ok(0)
        );
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "VdCallGraphicsNotificationRoutines",
                &[2, 0xDEAD_BEEF],
            ),
            Err(STATUS_INVALID_PARAMETER)
        );
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "VdCallGraphicsNotificationRoutines",
                &[1],
            ),
            Err(STATUS_INVALID_PARAMETER)
        );
    }

    fn prepare_vd_swap_guest() -> (KernelRuntime, u32, ThreadId) {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA002_0000),
                0x1_0000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA000_2000),
                0x1_0000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xB000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .physical_allocations
            .lock()
            .unwrap()
            .insert((process_id, 0xA000_2000), 4);
        call_export(
            &kernel,
            process_id,
            thread_id,
            "VdInitializeRingBuffer",
            &[0x20000, 12],
        );

        let fetch = [2_u32, 0xA000_2006, (71 << 13) | 127, 0, 0, 0];
        let mut fetch_bytes = Vec::with_capacity(24);
        for word in fetch {
            fetch_bytes.extend_from_slice(&word.to_be_bytes());
        }
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0xB000), &fetch_bytes)
            .unwrap();
        for (address, value) in [
            (0xB100_u32, 0xA000_2000_u32),
            (0xB104, 6),
            (0xB108, 0),
            (0xB10C, 128),
            (0xB110, 72),
        ] {
            kernel
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), &value.to_be_bytes())
                .unwrap();
        }
        (kernel, process_id, thread_id)
    }

    #[test]
    fn vd_swap_builds_canary_compatible_64_dword_guest_command_buffer() {
        let (kernel, process_id, thread_id) = prepare_vd_swap_guest();
        let export = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("VdSwap".to_owned()),
            )
            .unwrap();
        let mut context = PpcState::default();
        context.gpr[1] = 0xB000;
        context.gpr[3] = 0xA002_0000;
        context.gpr[4] = 0xB000;
        context.gpr[5] = 0;
        context.gpr[6] = 0;
        context.gpr[7] = 0;
        context.gpr[8] = 0xB100;
        context.gpr[9] = 0xB104;
        context.gpr[10] = 0xB108;
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0xB054), &0xB10C_u32.to_be_bytes())
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0xB05C), &0xB110_u32.to_be_bytes())
            .unwrap();

        kernel.dispatch_ppc_syscall_for_thread(&mut context, thread_id, export.syscall_id);
        assert_eq!(context.gpr[3], 0);
        let bytes = kernel
            .processes
            .read_guest_bytes(process_id, GuestAddress(0xA002_0000), 64 * 4)
            .unwrap();
        let words: Vec<u32> = bytes
            .chunks_exact(4)
            .map(|chunk| u32::from_be_bytes(chunk.try_into().unwrap()))
            .collect();
        assert_eq!(words.len(), 64);
        assert_eq!(words[0], 0x0005_4800);
        assert_eq!(&words[1..7], &[2, 0x0000_2006, (71 << 13) | 127, 0, 0, 0]);
        assert_eq!(words[7], 0xC003_6400);
        assert_eq!(words[8], u32::from_be_bytes(*b"SWAP"));
        assert_eq!(words[9], 0x2000);
        assert_eq!(words[10], 128);
        assert_eq!(words[11], 72);
        assert!(words[12..].iter().all(|word| *word == 0x8000_0000));
    }

    #[test]
    fn vd_swap_rejects_invalid_metadata_without_touching_ring_memory() {
        let (kernel, process_id, thread_id) = prepare_vd_swap_guest();
        let sentinel = vec![0xA5; 64 * 4];
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0xA002_0000), &sentinel)
            .unwrap();

        for (address, value) in [(0xB10C, 127_u32), (0xB104, 7_u32)] {
            kernel
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), &value.to_be_bytes())
                .unwrap();
            assert_eq!(
                call_export_result(
                    &kernel,
                    process_id,
                    thread_id,
                    "VdSwap",
                    &[
                        0xA002_0000,
                        0xB000,
                        0,
                        0,
                        0,
                        0xB100,
                        0xB104,
                        0xB108,
                        0xB10C,
                        0xB110,
                    ],
                ),
                Err(STATUS_INVALID_PARAMETER)
            );
            assert_eq!(
                kernel
                    .processes
                    .read_guest_bytes(process_id, GuestAddress(0xA002_0000), 64 * 4)
                    .unwrap(),
                sentinel
            );
            let restore = if address == 0xB10C { 128_u32 } else { 6_u32 };
            kernel
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), &restore.to_be_bytes())
                .unwrap();
        }

        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "VdSwap",
                &[
                    // Outside the GPU-visible aperture: never a legal command buffer.
                    0x9002_8000,
                    0xB000,
                    0,
                    0,
                    0,
                    0xB100,
                    0xB104,
                    0xB108,
                    0xB10C,
                    0xB110,
                ],
            ),
            Err(STATUS_INVALID_PARAMETER)
        );
        assert_eq!(
            kernel
                .processes
                .read_guest_bytes(process_id, GuestAddress(0xA002_0000), 64 * 4)
                .unwrap(),
            sentinel
        );
    }

    #[test]
    fn nt_suspend_resume_thread_shims_resolve_handles_and_rollback_bad_writeback() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                8,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let handle = *kernel
            .guest_objects
            .lock()
            .unwrap()
            .iter()
            .find(|(_, binding)| binding.thread_id == Some(thread_id))
            .unwrap()
            .0;
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "NtSuspendThread",
                &[handle as u64, 0xC000],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            kernel
                .processes
                .read_memory(process_id, GuestAddress(0xC000)),
            Ok(0)
        );
        let suspended = kernel.scheduler.thread(thread_id).unwrap();
        assert_eq!(suspended.state, GuestThreadState::Suspended);
        assert_eq!(suspended.suspend_count, 1);

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "NtResumeThread",
                &[handle as u64, 0xC004],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            kernel
                .processes
                .read_memory(process_id, GuestAddress(0xC004)),
            Ok(1)
        );
        let resumed = kernel.scheduler.thread(thread_id).unwrap();
        assert_eq!(resumed.state, GuestThreadState::Ready);
        assert_eq!(resumed.suspend_count, 0);

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "NtSuspendThread",
                &[handle as u64, 0],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "NtResumeThread",
                &[handle as u64, 0xDEAD],
            ),
            Err(STATUS_INVALID_PARAMETER)
        );
        let resume_rolled_back = kernel.scheduler.thread(thread_id).unwrap();
        assert_eq!(resume_rolled_back.state, GuestThreadState::Suspended);
        assert_eq!(resume_rolled_back.suspend_count, 1);

        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "NtSuspendThread",
                &[u32::MAX as u64, 0],
            ),
            Err(STATUS_INVALID_HANDLE)
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "NtResumeThread",
                &[handle as u64, 0xC004],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            kernel
                .processes
                .read_memory(process_id, GuestAddress(0xC004)),
            Ok(1)
        );

        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "NtSuspendThread",
                &[handle as u64, 0xDEAD],
            ),
            Err(STATUS_INVALID_PARAMETER)
        );
        let rolled_back = kernel.scheduler.thread(thread_id).unwrap();
        assert_eq!(rolled_back.state, GuestThreadState::Ready);
        assert_eq!(rolled_back.suspend_count, 0);
    }

    #[test]
    fn nt_virtual_memory_allocate_and_release_round_trip_guest_pointers() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                0x200,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_memory(process_id, GuestAddress(0xC000), 0)
            .unwrap();
        kernel
            .processes
            .write_memory(process_id, GuestAddress(0xC004), 0x1234)
            .unwrap();

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "NtAllocateVirtualMemory",
                &[0xC000, 0xC004, 0x3000, 0x04, 0],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        let base = kernel
            .processes
            .read_memory(process_id, GuestAddress(0xC000))
            .unwrap();
        let size = kernel
            .processes
            .read_memory(process_id, GuestAddress(0xC004))
            .unwrap();
        assert_eq!(base, 0x10000);
        assert_eq!(size, 0x10000);
        assert_eq!(
            kernel
                .processes
                .query_memory(process_id, GuestAddress(base))
                .unwrap()
                .permissions,
            MemoryPermissions::READ_WRITE
        );
        kernel
            .processes
            .write_memory(process_id, GuestAddress(base), 0x1234_ABCD)
            .unwrap();

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "NtQueryVirtualMemory",
                &[base as u64, 0xC100, 0],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        let basic_info = kernel
            .processes
            .read_guest_bytes(process_id, GuestAddress(0xC100), 28)
            .unwrap();
        let read_field = |index: usize| {
            u32::from_be_bytes(basic_info[index * 4..index * 4 + 4].try_into().unwrap())
        };
        assert_eq!(read_field(0), base);
        assert_eq!(read_field(1), base);
        assert_eq!(read_field(2), 0x04);
        assert_eq!(read_field(3), 0x10000);
        assert_eq!(read_field(4), 0x1000);
        assert_eq!(read_field(5), 0x04);
        assert_eq!(read_field(6), 0x0002_0000);

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "NtProtectVirtualMemory",
                &[0xC000, 0xC004, 0x02, 0xC008, 0],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            kernel
                .processes
                .read_memory(process_id, GuestAddress(0xC008)),
            Ok(0x04)
        );
        assert_eq!(
            kernel
                .processes
                .query_memory(process_id, GuestAddress(base))
                .unwrap()
                .permissions,
            MemoryPermissions::READ_ONLY
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "NtQueryVirtualMemory",
                &[base as u64, 0xC100, 0],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        let protected_info = kernel
            .processes
            .read_guest_bytes(process_id, GuestAddress(0xC100), 28)
            .unwrap();
        assert_eq!(
            u32::from_be_bytes(protected_info[8..12].try_into().unwrap()),
            0x04
        );
        assert_eq!(
            u32::from_be_bytes(protected_info[20..24].try_into().unwrap()),
            0x02
        );
        assert_eq!(
            kernel
                .processes
                .write_memory(process_id, GuestAddress(base), 0x8765_4321),
            Err(KernelError::AddressSpace(
                AddressSpaceError::PermissionDenied
            ))
        );

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "NtFreeVirtualMemory",
                &[0xC000, 0xC004, 0x8000, 0],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            kernel
                .processes
                .query_memory(process_id, GuestAddress(base)),
            Err(KernelError::AddressSpace(
                AddressSpaceError::UnmappedAddress
            ))
        );
        assert_eq!(
            kernel
                .processes
                .read_memory(process_id, GuestAddress(0xC004)),
            Ok(0x10000)
        );
    }

    #[test]
    fn nt_virtual_memory_rejects_unsupported_allocation_flags() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_memory(process_id, GuestAddress(0xC000), 0)
            .unwrap();
        kernel
            .processes
            .write_memory(process_id, GuestAddress(0xC004), 0x1000)
            .unwrap();

        let descriptor = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("NtAllocateVirtualMemory".to_owned()),
            )
            .unwrap();
        assert_eq!(
            kernel.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id,
                },
                descriptor.syscall_id,
                &[0xC000, 0xC004, 0x2200, 0x04, 0],
            ),
            Err(STATUS_NOT_SUPPORTED)
        );
        assert_eq!(
            kernel
                .processes
                .read_memory(process_id, GuestAddress(0xC000)),
            Ok(0)
        );
    }

    #[test]
    fn expired_timer_dpc_preserves_guest_requested_processor_affinity() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                0x200,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeDpc",
                &[0xA000, 0x8400, 0x8500],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        let mut guest_dpc = GuestDpc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_DPC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        guest_dpc.desired_cpu_number = 2;
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0xA000), &guest_dpc.encode())
            .unwrap();
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeTimerEx",
                &[0xC000, 0],
            ),
            0
        );
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0xC100), &0i64.to_be_bytes())
            .unwrap();
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeSetTimerEx",
                &[0xC000, 0xC100, 0, 0xA000],
            ),
            0
        );

        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        let mut interpreter = PpcInterpreter::default();
        interpreter.state.pc = 0x1000;
        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0x1000), 4);
        memory
            .write_u32_be(GuestAddress(0x1000), 0x6000_0000)
            .unwrap();
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();

        assert_eq!(kernel.scheduler.pending_dpc_count(0), Ok(0));
        assert_eq!(kernel.scheduler.pending_dpc_count(2), Ok(1));
        let updated = GuestDpc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_DPC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(updated.selected_cpu_number, 2);
        assert_eq!(interpreter.state.pc, 0x1004);
    }

    #[test]
    fn expired_guest_timer_queues_and_dispatches_its_dpc() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                0x200,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeDpc",
                &[0xA000, 0x8400, 0x8500],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        let mut guest_dpc = GuestDpc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_DPC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        guest_dpc.desired_cpu_number = 4;
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0xA000), &guest_dpc.encode())
            .unwrap();
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeTimerEx",
                &[0xC000, 0],
            ),
            0
        );
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0xC100), &0i64.to_be_bytes())
            .unwrap();
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeSetTimerEx",
                &[0xC000, 0xC100, 0, 0xA000],
            ),
            0
        );

        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(4).unwrap(), Some(thread_id));
        let mut interpreter = PpcInterpreter::default();
        interpreter.state.pc = 0x1000;
        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0x8400), 4);
        memory
            .write_u32_be(GuestAddress(0x8400), 0x4E80_0020)
            .unwrap();

        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, 0x8400);
        assert_eq!(interpreter.state.gpr[3], 0x8500);
        assert_eq!(interpreter.state.gpr[4], 0xC000);
        assert_eq!(interpreter.state.gpr[5], 0);
        assert_eq!(kernel.current_irql(thread_id), 2);
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, DPC_RETURN_TRAMPOLINE);
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, 0x1000);
        assert_eq!(kernel.current_irql(thread_id), 0);
        assert_eq!(kernel.scheduler.pending_dpc_count(0), Ok(0));
        assert_eq!(kernel.scheduler.pending_dpc_count(4), Ok(0));
        let selected = GuestDpc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_DPC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(selected.selected_cpu_number, 4);
    }

    #[test]
    fn attached_kpcr_tracks_thread_irql_and_binds_r13() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        let cpu0_kpcr = kernel
            .allocate_and_attach_thread_kpcr(process_id, thread_id, GuestAddress(0x8000))
            .unwrap();
        let kpcr = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, cpu0_kpcr, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(kpcr.pcr_pointer(), cpu0_kpcr.0 as u64);
        assert_eq!(
            kpcr.prcb_pointer(),
            cpu0_kpcr.0 + crate::kernel_abi::GUEST_KPCR_PRCB_DATA_OFFSET as u32
        );
        assert_eq!(kpcr.current_thread(), 0x8000);
        assert_eq!(kpcr.current_irql(), 0);
        assert_eq!(kpcr.dpc_active(), 0);
        let attached_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(attached_thread.current_cpu(), 0);
        assert_eq!(
            attached_thread.prcb_pointer(),
            cpu0_kpcr.0 + crate::kernel_abi::GUEST_KPCR_PRCB_DATA_OFFSET as u32
        );
        assert_eq!(
            attached_thread.prcb_pointer_copy(),
            cpu0_kpcr.0 + crate::kernel_abi::GUEST_KPCR_PRCB_DATA_OFFSET as u32
        );

        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.schedule_next(3).unwrap(), Some(thread_id));
        let scheduled_kpcr_address =
            GuestAddress(kernel.scheduler.load_context(thread_id).unwrap().gpr[13] as u32);
        assert_ne!(scheduled_kpcr_address, cpu0_kpcr);
        let mut interpreter = PpcInterpreter::default();
        kernel
            .restore_thread_context(&mut interpreter, thread_id)
            .unwrap();
        assert_eq!(interpreter.state.gpr[13], scheduled_kpcr_address.0 as u64);
        let scheduled_kpcr = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    scheduled_kpcr_address,
                    crate::kernel_abi::GUEST_KPCR_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(scheduled_kpcr.current_cpu(), 3);
        let scheduled_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(scheduled_thread.current_cpu(), 3);

        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KfRaiseIrql", &[2]),
            0
        );
        let raised = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    scheduled_kpcr_address,
                    crate::kernel_abi::GUEST_KPCR_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(raised.current_irql(), 2);
        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KfLowerIrql", &[0]),
            0
        );
        let lowered = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    scheduled_kpcr_address,
                    crate::kernel_abi::GUEST_KPCR_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(lowered.current_irql(), 0);
    }

    #[test]
    fn guest_apc_exports_initialize_insert_and_remove_guest_memory_state() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeApc",
                &[0x9000, 0x8000, 0x8100, 0, 0x8200, 1, 0x8300],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        let initialized = GuestApc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0x9000),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(initialized.object_type, GuestObjectType::Apc as u16);
        assert_eq!(initialized.thread, 0x8000);
        assert_eq!(initialized.kernel_routine, 0x8100);
        assert_eq!(initialized.normal_routine, 0x8200);
        assert_eq!(initialized.normal_context, 0x8300);

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueApc",
                &[0x9000, 0x1122, 0x3344, 0],
            ),
            1
        );
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(1));
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueApc",
                &[0x9000, 0x5566, 0x7788, 0],
            ),
            0
        );
        let queued = GuestApc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0x9000),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(queued.enqueued, 1);
        assert_eq!(queued.argument1, 0x1122);
        assert_eq!(queued.argument2, 0x3344);

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeRemoveQueueApc",
                &[0x9000],
            ),
            1
        );
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(0));
        let removed = GuestApc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0x9000),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(removed.enqueued, 0);
    }

    #[test]
    fn guest_dpc_exports_initialize_insert_and_remove_guest_memory_state() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeDpc",
                &[0xA000, 0x8400, 0x8500],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        let initialized = GuestDpc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_DPC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(initialized.object_type, GuestObjectType::Dpc as u16);
        assert_eq!(initialized.routine, 0x8400);
        assert_eq!(initialized.context, 0x8500);

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueDpc",
                &[0xA000, 0x1122, 0x3344],
            ),
            1
        );
        assert_eq!(kernel.scheduler.pending_dpc_count(0), Ok(1));
        let queued = GuestDpc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_DPC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(queued.selected_cpu_number, 0);
        assert_eq!(queued.argument1, 0x1122);
        assert_eq!(queued.argument2, 0x3344);
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueDpc",
                &[0xA000, 0x5566, 0x7788],
            ),
            0
        );

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeRemoveQueueDpc",
                &[0xA000],
            ),
            1
        );
        assert_eq!(kernel.scheduler.pending_dpc_count(0), Ok(0));
    }

    #[test]
    fn alertable_guest_wait_returns_user_apc_for_pending_user_apc() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                0x200,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeEvent",
                &[0xC000, 0, 0]
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeApc",
                &[0x9000, 0x8000, 0, 0, 0x8600, 1, 0x8700],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueApc",
                &[0x9000, 0x1122, 0x3344, 0],
            ),
            1
        );

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeWaitForSingleObject",
                &[0xC000, 0, 1, 1, 0],
            ),
            STATUS_USER_APC as u32 as u64
        );
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(1));
        assert_eq!(
            kernel
                .processes
                .read_dispatcher_header(process_id, GuestAddress(0xC000))
                .unwrap()
                .signal_state,
            0
        );

        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0xC100), &0i64.to_be_bytes())
            .unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeWaitForSingleObject",
                &[0xC000, 0, 0, 1, 0xC100],
            ),
            STATUS_TIMEOUT as u32 as u64
        );
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(1));
    }

    #[test]
    fn alertable_kernel_wait_and_delay_return_kernel_apc_status() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                0x200,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0xC100),
                &(-10_000_000i64).to_be_bytes(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeEvent",
                &[0xC000, 0, 0],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeApc",
                &[0x9000, 0x8000, 0, 0, 0x8600, 0, 0x8700],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueApc",
                &[0x9000, 0x1122, 0x3344, 0],
            ),
            1
        );

        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KeEnterCriticalRegion", &[]),
            0
        );
        kernel
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0xC100),
                &(-10_000i64).to_be_bytes(),
            )
            .unwrap();
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeWaitForSingleObject",
                &[0xC000, 0, 0, 1, 0xC100],
            ),
            STATUS_TIMEOUT as u32 as u64
        );
        assert_eq!(kernel.scheduler.pending_kernel_apc_count(thread_id), Ok(1));
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KeLeaveCriticalRegion", &[]),
            0
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeWaitForSingleObject",
                &[0xC000, 0, 0, 1, 0],
            ),
            STATUS_KERNEL_APC as u32 as u64
        );
        assert_eq!(kernel.scheduler.pending_kernel_apc_count(thread_id), Ok(1));
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KeEnterCriticalRegion", &[]),
            0
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeDelayExecutionThread",
                &[0, 1, 0xC100],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KeLeaveCriticalRegion", &[]),
            0
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeDelayExecutionThread",
                &[0, 1, 0xC100],
            ),
            STATUS_KERNEL_APC as u32 as u64
        );
        assert_eq!(kernel.scheduler.pending_kernel_apc_count(thread_id), Ok(1));
    }

    #[test]
    fn alertable_guest_delay_returns_user_apc_for_pending_user_apc() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                8,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0xC000),
                &(-10_000_000i64).to_be_bytes(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KeEnterCriticalRegion", &[]),
            0
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeApc",
                &[0x9000, 0x8000, 0, 0, 0x8600, 1, 0x8700],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueApc",
                &[0x9000, 0x1122, 0x3344, 0],
            ),
            1
        );

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeDelayExecutionThread",
                &[1, 1, 0xC000],
            ),
            STATUS_USER_APC as u32 as u64
        );
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(1));
    }

    #[test]
    fn terminating_thread_clears_queued_guest_apc_state() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeApc",
                &[0x9000, 0x8000, 0, 0, 0x8600, 1, 0x8700],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueApc",
                &[0x9000, 0x1122, 0x3344, 0],
            ),
            1
        );
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(1));

        kernel.terminate_thread(thread_id, STATUS_SUCCESS).unwrap();

        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(0));
        let guest_apc = GuestApc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0x9000),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_apc.enqueued, 0);
        assert_eq!(guest_apc.list_entry.forward, 0x9008);
        assert_eq!(guest_apc.list_entry.backward, 0x9008);
    }

    #[test]
    fn terminating_thread_finishes_active_guest_callback_before_cleanup() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeApc",
                &[0x9000, 0x8000, 0, 0, 0x8600, 1, 0x8700],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueApc",
                &[0x9000, 0x1122, 0x3344, 0],
            ),
            1
        );
        let mut interpreter = PpcInterpreter::default();
        interpreter.state.pc = 0x1000;
        interpreter.state.lr = 0x2000;
        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0x8600), 4);
        memory
            .write_u32_be(GuestAddress(0x8600), 0x4E80_0020)
            .unwrap();
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert!(
            kernel
                .callback_frames
                .lock()
                .unwrap()
                .contains_key(&thread_id)
        );
        assert_eq!(kernel.current_irql(thread_id), 0);

        kernel.terminate_thread(thread_id, STATUS_SUCCESS).unwrap();

        // The active APC callback is allowed to return through its trampoline
        // before the pending termination clears callback and IRQL state.
        assert!(
            kernel
                .callback_frames
                .lock()
                .unwrap()
                .contains_key(&thread_id)
        );
        assert_ne!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Terminated
        );
        for _ in 0..3 {
            kernel
                .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                    Err(STATUS_NOT_SUPPORTED)
                })
                .unwrap();
        }
        assert!(
            !kernel
                .callback_frames
                .lock()
                .unwrap()
                .contains_key(&thread_id)
        );
        assert!(
            !kernel
                .irql_by_thread
                .lock()
                .unwrap()
                .contains_key(&thread_id)
        );
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Terminated
        );
    }

    #[test]
    fn queued_dpc_is_automatically_delivered_after_irql_is_lowered() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KfRaiseIrql", &[3]),
            0
        );
        assert_eq!(kernel.current_irql(thread_id), 3);
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeDpc",
                &[0xA000, 0x8400, 0x1111],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueDpc",
                &[0xA000, 0x2222, 0x3333, 0],
            ),
            1
        );

        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0x1000), 0x7404);
        memory
            .write_u32_be(GuestAddress(0x1000), 0x3863_0001)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x8400), 0x4E80_0020)
            .unwrap();
        let mut interpreter = PpcInterpreter::default();
        interpreter.state.pc = 0x1000;
        interpreter.state.gpr[3] = 4;
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, 0x1004);
        assert_eq!(interpreter.state.gpr[3], 5);
        assert_eq!(kernel.scheduler.pending_dpc_count(0), Ok(1));

        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KfLowerIrql", &[0]),
            0
        );
        assert_eq!(kernel.current_irql(thread_id), 0);
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, 0x8400);
        assert_eq!(interpreter.state.lr, DPC_RETURN_TRAMPOLINE as u64);
        assert_eq!(interpreter.state.gpr[3], 0x1111);
        assert_eq!(interpreter.state.gpr[4], 0x2222);
        assert_eq!(interpreter.state.gpr[5], 0x3333);
        assert_eq!(kernel.current_irql(thread_id), 2);
        assert_eq!(kernel.scheduler.pending_dpc_count(0), Ok(0));

        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, 0x1004);
        assert_eq!(interpreter.state.gpr[3], 5);
        assert_eq!(kernel.current_irql(thread_id), 0);
    }

    #[test]
    fn rtl_multibyte_unicode_conversions_match_canarys_latin1_semantics() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let write = |address: u32, bytes: &[u8]| {
            kernel
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), bytes)
                .unwrap()
        };
        let read = |address: u32, length: usize| {
            kernel
                .processes
                .read_guest_bytes(process_id, GuestAddress(address), length)
                .unwrap()
        };
        // Widening: the shorter of destination/2 and source wins; written is in bytes.
        write(0x2100, b"Hi\xE9!");
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "RtlMultiByteToUnicodeN",
                &[0x2200, 6, 0x2300, 0x2100, 4],
            ),
            Ok(0)
        );
        assert_eq!(read(0x2200, 6), [0, b'H', 0, b'i', 0, 0xE9]);
        assert_eq!(read(0x2300, 4), 6_u32.to_be_bytes());
        // Narrowing: values above 0xFF become '?'; written is in characters.
        write(0x2400, &[0, b'A', 0x01, 0x00, 0, 0xFF, 0, b'Z']);
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "RtlUnicodeToMultiByteN",
                &[0x2500, 3, 0x2600, 0x2400, 8],
            ),
            Ok(0)
        );
        assert_eq!(read(0x2500, 3), [b'A', b'?', 0xFF]);
        assert_eq!(read(0x2600, 4), 3_u32.to_be_bytes());
        // A null `written` pointer is allowed.
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "RtlUnicodeToMultiByteN",
                &[0x2500, 1, 0, 0x2400, 2],
            ),
            Ok(0)
        );
    }

    #[test]
    fn xam_reports_canary_default_av_pack_and_game_region() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        let xam = |name: &str| {
            let descriptor = kernel
                .modules
                .resolve("xam.xex", &KernelImportSymbol::Name(name.to_owned()))
                .unwrap();
            kernel.exports.dispatch_syscall_with_context(
                KernelCallContext {
                    process_id,
                    thread_id,
                },
                descriptor.syscall_id,
                &[],
            )
        };
        assert_eq!(xam("XGetAVPack"), Ok(8));
        assert_eq!(xam("XGetGameRegion"), Ok(0x00FF));
    }

    #[test]
    fn xex_load_image_and_get_procedure_address_resolve_system_module_exports() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        let context = KernelCallContext {
            process_id,
            thread_id,
        };
        let call = |library: &str, name: &str, arguments: &[u64]| {
            let descriptor = kernel
                .modules
                .resolve(library, &KernelImportSymbol::Name(name.to_owned()))
                .unwrap();
            kernel
                .exports
                .dispatch_syscall_with_context(context, descriptor.syscall_id, arguments)
        };
        let word = |address: u32| {
            u32::from_be_bytes(
                kernel
                    .processes
                    .read_guest_bytes(process_id, GuestAddress(address), 4)
                    .unwrap()
                    .try_into()
                    .unwrap(),
            )
        };
        let put = |address: u32, bytes: &[u8]| {
            kernel
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), bytes)
                .unwrap()
        };
        // 0x8000.. is the thread block mapped by the helper; use its free tail for scratch.
        put(0x8400, b"XAM.xex\0");
        put(0x8440, b"other.xex\0");
        assert_eq!(
            call("xboxkrnl.exe", "XexLoadImage", &[0x8400, 8, 0, 0x8500]),
            Ok(0)
        );
        let handle = word(0x8500);
        assert_eq!(handle, 0xF801_0001);
        // An image that is not a system module is refused, not faked.
        assert_eq!(
            call("xboxkrnl.exe", "XexLoadImage", &[0x8440, 8, 0, 0x8504]),
            Ok(STATUS_NO_SUCH_FILE_ERROR as u32 as u64)
        );
        // By ordinal: a function gets an executable `sc; blr` thunk, stable across calls.
        assert_eq!(
            call(
                "xboxkrnl.exe",
                "XexGetProcedureAddress",
                &[u64::from(handle), 0x0001, 0x8510]
            ),
            Ok(0)
        );
        let thunk = word(0x8510);
        assert!(thunk >= 0x8000_0000);
        let target = kernel
            .dynamic_thunk_target(thunk)
            .expect("thunk registered");
        assert_eq!(
            (target.library_name.as_str(), target.ordinal),
            ("xam.xex", 1)
        );
        assert_eq!(
            call(
                "xboxkrnl.exe",
                "XexGetProcedureAddress",
                &[u64::from(handle), 0x0001, 0x8514]
            ),
            Ok(0)
        );
        assert_eq!(word(0x8514), thunk);
        let code = kernel
            .processes
            .read_shared_kernel_bytes(GuestAddress(thunk), 8)
            .unwrap();
        assert_eq!(code, [0x44, 0, 0, 0x42, 0x4E, 0x80, 0, 0x20]);
        // An unknown ordinal and a bad handle report the console's statuses.
        assert_eq!(
            call(
                "xboxkrnl.exe",
                "XexGetProcedureAddress",
                &[u64::from(handle), 0xFFFF, 0x8518]
            ),
            Ok(STATUS_DRIVER_ENTRYPOINT_NOT_FOUND as u32 as u64)
        );
        assert_eq!(
            call("xboxkrnl.exe", "XexGetProcedureAddress", &[1, 1, 0x8518]),
            Ok(STATUS_INVALID_HANDLE_VALUE as u32 as u64)
        );
        assert_eq!(
            call("xboxkrnl.exe", "XexUnloadImage", &[u64::from(handle)]),
            Ok(0)
        );
    }

    #[test]
    fn offline_network_stack_starts_up_but_cannot_open_sockets() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        let context = KernelCallContext {
            process_id,
            thread_id,
        };
        let call = |name: &str, arguments: &[u64]| {
            let descriptor = kernel
                .modules
                .resolve("xam.xex", &KernelImportSymbol::Name(name.to_owned()))
                .unwrap();
            kernel
                .exports
                .dispatch_syscall_with_context(context, descriptor.syscall_id, arguments)
        };
        assert_eq!(call("NetDll_WSAStartup", &[1, 0x0202, 0x8400]), Ok(0));
        let version = kernel
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x8400), 4)
            .unwrap();
        assert_eq!(version, [0x02, 0x02, 0x02, 0x02]);
        assert_eq!(call("NetDll_XNetStartup", &[1, 0]), Ok(0));
        assert_eq!(call("NetDll_socket", &[1, 2, 2, 17]), Ok(0xFFFF_FFFF));
        assert_eq!(call("NetDll_WSAGetLastError", &[]), Ok(10050));
        assert_eq!(call("NetDll_bind", &[1, 0x8400, 16]), Ok(0xFFFF_FFFF));
        assert_eq!(call("NetDll_WSAGetLastError", &[]), Ok(10038));
        // XNetRandom fills the buffer and repeats from run to run.
        assert_eq!(call("NetDll_XNetRandom", &[1, 0x8500, 8]), Ok(0));
        let first = kernel
            .processes
            .read_guest_bytes(process_id, GuestAddress(0x8500), 8)
            .unwrap();
        assert_ne!(first, [0; 8]);
    }

    #[test]
    fn nt_read_and_write_file_queue_the_completion_routine_as_an_apc_on_the_calling_thread() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x2000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        kernel
            .mount_guest_virtual_file("game:\\media\\data.bin", (0..100).collect())
            .unwrap();
        let name = b"game:\\media\\data.bin";
        let mut attributes = [0_u8; 12];
        attributes[4..8].copy_from_slice(&0x2120u32.to_be_bytes());
        let mut ansi = [0_u8; 8];
        ansi[..2].copy_from_slice(&(name.len() as u16).to_be_bytes());
        ansi[2..4].copy_from_slice(&((name.len() + 1) as u16).to_be_bytes());
        ansi[4..8].copy_from_slice(&0x2200u32.to_be_bytes());
        for (address, bytes) in [
            (0x2100, attributes.as_slice()),
            (0x2120, ansi.as_slice()),
            (0x2200, name.as_slice()),
        ] {
            kernel
                .processes
                .write_guest_bytes(process_id, GuestAddress(address), bytes)
                .unwrap();
        }
        call_export(
            &kernel,
            process_id,
            thread_id,
            "NtCreateFile",
            &[0x2150, 0xC000_0000, 0x2100, 0x2140, 0, 0x80, 3, 1],
        );
        let handle = u64::from(
            kernel
                .processes
                .read_memory(process_id, GuestAddress(0x2150))
                .unwrap(),
        );

        // The low bit of the routine is a flag and is masked off, as in Canary.
        call_export(
            &kernel,
            process_id,
            thread_id,
            "NtReadFile",
            &[handle, 0, 0x8200_0001, 0x1234, 0x2140, 0x2400, 4, 0],
        );
        let queued = kernel.scheduler.queued_apcs(thread_id).unwrap();
        assert_eq!(queued.len(), 1);
        let apc = queued[0];
        assert_eq!(
            (
                apc.normal_routine,
                apc.normal_context,
                apc.argument1,
                apc.argument2,
                apc.kernel_routine,
                apc.processor_mode,
            ),
            (0x8200_0000, 0x1234, 0x2140, 0, APC_DUMMY_KERNEL_ROUTINE, 1)
        );
        let image = GuestApc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(apc.apc_address),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(image.object_type, GuestObjectType::Apc as u16);
        assert_eq!(image.enqueued, 1);
        assert_eq!(image.thread, 0x8000);

        // Writes behave the same way; no context means no APC.
        call_export(
            &kernel,
            process_id,
            thread_id,
            "NtWriteFile",
            &[handle, 0, 0x8200_0000, 0x5678, 0x2140, 0x2400, 4, 0],
        );
        call_export(
            &kernel,
            process_id,
            thread_id,
            "NtWriteFile",
            &[handle, 0, 0x8200_0000, 0, 0x2140, 0x2400, 4, 0],
        );
        assert_eq!(kernel.scheduler.queued_apcs(thread_id).unwrap().len(), 2);

        // Dispatch runs routine(context, io_status_block, 0) and recycles the slots.
        let mut interpreter = PpcInterpreter::default();
        interpreter.state.pc = 0x1000;
        interpreter.state.gpr[1] = 0x32000;
        assert!(
            kernel
                .dispatch_next_apc(&mut interpreter, thread_id)
                .unwrap()
        );
        assert_eq!(interpreter.state.pc, 0x8200_0000);
        assert_eq!(
            (
                interpreter.state.gpr[3],
                interpreter.state.gpr[4],
                interpreter.state.gpr[5]
            ),
            (0x1234, 0x2140, 0)
        );
        assert!(
            kernel
                .io_apc_slots
                .lock()
                .unwrap()
                .free
                .iter()
                .any(|(_, address)| *address == apc.apc_address)
        );
    }

    #[test]
    fn kernel_apc_runs_kernel_then_normal_routine_with_guest_stack_arguments() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        let cpu0_kpcr = kernel
            .allocate_and_attach_thread_kpcr(process_id, thread_id, GuestAddress(0x8000))
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KeEnterCriticalRegion", &[]),
            0
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeApc",
                &[0x9000, 0x8000, 0x8600, 0, 0x8700, 0, 0x8800],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueApc",
                &[0x9000, 0x1122, 0x3344, 0],
            ),
            1
        );

        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0x8600), 0x104);
        memory
            .write_u32_be(GuestAddress(0x8600), 0x4E80_0020)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x8700), 0x4E80_0020)
            .unwrap();
        let mut interpreter = PpcInterpreter::default();
        interpreter.state.pc = 0x1000;
        interpreter.state.lr = 0x2000;
        interpreter.state.gpr[1] = 0x32000;
        interpreter.state.gpr[8] = 0xCAFE;
        assert!(
            !kernel
                .dispatch_next_apc(&mut interpreter, thread_id)
                .unwrap()
        );
        let guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_thread.apc_disable_count(), -1);
        assert_eq!(
            call_export(&kernel, process_id, thread_id, "KeLeaveCriticalRegion", &[]),
            0
        );
        let guest_thread = GuestKThread::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, GuestAddress(0x8000), GUEST_KTHREAD_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_thread.apc_disable_count(), 0);
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        let stack_address = 0x31FF0;
        assert_eq!(interpreter.state.pc, 0x8600);
        assert_eq!(interpreter.state.lr, APC_KERNEL_RETURN_TRAMPOLINE as u64);
        assert_eq!(interpreter.state.gpr[1], stack_address as u64);
        assert_eq!(interpreter.state.gpr[3], 0x9000);
        assert_eq!(interpreter.state.gpr[4], stack_address as u64);
        assert_eq!(interpreter.state.gpr[5], (stack_address + 4) as u64);
        assert_eq!(interpreter.state.gpr[6], (stack_address + 8) as u64);
        assert_eq!(interpreter.state.gpr[7], (stack_address + 12) as u64);
        assert_eq!(kernel.current_irql(thread_id), 1);
        let kpcr_kernel_apc = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, cpu0_kpcr, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(kpcr_kernel_apc.current_irql(), 1);

        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, APC_KERNEL_RETURN_TRAMPOLINE);
        // The kernel APC routine may rewrite the pointer-to-local parameters.
        // Model those guest stores and verify the chained normal routine sees
        // the modified values rather than the originally queued arguments.
        kernel
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(stack_address + 4),
                &0x9900u32.to_be_bytes(),
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(stack_address + 8),
                &0x5566u32.to_be_bytes(),
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(stack_address + 12),
                &0x7788u32.to_be_bytes(),
            )
            .unwrap();
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, 0x8700);
        assert_eq!(interpreter.state.lr, APC_RETURN_TRAMPOLINE as u64);
        assert_eq!(interpreter.state.gpr[3], 0x9900);
        assert_eq!(interpreter.state.gpr[4], 0x5566);
        assert_eq!(interpreter.state.gpr[5], 0x7788);
        assert_eq!(kernel.current_irql(thread_id), 0);
        let kpcr_normal_apc = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, cpu0_kpcr, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(kpcr_normal_apc.current_irql(), 0);

        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, APC_RETURN_TRAMPOLINE);
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();

        assert_eq!(interpreter.state.pc, 0x1000);
        assert_eq!(interpreter.state.lr, 0x2000);
        assert_eq!(interpreter.state.gpr[1], 0x32000);
        assert_eq!(interpreter.state.gpr[8], 0xCAFE);
        assert_eq!(kernel.current_irql(thread_id), 0);
    }

    #[test]
    fn ex_create_thread_builds_guest_stack_kthread_and_ready_scheduler_entry() {
        let (kernel, process_id, caller_thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xB000),
                0x1000,
                MemoryPermissions {
                    read: true,
                    write: false,
                    execute: true,
                },
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                8,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                caller_thread_id,
                "ExCreateThread",
                &[0xC000, 0x4000, 0xC004, 0, 0xB000, 0x1234, 0],
            ),
            0
        );
        let outputs = kernel
            .processes
            .read_guest_bytes(process_id, GuestAddress(0xC000), 8)
            .unwrap();
        let handle = u32::from_be_bytes(outputs[0..4].try_into().unwrap());
        let thread_id = u32::from_be_bytes(outputs[4..8].try_into().unwrap());
        assert_ne!(handle, 0);
        assert_ne!(thread_id, 0);
        let thread = kernel.scheduler.thread(thread_id).unwrap();
        assert_eq!(thread.state, GuestThreadState::Ready);
        assert_eq!(thread.start_address, 0xB000);
        assert_eq!(thread.start_context, 0x1234);
        assert_eq!(thread.context.pc, 0xB000);
        assert_eq!(thread.context.gpr[3], 0x1234);
        assert_eq!(thread.stack_size, 0x4000);

        let binding = kernel.guest_object_binding(handle).unwrap();
        let bytes = kernel
            .processes
            .read_guest_bytes(process_id, binding.address, GUEST_KTHREAD_SIZE)
            .unwrap();
        let guest_thread = GuestKThread::decode(&bytes).unwrap();
        assert_eq!(guest_thread.thread_state(), Some(GuestKThreadState::Ready));
        assert_eq!(guest_thread.stack_limit(), thread.stack_base);
        assert_eq!(
            guest_thread.stack_base(),
            thread.stack_base + thread.stack_size
        );

        assert_eq!(
            call_export(&kernel, process_id, thread_id, "ExTerminateThread", &[0x55]),
            0
        );
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Terminated
        );
        let bytes = kernel
            .processes
            .read_guest_bytes(process_id, binding.address, GUEST_KTHREAD_SIZE)
            .unwrap();
        let terminated = GuestKThread::decode(&bytes).unwrap();
        assert_eq!(
            terminated.thread_state(),
            Some(GuestKThreadState::Terminated)
        );
        assert_eq!(terminated.exit_status(), 0x55);
    }

    #[test]
    fn ex_create_thread_honors_initially_suspended_and_rejects_non_executable_entry() {
        let (kernel, process_id, caller_thread_id) = runtime_with_thread();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xB000),
                0x1000,
                MemoryPermissions {
                    read: true,
                    write: false,
                    execute: true,
                },
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xC000),
                8,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                caller_thread_id,
                "ExCreateThread",
                &[0xC000, 0x4000, 0xC004, 0, 0xB000, 0, 1],
            ),
            0
        );
        let outputs = kernel
            .processes
            .read_guest_bytes(process_id, GuestAddress(0xC000), 8)
            .unwrap();
        let handle = u32::from_be_bytes(outputs[0..4].try_into().unwrap());
        let thread_id = u32::from_be_bytes(outputs[4..8].try_into().unwrap());
        let thread = kernel.scheduler.thread(thread_id).unwrap();
        assert_eq!(thread.state, GuestThreadState::Suspended);
        assert_eq!(thread.suspend_count, 1);
        let binding = kernel.guest_object_binding(handle).unwrap();
        let bytes = kernel
            .processes
            .read_guest_bytes(process_id, binding.address, GUEST_KTHREAD_SIZE)
            .unwrap();
        let guest_thread = GuestKThread::decode(&bytes).unwrap();
        assert_eq!(
            guest_thread.thread_state(),
            Some(GuestKThreadState::Waiting)
        );
        assert_eq!(guest_thread.suspend_count(), 1);

        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                caller_thread_id,
                "ExCreateThread",
                &[0, 0x4000, 0, 0, 0x8000, 0, 0],
            ),
            Err(STATUS_ACCESS_DENIED)
        );
    }

    #[test]
    fn kernel_pool_allocations_are_shared_aligned_zeroed_and_queryable() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        let address = call_export(
            &kernel,
            process_id,
            thread_id,
            "ExAllocatePoolWithTag",
            &[0, 17, 0x5445_5354],
        ) as u32;
        assert_ne!(address, 0);
        assert_eq!(address & 0xF, 0);

        let other_process = kernel.create_process(2, 0x8300_0000, 0x8300_1000).unwrap();
        assert_eq!(
            kernel
                .processes
                .read_guest_bytes(other_process, GuestAddress(address), 32)
                .unwrap(),
            vec![0; 32]
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "ExQueryPoolBlockSize",
                &[address as u64],
            ),
            32
        );

        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "ExFreePool",
                &[address as u64]
            ),
            0
        );
        assert!(
            kernel
                .processes
                .query_shared_kernel_memory(GuestAddress(address))
                .is_err()
        );
        assert_eq!(
            call_export_result(
                &kernel,
                process_id,
                thread_id,
                "ExQueryPoolBlockSize",
                &[address as u64],
            ),
            Err(STATUS_INVALID_PARAMETER)
        );
    }

    #[test]
    fn kernel_pool_rejects_invalid_sizes_types_and_unknown_frees() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        for args in [&[0, 0, 0][..], &[0, 0xFFFF_FFFF, 0][..], &[7, 64, 0][..]] {
            assert_eq!(
                call_export_result(
                    &kernel,
                    process_id,
                    thread_id,
                    "ExAllocatePoolWithTag",
                    args,
                ),
                Err(STATUS_INVALID_PARAMETER)
            );
        }
        assert_eq!(
            call_export_result(&kernel, process_id, thread_id, "ExFreePool", &[0xF000_1230],),
            Err(STATUS_INVALID_PARAMETER)
        );
    }

    #[test]
    fn queued_user_apc_executes_normal_routine_and_restores_context() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.scheduler.schedule_next(0).unwrap(), Some(thread_id));
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeApc",
                &[0x9000, 0x8000, 0, 0, 0x8600, 1, 0x8700],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueApc",
                &[0x9000, 0x1122, 0x3344, 0],
            ),
            1
        );

        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0x8600), 4);
        memory
            .write_u32_be(GuestAddress(0x8600), 0x4E80_0020)
            .unwrap();
        let mut interpreter = PpcInterpreter::default();
        interpreter.state.pc = 0x1000;
        interpreter.state.lr = 0x2000;
        interpreter.state.gpr[9] = 0xCAFE;
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, 0x8600);
        assert_eq!(interpreter.state.lr, APC_RETURN_TRAMPOLINE as u64);
        assert_eq!(interpreter.state.gpr[3], 0x8700);
        assert_eq!(interpreter.state.gpr[4], 0x1122);
        assert_eq!(interpreter.state.gpr[5], 0x3344);
        assert_eq!(kernel.current_irql(thread_id), 0);

        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, APC_RETURN_TRAMPOLINE);
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();

        assert_eq!(interpreter.state.pc, 0x1000);
        assert_eq!(interpreter.state.lr, 0x2000);
        assert_eq!(interpreter.state.gpr[9], 0xCAFE);
        assert_eq!(kernel.current_irql(thread_id), 0);
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(0));
        let guest_apc = GuestApc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0x9000),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_apc.enqueued, 0);
    }

    #[test]
    fn queued_dpc_executes_guest_callback_and_restores_interrupted_context() {
        let (kernel, process_id, thread_id) = runtime_with_thread();
        kernel.scheduler.make_ready(thread_id).unwrap();
        assert_eq!(kernel.schedule_next(2).unwrap(), Some(thread_id));
        let kpcr_address =
            GuestAddress(kernel.scheduler.load_context(thread_id).unwrap().gpr[13] as u32);
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeDpc",
                &[0xA000, 0x8400, 0x8500],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueDpc",
                &[0xA000, 0x1122, 0x3344],
            ),
            1
        );

        let mut interpreter = PpcInterpreter::default();
        interpreter.state.pc = 0x1000;
        interpreter.state.lr = 0x2000;
        interpreter.state.gpr[10] = 0xCAFE;
        let mut memory = crate::memory::GuestMemory::new(GuestAddress(0x8400), 0x104);
        memory
            .write_u32_be(GuestAddress(0x8400), 0x4E80_0020)
            .unwrap();
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, 0x8400);
        assert_eq!(interpreter.state.lr, DPC_RETURN_TRAMPOLINE as u64);
        assert_eq!(interpreter.state.gpr[3], 0x8500);
        assert_eq!(interpreter.state.gpr[4], 0x1122);
        assert_eq!(interpreter.state.gpr[5], 0x3344);
        assert_eq!(kernel.current_irql(thread_id), 2);
        let guest_dpc = GuestDpc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(0xA000),
                    crate::kernel_abi::GUEST_DPC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(guest_dpc.selected_cpu_number, 2);
        let kpcr_dpc = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, kpcr_address, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(kpcr_dpc.current_irql(), 2);
        assert_eq!(kpcr_dpc.dpc_active(), 1);
        let prcb_dpc = crate::kernel_abi::GuestKprcb::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(kpcr_dpc.prcb_pointer()),
                    crate::kernel_abi::GUEST_KPRCB_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(prcb_dpc.dpc_active(), 1);
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInitializeDpc",
                &[0xA100, 0x8500, 0x8600],
            ),
            STATUS_SUCCESS as u32 as u64
        );
        assert_eq!(
            call_export(
                &kernel,
                process_id,
                thread_id,
                "KeInsertQueueDpc",
                &[0xA100, 0x5566, 0x7788],
            ),
            1
        );
        memory
            .write_u32_be(GuestAddress(0x8500), 0x4E80_0020)
            .unwrap();

        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, DPC_RETURN_TRAMPOLINE);
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();

        assert_eq!(interpreter.state.pc, 0x1000);
        assert_eq!(interpreter.state.lr, 0x2000);
        assert_eq!(interpreter.state.gpr[10], 0xCAFE);
        assert_eq!(kernel.current_irql(thread_id), 0);
        let kpcr_restored = GuestKpcr::decode(
            &kernel
                .processes
                .read_guest_bytes(process_id, kpcr_address, crate::kernel_abi::GUEST_KPCR_SIZE)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(kpcr_restored.current_irql(), 0);
        assert_eq!(kpcr_restored.dpc_active(), 0);
        let prcb_restored = crate::kernel_abi::GuestKprcb::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(kpcr_restored.prcb_pointer()),
                    crate::kernel_abi::GUEST_KPRCB_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(prcb_restored.dpc_active(), 0);
        assert_eq!(kernel.scheduler.pending_dpc_count(2), Ok(1));

        // The queued second DPC is not nested inside the first callback.
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, 0x8500);
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, DPC_RETURN_TRAMPOLINE);
        kernel
            .step_guest_thread(&mut interpreter, &mut memory, thread_id, |_, _| {
                Err(STATUS_NOT_SUPPORTED)
            })
            .unwrap();
        assert_eq!(interpreter.state.pc, 0x1000);
        assert_eq!(kernel.scheduler.pending_dpc_count(2), Ok(0));
    }

    #[test]
    fn direct_guest_thread_termination_clears_queued_apc_guest_linkage() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA000),
                crate::kernel_abi::GUEST_APC_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();

        let thread_id = 0x617;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x9000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap(),
            )
            .unwrap();
        let apc_address = 0xA000;
        let apc_list = apc_address + 8;
        let guest_apc = GuestApc {
            object_type: GuestObjectType::Apc as u16,
            processor_mode: 1,
            enqueued: 1,
            thread: 0x9000,
            list_entry: GuestListEntry {
                forward: apc_list,
                backward: apc_list,
            },
            kernel_routine: 0,
            rundown_routine: 0,
            normal_routine: 0,
            normal_context: 0,
            argument1: 0,
            argument2: 0,
        };
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(apc_address), &guest_apc.encode())
            .unwrap();
        assert_eq!(
            kernel.scheduler.insert_apc(KernelApc {
                apc_address,
                thread_id,
                kernel_routine: 0,
                rundown_routine: 0,
                normal_routine: 0,
                normal_context: 0,
                argument1: 0,
                argument2: 0,
                processor_mode: 1,
            }),
            Ok(true)
        );

        kernel.terminate_thread(thread_id, STATUS_SUCCESS).unwrap();

        let cleared = GuestApc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(apc_address),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cleared.enqueued, 0);
        assert_eq!(cleared.list_entry.forward, apc_list);
        assert_eq!(cleared.list_entry.backward, apc_list);
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(0));
    }

    #[test]
    fn process_termination_clears_queued_apc_guest_linkage() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA000),
                crate::kernel_abi::GUEST_APC_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();

        let thread_id = 0x618;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x9000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap(),
            )
            .unwrap();
        let apc_address = 0xA000;
        let apc_list = apc_address + 8;
        let guest_apc = GuestApc {
            object_type: GuestObjectType::Apc as u16,
            processor_mode: 1,
            enqueued: 1,
            thread: 0x9000,
            list_entry: GuestListEntry {
                forward: apc_list,
                backward: apc_list,
            },
            kernel_routine: 0,
            rundown_routine: 0,
            normal_routine: 0,
            normal_context: 0,
            argument1: 0,
            argument2: 0,
        };
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(apc_address), &guest_apc.encode())
            .unwrap();
        assert_eq!(
            kernel.scheduler.insert_apc(KernelApc {
                apc_address,
                thread_id,
                kernel_routine: 0,
                rundown_routine: 0,
                normal_routine: 0,
                normal_context: 0,
                argument1: 0,
                argument2: 0,
                processor_mode: 1,
            }),
            Ok(true)
        );

        kernel
            .terminate_process(process_id, STATUS_SUCCESS)
            .unwrap();

        let cleared = GuestApc::decode(
            &kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(apc_address),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cleared.enqueued, 0);
        assert_eq!(cleared.list_entry.forward, apc_list);
        assert_eq!(cleared.list_entry.backward, apc_list);
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(0));
    }

    #[test]
    fn guest_thread_runs_queued_apc_rundown_before_termination() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x800),
                0x100,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA000),
                crate::kernel_abi::GUEST_APC_SIZE * 2,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        for routine in [0x800, 0x804] {
            kernel
                .processes
                .write_guest_bytes(
                    process_id,
                    GuestAddress(routine),
                    &0x4E80_0020_u32.to_be_bytes(),
                )
                .unwrap();
        }

        let thread_id = 0x616;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x9000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();

        let apc_addresses = [0xA000, 0xA000 + crate::kernel_abi::GUEST_APC_SIZE as u32];
        for (apc_address, rundown_routine) in apc_addresses.into_iter().zip([0x800, 0x804]) {
            let apc_list = apc_address + 8;
            let guest_apc = GuestApc {
                object_type: GuestObjectType::Apc as u16,
                processor_mode: 1,
                enqueued: 1,
                thread: 0x9000,
                list_entry: GuestListEntry {
                    forward: apc_list,
                    backward: apc_list,
                },
                kernel_routine: 0,
                rundown_routine,
                normal_routine: 0,
                normal_context: 0,
                argument1: 0,
                argument2: 0,
            };
            kernel
                .processes
                .write_guest_bytes(process_id, GuestAddress(apc_address), &guest_apc.encode())
                .unwrap();
            assert_eq!(
                kernel.scheduler.insert_apc(KernelApc {
                    apc_address,
                    thread_id,
                    kernel_routine: 0,
                    rundown_routine,
                    normal_routine: 0,
                    normal_context: 0,
                    argument1: 0,
                    argument2: 0,
                    processor_mode: 1,
                }),
                Ok(true)
            );
        }

        assert_eq!(kernel.scheduler.schedule_next(0), Ok(Some(thread_id)));
        let terminate = kernel
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("ExTerminateThread".to_owned()),
            )
            .unwrap();
        let mut termination_context = PpcState::default();
        termination_context.gpr[3] = 0x55;
        kernel
            .complete_ppc_trap_for_thread(
                &mut termination_context,
                thread_id,
                0x1000,
                0,
                terminate.syscall_id,
            )
            .unwrap();
        assert_eq!(termination_context.gpr[3], 0);
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Running
        );

        let mut interpreter = PpcInterpreter::default();
        for expected_routine in [0x800, 0x804] {
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
            assert_eq!(interpreter.state.pc, expected_routine);
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
        }
        kernel
            .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
            .unwrap();

        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Terminated
        );
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().exit_status,
            Some(0x55)
        );
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(0));
        assert!(
            !kernel
                .processes
                .process(process_id)
                .unwrap()
                .threads
                .contains(&thread_id)
        );
        for apc_address in apc_addresses {
            let bytes = kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(apc_address),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap();
            let cleared = GuestApc::decode(&bytes).unwrap();
            let apc_list = apc_address + 8;
            assert_eq!(cleared.enqueued, 0);
            assert_eq!(cleared.list_entry.forward, apc_list);
            assert_eq!(cleared.list_entry.backward, apc_list);
        }
    }

    #[test]
    fn direct_thread_termination_runs_rundown_and_preserves_active_callback() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x800),
                0x100,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA000),
                crate::kernel_abi::GUEST_APC_SIZE * 2,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        for routine in [0x800, 0x804] {
            kernel
                .processes
                .write_guest_bytes(
                    process_id,
                    GuestAddress(routine),
                    &0x4E80_0020_u32.to_be_bytes(),
                )
                .unwrap();
        }

        let thread_id = 0x616;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x9000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();

        let apc_addresses = [0xA000, 0xA000 + crate::kernel_abi::GUEST_APC_SIZE as u32];
        for (apc_address, rundown_routine) in apc_addresses.into_iter().zip([0x800, 0x804]) {
            let apc_list = apc_address + 8;
            let guest_apc = GuestApc {
                object_type: GuestObjectType::Apc as u16,
                processor_mode: 1,
                enqueued: 1,
                thread: 0x9000,
                list_entry: GuestListEntry {
                    forward: apc_list,
                    backward: apc_list,
                },
                kernel_routine: 0,
                rundown_routine,
                normal_routine: 0,
                normal_context: 0,
                argument1: 0,
                argument2: 0,
            };
            kernel
                .processes
                .write_guest_bytes(process_id, GuestAddress(apc_address), &guest_apc.encode())
                .unwrap();
            assert_eq!(
                kernel.scheduler.insert_apc(KernelApc {
                    apc_address,
                    thread_id,
                    kernel_routine: 0,
                    rundown_routine,
                    normal_routine: 0,
                    normal_context: 0,
                    argument1: 0,
                    argument2: 0,
                    processor_mode: 1,
                }),
                Ok(true)
            );
        }

        assert_eq!(kernel.scheduler.schedule_next(0), Ok(Some(thread_id)));
        kernel.terminate_thread(thread_id, 0x55).unwrap();
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Running
        );

        let mut interpreter = PpcInterpreter::default();
        for expected_routine in [0x800, 0x804] {
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
            assert_eq!(interpreter.state.pc, expected_routine);
            if expected_routine == 0x800 {
                // A repeated termination request while the rundown callback is
                // active must not drop its frame or terminate the thread early.
                kernel.terminate_thread(thread_id, 0x55).unwrap();
                assert_eq!(
                    kernel.scheduler.thread(thread_id).unwrap().state,
                    GuestThreadState::Ready
                );
                // A guest exception/error inside the rundown routine must
                // preserve the active frame so execution can resume later.
                kernel
                    .processes
                    .write_guest_bytes(process_id, GuestAddress(0x800), &0_u32.to_be_bytes())
                    .unwrap();
                assert!(matches!(
                    kernel.run_guest_quantum(0, &mut interpreter, 1, |_, _| {
                        Err(STATUS_NOT_SUPPORTED)
                    }),
                    Err(KernelExecutionError::Cpu(
                        PpcError::UnsupportedInstruction { .. }
                    ))
                ));
                assert!(
                    kernel
                        .callback_frames
                        .lock()
                        .unwrap()
                        .contains_key(&thread_id)
                );
                assert!(
                    kernel
                        .pending_terminations
                        .lock()
                        .unwrap()
                        .get(&thread_id)
                        .is_some_and(|termination| termination.active_rundown)
                );
                kernel
                    .processes
                    .write_guest_bytes(
                        process_id,
                        GuestAddress(0x800),
                        &0x4E80_0020_u32.to_be_bytes(),
                    )
                    .unwrap();
            }
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
        }
        kernel
            .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
            .unwrap();

        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Terminated
        );
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().exit_status,
            Some(0x55)
        );
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(0));
        assert!(
            !kernel
                .processes
                .process(process_id)
                .unwrap()
                .threads
                .contains(&thread_id)
        );
        for apc_address in apc_addresses {
            let bytes = kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(apc_address),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap();
            let cleared = GuestApc::decode(&bytes).unwrap();
            let apc_list = apc_address + 8;
            assert_eq!(cleared.enqueued, 0);
            assert_eq!(cleared.list_entry.forward, apc_list);
            assert_eq!(cleared.list_entry.backward, apc_list);
        }
    }

    #[test]
    fn contextual_ex_terminate_thread_runs_apc_rundown_before_exit() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x800),
                0x100,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA000),
                crate::kernel_abi::GUEST_APC_SIZE * 2,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        for routine in [0x800, 0x804] {
            kernel
                .processes
                .write_guest_bytes(
                    process_id,
                    GuestAddress(routine),
                    &0x4E80_0020_u32.to_be_bytes(),
                )
                .unwrap();
        }

        let thread_id = 0x616;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x9000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();

        let apc_addresses = [0xA000, 0xA000 + crate::kernel_abi::GUEST_APC_SIZE as u32];
        for (apc_address, rundown_routine) in apc_addresses.into_iter().zip([0x800, 0x804]) {
            let apc_list = apc_address + 8;
            let guest_apc = GuestApc {
                object_type: GuestObjectType::Apc as u16,
                processor_mode: 1,
                enqueued: 1,
                thread: 0x9000,
                list_entry: GuestListEntry {
                    forward: apc_list,
                    backward: apc_list,
                },
                kernel_routine: 0,
                rundown_routine,
                normal_routine: 0,
                normal_context: 0,
                argument1: 0,
                argument2: 0,
            };
            kernel
                .processes
                .write_guest_bytes(process_id, GuestAddress(apc_address), &guest_apc.encode())
                .unwrap();
            assert_eq!(
                kernel.scheduler.insert_apc(KernelApc {
                    apc_address,
                    thread_id,
                    kernel_routine: 0,
                    rundown_routine,
                    normal_routine: 0,
                    normal_context: 0,
                    argument1: 0,
                    argument2: 0,
                    processor_mode: 1,
                }),
                Ok(true)
            );
        }

        assert_eq!(kernel.scheduler.schedule_next(0), Ok(Some(thread_id)));
        assert_eq!(
            call_export(&kernel, process_id, thread_id, "ExTerminateThread", &[0x55]),
            0
        );
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Running
        );

        let mut interpreter = PpcInterpreter::default();
        for expected_routine in [0x800, 0x804] {
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
            assert_eq!(interpreter.state.pc, expected_routine);
            if expected_routine == 0x800 {
                // A repeated termination request while the rundown callback is
                // active must not drop its frame or terminate the thread early.
                kernel.terminate_thread(thread_id, 0x55).unwrap();
                assert_eq!(
                    kernel.scheduler.thread(thread_id).unwrap().state,
                    GuestThreadState::Ready
                );
                // A guest exception/error inside the rundown routine must
                // preserve the active frame so execution can resume later.
                kernel
                    .processes
                    .write_guest_bytes(process_id, GuestAddress(0x800), &0_u32.to_be_bytes())
                    .unwrap();
                assert!(matches!(
                    kernel.run_guest_quantum(0, &mut interpreter, 1, |_, _| {
                        Err(STATUS_NOT_SUPPORTED)
                    }),
                    Err(KernelExecutionError::Cpu(
                        PpcError::UnsupportedInstruction { .. }
                    ))
                ));
                assert!(
                    kernel
                        .callback_frames
                        .lock()
                        .unwrap()
                        .contains_key(&thread_id)
                );
                assert!(
                    kernel
                        .pending_terminations
                        .lock()
                        .unwrap()
                        .get(&thread_id)
                        .is_some_and(|termination| termination.active_rundown)
                );
                kernel
                    .processes
                    .write_guest_bytes(
                        process_id,
                        GuestAddress(0x800),
                        &0x4E80_0020_u32.to_be_bytes(),
                    )
                    .unwrap();
            }
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
        }
        kernel
            .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
            .unwrap();

        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Terminated
        );
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().exit_status,
            Some(0x55)
        );
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(0));
        assert!(
            !kernel
                .processes
                .process(process_id)
                .unwrap()
                .threads
                .contains(&thread_id)
        );
        for apc_address in apc_addresses {
            let bytes = kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(apc_address),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap();
            let cleared = GuestApc::decode(&bytes).unwrap();
            let apc_list = apc_address + 8;
            assert_eq!(cleared.enqueued, 0);
            assert_eq!(cleared.list_entry.forward, apc_list);
            assert_eq!(cleared.list_entry.backward, apc_list);
        }
    }

    #[test]
    fn process_termination_runs_rundown_and_waits_for_active_callbacks() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x800),
                0x100,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x9000),
                GUEST_KTHREAD_SIZE,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0xA000),
                crate::kernel_abi::GUEST_APC_SIZE * 2,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        for routine in [0x800, 0x804] {
            kernel
                .processes
                .write_guest_bytes(
                    process_id,
                    GuestAddress(routine),
                    &0x4E80_0020_u32.to_be_bytes(),
                )
                .unwrap();
        }

        let thread_id = 0x616;
        kernel
            .create_thread_at(
                process_id,
                GuestAddress(0x9000),
                GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap(),
            )
            .unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();

        let apc_addresses = [0xA000, 0xA000 + crate::kernel_abi::GUEST_APC_SIZE as u32];
        for (apc_address, rundown_routine) in apc_addresses.into_iter().zip([0x800, 0x804]) {
            let apc_list = apc_address + 8;
            let guest_apc = GuestApc {
                object_type: GuestObjectType::Apc as u16,
                processor_mode: 1,
                enqueued: 1,
                thread: 0x9000,
                list_entry: GuestListEntry {
                    forward: apc_list,
                    backward: apc_list,
                },
                kernel_routine: 0,
                rundown_routine,
                normal_routine: 0,
                normal_context: 0,
                argument1: 0,
                argument2: 0,
            };
            kernel
                .processes
                .write_guest_bytes(process_id, GuestAddress(apc_address), &guest_apc.encode())
                .unwrap();
            assert_eq!(
                kernel.scheduler.insert_apc(KernelApc {
                    apc_address,
                    thread_id,
                    kernel_routine: 0,
                    rundown_routine,
                    normal_routine: 0,
                    normal_context: 0,
                    argument1: 0,
                    argument2: 0,
                    processor_mode: 1,
                }),
                Ok(true)
            );
        }

        assert_eq!(kernel.scheduler.schedule_next(0), Ok(Some(thread_id)));
        kernel.terminate_process(process_id, 0x55).unwrap();
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Running
        );

        let mut interpreter = PpcInterpreter::default();
        for expected_routine in [0x800, 0x804] {
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
            assert_eq!(interpreter.state.pc, expected_routine);
            if expected_routine == 0x800 {
                // A repeated termination request while the rundown callback is
                // active must not drop its frame or terminate the thread early.
                kernel.terminate_thread(thread_id, 0x55).unwrap();
                assert_eq!(
                    kernel.scheduler.thread(thread_id).unwrap().state,
                    GuestThreadState::Ready
                );
            }
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap();
        }
        kernel
            .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
            .unwrap();

        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Terminated
        );
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().exit_status,
            Some(0x55)
        );
        assert_eq!(
            kernel.processes.process(process_id).unwrap().state,
            GuestProcessState::Terminated
        );
        assert_eq!(kernel.scheduler.pending_apc_count(thread_id), Ok(0));
        assert!(
            !kernel
                .processes
                .process(process_id)
                .unwrap()
                .threads
                .contains(&thread_id)
        );
        for apc_address in apc_addresses {
            let bytes = kernel
                .processes
                .read_guest_bytes(
                    process_id,
                    GuestAddress(apc_address),
                    crate::kernel_abi::GUEST_APC_SIZE,
                )
                .unwrap();
            let cleared = GuestApc::decode(&bytes).unwrap();
            let apc_list = apc_address + 8;
            assert_eq!(cleared.enqueued, 0);
            assert_eq!(cleared.list_entry.forward, apc_list);
            assert_eq!(cleared.list_entry.backward, apc_list);
        }
    }

    #[test]
    fn guest_data_load_and_store_faults_route_to_data_storage_vector() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel
            .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
            .unwrap();
        kernel
            .processes
            .map_memory(
                process,
                GuestAddress(0x1000),
                0x1000,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process,
                GuestAddress(0x1000),
                &0x8064_0000_u32.to_be_bytes(),
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process,
                GuestAddress(0x1100),
                &0x9064_0000_u32.to_be_bytes(),
            )
            .unwrap();

        let mut load_thread = GuestThread::new(0xA20, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap();
        load_thread.context.gpr[4] = 0xDEAD_BEE0;
        kernel.create_thread(process, load_thread).unwrap();
        kernel.scheduler.make_ready(0xA20).unwrap();

        let mut store_thread = GuestThread::new(0xA21, 0x35000, 0x4000, 0x1100, 0, 8, 2).unwrap();
        store_thread.context.gpr[4] = 0xCAFE_BAB0;
        kernel.create_thread(process, store_thread).unwrap();
        kernel.scheduler.make_ready(0xA21).unwrap();

        let mut load_cpu = PpcInterpreter::default();
        kernel
            .run_guest_quantum(0, &mut load_cpu, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
            .unwrap();
        assert_eq!(load_cpu.state.pc, crate::cpu::PPC_DATA_STORAGE_VECTOR);
        assert_eq!(load_cpu.state.srr0, 0x1000);
        assert_eq!(load_cpu.state.dar, 0xDEAD_BEE0);
        assert_eq!(load_cpu.state.dsisr, 0);

        let mut store_cpu = PpcInterpreter::default();
        kernel
            .run_guest_quantum(1, &mut store_cpu, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
            .unwrap();
        assert_eq!(store_cpu.state.pc, crate::cpu::PPC_DATA_STORAGE_VECTOR);
        assert_eq!(store_cpu.state.srr0, 0x1100);
        assert_eq!(store_cpu.state.dar, 0xCAFE_BAB0);
        assert_eq!(store_cpu.state.dsisr, crate::cpu::PPC_DSISR_STORE);
    }

    #[test]
    fn integrated_quantum_routes_alignment_exception_to_guest_vector() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x1000),
                0x1000,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        // lmw r3,1(r4) must raise Alignment before the unmapped memory access.
        let instruction = (46_u32 << 26) | (3 << 21) | (4 << 16) | 1;
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x1000), &instruction.to_be_bytes())
            .unwrap();

        let thread_id = 0x516;
        let mut thread = GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap();
        thread.context.gpr[4] = 0x2000;
        kernel.create_thread(process_id, thread).unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();

        let mut interpreter = PpcInterpreter::default();
        assert_eq!(
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap(),
            Some((thread_id, 1))
        );
        let saved = kernel.scheduler.load_context(thread_id).unwrap();
        assert_eq!(saved.pc, crate::cpu::PPC_ALIGNMENT_VECTOR);
        assert_eq!(saved.srr0, 0x1000);
        assert_eq!(saved.dar, 0x2001);
        assert_eq!(saved.dsisr, 0);
    }

    #[test]
    fn integrated_quantum_delivers_external_interrupt_at_instruction_boundary() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x1000),
                0x1000,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0x1000),
                &0x6000_0000_u32.to_be_bytes(),
            )
            .unwrap();

        let thread_id = 0x517;
        let mut thread = GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap();
        thread.context.msr |= crate::cpu::PPC_MSR_EE;
        kernel.create_thread(process_id, thread).unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();

        let mut interpreter = PpcInterpreter::default();
        interpreter.request_external_interrupt();
        assert_eq!(
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap(),
            Some((thread_id, 1))
        );
        let saved = kernel.scheduler.load_context(thread_id).unwrap();
        assert_eq!(saved.pc, crate::cpu::PPC_EXTERNAL_INTERRUPT_VECTOR);
        assert_eq!(saved.srr0, 0x1000);
        assert_eq!(saved.msr & crate::cpu::PPC_MSR_EE, 0);
    }

    #[test]
    fn integrated_quantum_delivers_decrementer_interrupt_from_time_base() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x1000),
                0x1000,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        kernel
            .processes
            .write_guest_bytes(
                process_id,
                GuestAddress(0x1000),
                &0x6000_0000_u32.to_be_bytes(),
            )
            .unwrap();

        let thread_id = 0x518;
        let mut thread = GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 1).unwrap();
        thread.context.msr |= crate::cpu::PPC_MSR_EE;
        kernel.create_thread(process_id, thread).unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();

        let mut interpreter = PpcInterpreter::default();
        interpreter.advance_decrementer(1);
        assert_eq!(
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap(),
            Some((thread_id, 1))
        );
        let saved = kernel.scheduler.load_context(thread_id).unwrap();
        assert_eq!(saved.pc, crate::cpu::PPC_DECREMENTER_VECTOR);
        assert_eq!(saved.srr0, 0x1000);
        assert_eq!(saved.msr & crate::cpu::PPC_MSR_EE, 0);
    }

    #[test]
    fn integrated_quantum_routes_fp_unavailable_exception_to_guest_vector() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel
            .processes
            .map_memory(
                process_id,
                GuestAddress(0x800),
                0x804,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();

        // rfid at 0x800 is the guest handler's return instruction.
        // fadd at 0x1000 must raise FP-unavailable while MSR[FP] is clear.
        let mut code = Vec::new();
        code.extend_from_slice(&((19_u32 << 26) | (18 << 1)).to_be_bytes());
        code.resize(0x800, 0);
        code.extend_from_slice(
            &((63_u32 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1)).to_be_bytes(),
        );
        kernel
            .processes
            .write_guest_bytes(process_id, GuestAddress(0x800), &code)
            .unwrap();

        let thread_id = 0x515;
        // Production title threads enable MSR[FP] by default. This
        // architectural fault test explicitly disables it for the guest.
        let mut thread = GuestThread::new(thread_id, 0x30000, 0x4000, 0x1000, 0, 8, 0x3F).unwrap();
        thread.context.msr &= !crate::cpu::PPC_MSR_FP;
        kernel.create_thread(process_id, thread).unwrap();
        kernel.scheduler.make_ready(thread_id).unwrap();

        let mut interpreter = PpcInterpreter::default();
        assert_eq!(
            kernel
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| { Err(STATUS_NOT_SUPPORTED) })
                .unwrap(),
            Some((thread_id, 1))
        );
        let saved = kernel.scheduler.load_context(thread_id).unwrap();
        assert_eq!(saved.pc, crate::cpu::PPC_FP_UNAVAILABLE_VECTOR);
        assert_eq!(saved.srr0, 0x1000);
        assert_eq!(
            kernel.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
    }
}
