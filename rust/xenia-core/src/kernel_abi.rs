//! Guest-memory ABI layouts for the Xbox 360 kernel object manager.
//!
//! Layouts are serialized explicitly because guest fields are big-endian and
//! host alignment must never affect guest-visible structure sizes.

pub const GUEST_DISPATCH_HEADER_SIZE: usize = 0x10;
pub const GUEST_OBJECT_HEADER_SIZE: usize = 0x10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum GuestObjectType {
    EventNotification = 0x00,
    EventSynchronization = 0x01,
    Mutant = 0x02,
    Process = 0x03,
    Queue = 0x04,
    Semaphore = 0x05,
    Thread = 0x06,
    TimerNotification = 0x08,
    TimerSynchronization = 0x09,
    Apc = 0x12,
    Dpc = 0x13,
    DeviceQueue = 0x14,
    EventPair = 0x15,
    Interrupt = 0x16,
    Profile = 0x17,
    Undefined = 0xFF,
}

impl GuestObjectType {
    pub fn from_raw(value: u8) -> Option<Self> {
        Some(match value {
            0x00 => Self::EventNotification,
            0x01 => Self::EventSynchronization,
            0x02 => Self::Mutant,
            0x03 => Self::Process,
            0x04 => Self::Queue,
            0x05 => Self::Semaphore,
            0x06 => Self::Thread,
            0x08 => Self::TimerNotification,
            0x09 => Self::TimerSynchronization,
            0x12 => Self::Apc,
            0x13 => Self::Dpc,
            0x14 => Self::DeviceQueue,
            0x15 => Self::EventPair,
            0x16 => Self::Interrupt,
            0x17 => Self::Profile,
            0xFF => Self::Undefined,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KernelAbiError {
    BufferTooSmall { expected: usize, actual: usize },
}

/// Xbox 360 X_DISPATCH_HEADER, exactly 0x10 bytes.
///
/// The first four bytes are four independent one-byte fields. Their semantic
/// names overlap in the original C union and are interpreted by object type.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GuestDispatcherHeader {
    pub object_type: u8,
    pub flags: u8,
    pub size_or_hand: u8,
    pub inserted_or_debug_active: u8,
    pub signal_state: i32,
    pub wait_list_forward: u32,
    pub wait_list_backward: u32,
}

impl GuestDispatcherHeader {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_DISPATCH_HEADER_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_DISPATCH_HEADER_SIZE,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            object_type: bytes[0],
            flags: bytes[1],
            size_or_hand: bytes[2],
            inserted_or_debug_active: bytes[3],
            signal_state: i32::from_be_bytes(bytes[4..8].try_into().expect("fixed slice")),
            wait_list_forward: u32::from_be_bytes(bytes[8..12].try_into().expect("fixed slice")),
            wait_list_backward: u32::from_be_bytes(bytes[12..16].try_into().expect("fixed slice")),
        })
    }

    pub fn encode(self) -> [u8; GUEST_DISPATCH_HEADER_SIZE] {
        let mut bytes = [0; GUEST_DISPATCH_HEADER_SIZE];
        bytes[0] = self.object_type;
        bytes[1] = self.flags;
        bytes[2] = self.size_or_hand;
        bytes[3] = self.inserted_or_debug_active;
        bytes[4..8].copy_from_slice(&self.signal_state.to_be_bytes());
        bytes[8..12].copy_from_slice(&self.wait_list_forward.to_be_bytes());
        bytes[12..16].copy_from_slice(&self.wait_list_backward.to_be_bytes());
        bytes
    }

    pub fn known_object_type(self) -> Option<GuestObjectType> {
        GuestObjectType::from_raw(self.object_type)
    }
}

/// Xbox 360 X_OBJECT_HEADER, exactly 0x10 bytes. The final byte is structure
/// padding after the signed 8-bit hash index and is preserved on round-trip.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GuestObjectHeader {
    pub pointer_count: i32,
    pub handle_count: i32,
    pub object_type_pointer: u32,
    pub flags: i16,
    pub hash_index: i8,
    pub padding: u8,
}

impl GuestObjectHeader {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_OBJECT_HEADER_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_OBJECT_HEADER_SIZE,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            pointer_count: i32::from_be_bytes(bytes[0..4].try_into().expect("fixed slice")),
            handle_count: i32::from_be_bytes(bytes[4..8].try_into().expect("fixed slice")),
            object_type_pointer: u32::from_be_bytes(bytes[8..12].try_into().expect("fixed slice")),
            flags: i16::from_be_bytes(bytes[12..14].try_into().expect("fixed slice")),
            hash_index: bytes[14] as i8,
            padding: bytes[15],
        })
    }

    pub fn encode(self) -> [u8; GUEST_OBJECT_HEADER_SIZE] {
        let mut bytes = [0; GUEST_OBJECT_HEADER_SIZE];
        bytes[0..4].copy_from_slice(&self.pointer_count.to_be_bytes());
        bytes[4..8].copy_from_slice(&self.handle_count.to_be_bytes());
        bytes[8..12].copy_from_slice(&self.object_type_pointer.to_be_bytes());
        bytes[12..14].copy_from_slice(&self.flags.to_be_bytes());
        bytes[14] = self.hash_index as u8;
        bytes[15] = self.padding;
        bytes
    }
}

pub const GUEST_LIST_ENTRY_SIZE: usize = 0x08;
pub const GUEST_KWAIT_BLOCK_SIZE: usize = 0x18;

/// Two-pointer LIST_ENTRY stored in guest big-endian byte order.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GuestListEntry {
    pub forward: u32,
    pub backward: u32,
}

impl GuestListEntry {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_LIST_ENTRY_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_LIST_ENTRY_SIZE,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            forward: u32::from_be_bytes(bytes[0..4].try_into().expect("checked list entry size")),
            backward: u32::from_be_bytes(bytes[4..8].try_into().expect("checked list entry size")),
        })
    }

    pub fn encode(self) -> [u8; GUEST_LIST_ENTRY_SIZE] {
        let mut bytes = [0; GUEST_LIST_ENTRY_SIZE];
        bytes[0..4].copy_from_slice(&self.forward.to_be_bytes());
        bytes[4..8].copy_from_slice(&self.backward.to_be_bytes());
        bytes
    }
}

/// Values used by X_KWAIT_BLOCK::wait_type in the Xenon kernel ABI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum GuestWaitType {
    WaitAll = 0,
    WaitAny = 1,
    Unknown3 = 3,
}

impl GuestWaitType {
    pub fn from_raw(value: u16) -> Option<Self> {
        Some(match value {
            0 => Self::WaitAll,
            1 => Self::WaitAny,
            3 => Self::Unknown3,
            _ => return None,
        })
    }
}

/// Exact 0x18-byte X_KWAIT_BLOCK structure.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GuestKWaitBlock {
    pub wait_list_entry: GuestListEntry,
    pub thread: u32,
    pub object: u32,
    pub next_wait_block: u32,
    pub wait_result_xstatus: u16,
    pub wait_type: u16,
}

impl GuestKWaitBlock {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_KWAIT_BLOCK_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_KWAIT_BLOCK_SIZE,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            wait_list_entry: GuestListEntry::decode(&bytes[0..GUEST_LIST_ENTRY_SIZE])?,
            thread: u32::from_be_bytes(bytes[8..12].try_into().expect("checked wait block size")),
            object: u32::from_be_bytes(bytes[12..16].try_into().expect("checked wait block size")),
            next_wait_block: u32::from_be_bytes(
                bytes[16..20].try_into().expect("checked wait block size"),
            ),
            wait_result_xstatus: u16::from_be_bytes(
                bytes[20..22].try_into().expect("checked wait block size"),
            ),
            wait_type: u16::from_be_bytes(
                bytes[22..24].try_into().expect("checked wait block size"),
            ),
        })
    }

    pub fn encode(self) -> [u8; GUEST_KWAIT_BLOCK_SIZE] {
        let mut bytes = [0; GUEST_KWAIT_BLOCK_SIZE];
        bytes[0..8].copy_from_slice(&self.wait_list_entry.encode());
        bytes[8..12].copy_from_slice(&self.thread.to_be_bytes());
        bytes[12..16].copy_from_slice(&self.object.to_be_bytes());
        bytes[16..20].copy_from_slice(&self.next_wait_block.to_be_bytes());
        bytes[20..22].copy_from_slice(&self.wait_result_xstatus.to_be_bytes());
        bytes[22..24].copy_from_slice(&self.wait_type.to_be_bytes());
        bytes
    }

    pub fn known_wait_type(&self) -> Option<GuestWaitType> {
        GuestWaitType::from_raw(self.wait_type)
    }
}

pub const GUEST_APC_SIZE: usize = 0x28;

/// Guest KAPC layout used by the Xbox 360 kernel (0x28 bytes).
/// All multi-byte values are stored in guest big-endian byte order.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GuestApc {
    pub object_type: u16,
    pub processor_mode: u8,
    pub enqueued: u8,
    pub thread: u32,
    pub list_entry: GuestListEntry,
    pub kernel_routine: u32,
    pub rundown_routine: u32,
    pub normal_routine: u32,
    pub normal_context: u32,
    pub argument1: u32,
    pub argument2: u32,
}

impl GuestApc {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_APC_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_APC_SIZE,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            object_type: u16::from_be_bytes(bytes[0..2].try_into().expect("checked APC size")),
            processor_mode: bytes[2],
            enqueued: bytes[3],
            thread: u32::from_be_bytes(bytes[4..8].try_into().expect("checked APC size")),
            list_entry: GuestListEntry::decode(&bytes[8..16])?,
            kernel_routine: u32::from_be_bytes(bytes[16..20].try_into().expect("checked APC size")),
            rundown_routine: u32::from_be_bytes(
                bytes[20..24].try_into().expect("checked APC size"),
            ),
            normal_routine: u32::from_be_bytes(bytes[24..28].try_into().expect("checked APC size")),
            normal_context: u32::from_be_bytes(bytes[28..32].try_into().expect("checked APC size")),
            argument1: u32::from_be_bytes(bytes[32..36].try_into().expect("checked APC size")),
            argument2: u32::from_be_bytes(bytes[36..40].try_into().expect("checked APC size")),
        })
    }

    pub fn encode(self) -> [u8; GUEST_APC_SIZE] {
        let mut bytes = [0; GUEST_APC_SIZE];
        bytes[0..2].copy_from_slice(&self.object_type.to_be_bytes());
        bytes[2] = self.processor_mode;
        bytes[3] = self.enqueued;
        bytes[4..8].copy_from_slice(&self.thread.to_be_bytes());
        bytes[8..16].copy_from_slice(&self.list_entry.encode());
        bytes[16..20].copy_from_slice(&self.kernel_routine.to_be_bytes());
        bytes[20..24].copy_from_slice(&self.rundown_routine.to_be_bytes());
        bytes[24..28].copy_from_slice(&self.normal_routine.to_be_bytes());
        bytes[28..32].copy_from_slice(&self.normal_context.to_be_bytes());
        bytes[32..36].copy_from_slice(&self.argument1.to_be_bytes());
        bytes[36..40].copy_from_slice(&self.argument2.to_be_bytes());
        bytes
    }
}

pub const GUEST_DPC_SIZE: usize = 0x1C;

/// Guest XDPC layout from Xenia Canary (0x1C bytes).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GuestDpc {
    pub object_type: u16,
    pub selected_cpu_number: u8,
    pub desired_cpu_number: u8,
    pub list_entry: GuestListEntry,
    pub routine: u32,
    pub context: u32,
    pub argument1: u32,
    pub argument2: u32,
}

impl GuestDpc {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_DPC_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_DPC_SIZE,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            object_type: u16::from_be_bytes(bytes[0..2].try_into().expect("checked DPC size")),
            selected_cpu_number: bytes[2],
            desired_cpu_number: bytes[3],
            list_entry: GuestListEntry::decode(&bytes[4..12])?,
            routine: u32::from_be_bytes(bytes[12..16].try_into().expect("checked DPC size")),
            context: u32::from_be_bytes(bytes[16..20].try_into().expect("checked DPC size")),
            argument1: u32::from_be_bytes(bytes[20..24].try_into().expect("checked DPC size")),
            argument2: u32::from_be_bytes(bytes[24..28].try_into().expect("checked DPC size")),
        })
    }

    pub fn encode(self) -> [u8; GUEST_DPC_SIZE] {
        let mut bytes = [0; GUEST_DPC_SIZE];
        bytes[0..2].copy_from_slice(&self.object_type.to_be_bytes());
        bytes[2] = self.selected_cpu_number;
        bytes[3] = self.desired_cpu_number;
        bytes[4..12].copy_from_slice(&self.list_entry.encode());
        bytes[12..16].copy_from_slice(&self.routine.to_be_bytes());
        bytes[16..20].copy_from_slice(&self.context.to_be_bytes());
        bytes[20..24].copy_from_slice(&self.argument1.to_be_bytes());
        bytes[24..28].copy_from_slice(&self.argument2.to_be_bytes());
        bytes
    }
}

pub const GUEST_KPCR_SIZE: usize = 0x2D8;
pub const GUEST_KPCR_TLS_POINTER_OFFSET: usize = 0x00;
pub const GUEST_KPCR_APC_SOFTWARE_INTERRUPT_OFFSET: usize = 0x09;
pub const GUEST_KPCR_CURRENT_IRQL_OFFSET: usize = 0x18;
pub const GUEST_KPCR_PCR_POINTER_OFFSET: usize = 0x30;
pub const GUEST_KPCR_PRCB_POINTER_OFFSET: usize = 0x2A8;
pub const GUEST_KPCR_STACK_BASE_OFFSET: usize = 0x70;
pub const GUEST_KPCR_STACK_END_OFFSET: usize = 0x74;
pub const GUEST_KPCR_CURRENT_THREAD_OFFSET: usize = 0x100;
pub const GUEST_KPCR_CURRENT_CPU_OFFSET: usize = 0x10C;
pub const GUEST_KPCR_DPC_ACTIVE_OFFSET: usize = 0x150;
pub const GUEST_KPCR_PRCB_DATA_OFFSET: usize = 0x100;
pub const GUEST_KPCR_PRCB_DATA_END_OFFSET: usize = 0x2A8;
pub const GUEST_KPRCB_SIZE: usize = 0x1A8;
pub const GUEST_KPRCB_CURRENT_THREAD_OFFSET: usize = 0x00;
pub const GUEST_KPRCB_NEXT_THREAD_OFFSET: usize = 0x04;
pub const GUEST_KPRCB_IDLE_THREAD_OFFSET: usize = 0x08;
pub const GUEST_KPRCB_CURRENT_CPU_OFFSET: usize = 0x0C;
pub const GUEST_KPRCB_PROCESSOR_MASK_OFFSET: usize = 0x10;
pub const GUEST_KPRCB_DPC_CLOCK_OFFSET: usize = 0x14;
pub const GUEST_KPRCB_INTERRUPT_CLOCK_OFFSET: usize = 0x18;
pub const GUEST_KPRCB_IPI_ARGUMENTS_OFFSET: usize = 0x24;
pub const GUEST_KPRCB_TARGETED_IPI_CPUS_MASK_OFFSET: usize = 0x30;
pub const GUEST_KPRCB_IPI_FUNCTION_OFFSET: usize = 0x34;
pub const GUEST_KPRCB_IPI_INITIATOR_PRCB_OFFSET: usize = 0x38;
pub const GUEST_KPRCB_DPC_LOCK_OFFSET: usize = 0x44;
pub const GUEST_KPRCB_QUEUED_DPCS_OFFSET: usize = 0x48;
pub const GUEST_KPRCB_DPC_ACTIVE_OFFSET: usize = 0x50;
pub const GUEST_KPRCB_SPIN_LOCK_OFFSET: usize = 0x54;
pub const GUEST_KPRCB_RUNNING_IDLE_THREAD_OFFSET: usize = 0x58;
pub const GUEST_KPRCB_ENQUEUED_THREADS_OFFSET: usize = 0x5C;
pub const GUEST_KPRCB_READY_THREAD_MASK_OFFSET: usize = 0x60;
pub const GUEST_KPRCB_UNKNOWN_MASK_OFFSET: usize = 0x64;
pub const GUEST_KPRCB_THREAD_EXIT_DPC_OFFSET: usize = 0x168;
pub const GUEST_KPRCB_TERMINATING_THREADS_LIST_OFFSET: usize = 0x184;
pub const GUEST_KPRCB_SWITCH_THREAD_PROCESSOR_DPC_OFFSET: usize = 0x18C;
pub const GUEST_KSEMAPHORE_SIZE: usize = 0x14;
pub const GUEST_KSEMAPHORE_LIMIT_OFFSET: usize = 0x10;
pub const GUEST_KMUTANT_SIZE: usize = 0x20;
pub const GUEST_KMUTANT_LIST_ENTRY_OFFSET: usize = 0x10;
pub const GUEST_KMUTANT_OWNER_OFFSET: usize = 0x18;
pub const GUEST_KMUTANT_ABANDONED_OFFSET: usize = 0x1C;
pub const GUEST_KTIMER_SIZE: usize = 0x28;
pub const GUEST_KTIMER_DUE_TIME_OFFSET: usize = 0x10;
pub const GUEST_KTIMER_LIST_ENTRY_OFFSET: usize = 0x18;
pub const GUEST_KTIMER_DPC_OFFSET: usize = 0x20;
pub const GUEST_KTIMER_PERIOD_OFFSET: usize = 0x24;

/// Exact guest X_KSEMAPHORE image (dispatcher header plus limit).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuestKSemaphore {
    bytes: [u8; GUEST_KSEMAPHORE_SIZE],
}

impl Default for GuestKSemaphore {
    fn default() -> Self {
        Self {
            bytes: [0; GUEST_KSEMAPHORE_SIZE],
        }
    }
}

impl GuestKSemaphore {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_KSEMAPHORE_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_KSEMAPHORE_SIZE,
                actual: bytes.len(),
            });
        }
        let mut storage = [0; GUEST_KSEMAPHORE_SIZE];
        storage.copy_from_slice(&bytes[..GUEST_KSEMAPHORE_SIZE]);
        Ok(Self { bytes: storage })
    }

    pub fn encode(self) -> [u8; GUEST_KSEMAPHORE_SIZE] {
        self.bytes
    }

    pub fn dispatcher_header(&self) -> Result<GuestDispatcherHeader, KernelAbiError> {
        GuestDispatcherHeader::decode(&self.bytes[..GUEST_DISPATCH_HEADER_SIZE])
    }

    pub fn set_dispatcher_header(&mut self, header: GuestDispatcherHeader) {
        self.bytes[..GUEST_DISPATCH_HEADER_SIZE].copy_from_slice(&header.encode());
    }

    pub fn limit(&self) -> u32 {
        u32::from_be_bytes(
            self.bytes[GUEST_KSEMAPHORE_LIMIT_OFFSET..GUEST_KSEMAPHORE_LIMIT_OFFSET + 4]
                .try_into()
                .expect("semaphore limit offset is in range"),
        )
    }

    pub fn set_limit(&mut self, value: u32) {
        self.bytes[GUEST_KSEMAPHORE_LIMIT_OFFSET..GUEST_KSEMAPHORE_LIMIT_OFFSET + 4]
            .copy_from_slice(&value.to_be_bytes());
    }
}

/// Exact guest X_KMUTANT image, preserving its unknown list and padding bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuestKMutant {
    bytes: [u8; GUEST_KMUTANT_SIZE],
}

impl Default for GuestKMutant {
    fn default() -> Self {
        Self {
            bytes: [0; GUEST_KMUTANT_SIZE],
        }
    }
}

impl GuestKMutant {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_KMUTANT_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_KMUTANT_SIZE,
                actual: bytes.len(),
            });
        }
        let mut storage = [0; GUEST_KMUTANT_SIZE];
        storage.copy_from_slice(&bytes[..GUEST_KMUTANT_SIZE]);
        Ok(Self { bytes: storage })
    }

    pub fn encode(self) -> [u8; GUEST_KMUTANT_SIZE] {
        self.bytes
    }

    pub fn dispatcher_header(&self) -> Result<GuestDispatcherHeader, KernelAbiError> {
        GuestDispatcherHeader::decode(&self.bytes[..GUEST_DISPATCH_HEADER_SIZE])
    }

    pub fn set_dispatcher_header(&mut self, header: GuestDispatcherHeader) {
        self.bytes[..GUEST_DISPATCH_HEADER_SIZE].copy_from_slice(&header.encode());
    }

    pub fn list_entry(&self) -> Result<GuestListEntry, KernelAbiError> {
        GuestListEntry::decode(
            &self.bytes[GUEST_KMUTANT_LIST_ENTRY_OFFSET..GUEST_KMUTANT_LIST_ENTRY_OFFSET + 8],
        )
    }

    pub fn set_list_entry(&mut self, value: GuestListEntry) {
        self.bytes[GUEST_KMUTANT_LIST_ENTRY_OFFSET..GUEST_KMUTANT_LIST_ENTRY_OFFSET + 8]
            .copy_from_slice(&value.encode());
    }

    pub fn owner(&self) -> u32 {
        u32::from_be_bytes(
            self.bytes[GUEST_KMUTANT_OWNER_OFFSET..GUEST_KMUTANT_OWNER_OFFSET + 4]
                .try_into()
                .expect("mutant owner offset is in range"),
        )
    }

    pub fn set_owner(&mut self, value: u32) {
        self.bytes[GUEST_KMUTANT_OWNER_OFFSET..GUEST_KMUTANT_OWNER_OFFSET + 4]
            .copy_from_slice(&value.to_be_bytes());
    }

    pub fn abandoned(&self) -> bool {
        self.bytes[GUEST_KMUTANT_ABANDONED_OFFSET] != 0
    }

    pub fn set_abandoned(&mut self, value: bool) {
        self.bytes[GUEST_KMUTANT_ABANDONED_OFFSET] = u8::from(value);
    }
}

/// Exact guest X_KTIMER image, including its intrusive timer-list entry and DPC.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuestKTimer {
    bytes: [u8; GUEST_KTIMER_SIZE],
}

impl Default for GuestKTimer {
    fn default() -> Self {
        Self {
            bytes: [0; GUEST_KTIMER_SIZE],
        }
    }
}

impl GuestKTimer {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_KTIMER_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_KTIMER_SIZE,
                actual: bytes.len(),
            });
        }
        let mut storage = [0; GUEST_KTIMER_SIZE];
        storage.copy_from_slice(&bytes[..GUEST_KTIMER_SIZE]);
        Ok(Self { bytes: storage })
    }

    pub fn encode(self) -> [u8; GUEST_KTIMER_SIZE] {
        self.bytes
    }

    pub fn dispatcher_header(&self) -> Result<GuestDispatcherHeader, KernelAbiError> {
        GuestDispatcherHeader::decode(&self.bytes[..GUEST_DISPATCH_HEADER_SIZE])
    }

    pub fn set_dispatcher_header(&mut self, header: GuestDispatcherHeader) {
        self.bytes[..GUEST_DISPATCH_HEADER_SIZE].copy_from_slice(&header.encode());
    }

    pub fn due_time(&self) -> u64 {
        u64::from_be_bytes(
            self.bytes[GUEST_KTIMER_DUE_TIME_OFFSET..GUEST_KTIMER_DUE_TIME_OFFSET + 8]
                .try_into()
                .expect("timer due-time offset is in range"),
        )
    }

    pub fn set_due_time(&mut self, value: u64) {
        self.bytes[GUEST_KTIMER_DUE_TIME_OFFSET..GUEST_KTIMER_DUE_TIME_OFFSET + 8]
            .copy_from_slice(&value.to_be_bytes());
    }

    pub fn table_bucket_entry(&self) -> Result<GuestListEntry, KernelAbiError> {
        GuestListEntry::decode(
            &self.bytes[GUEST_KTIMER_LIST_ENTRY_OFFSET..GUEST_KTIMER_LIST_ENTRY_OFFSET + 8],
        )
    }

    pub fn set_table_bucket_entry(&mut self, value: GuestListEntry) {
        self.bytes[GUEST_KTIMER_LIST_ENTRY_OFFSET..GUEST_KTIMER_LIST_ENTRY_OFFSET + 8]
            .copy_from_slice(&value.encode());
    }

    pub fn dpc(&self) -> u32 {
        u32::from_be_bytes(
            self.bytes[GUEST_KTIMER_DPC_OFFSET..GUEST_KTIMER_DPC_OFFSET + 4]
                .try_into()
                .expect("timer DPC offset is in range"),
        )
    }

    pub fn set_dpc(&mut self, value: u32) {
        self.bytes[GUEST_KTIMER_DPC_OFFSET..GUEST_KTIMER_DPC_OFFSET + 4]
            .copy_from_slice(&value.to_be_bytes());
    }

    pub fn period(&self) -> u32 {
        u32::from_be_bytes(
            self.bytes[GUEST_KTIMER_PERIOD_OFFSET..GUEST_KTIMER_PERIOD_OFFSET + 4]
                .try_into()
                .expect("timer period offset is in range"),
        )
    }

    pub fn set_period(&mut self, value: u32) {
        self.bytes[GUEST_KTIMER_PERIOD_OFFSET..GUEST_KTIMER_PERIOD_OFFSET + 4]
            .copy_from_slice(&value.to_be_bytes());
    }
}

/// Guest KPCR storage. Unknown bytes are retained verbatim across updates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuestKpcr {
    bytes: [u8; GUEST_KPCR_SIZE],
}

impl Default for GuestKpcr {
    fn default() -> Self {
        Self {
            bytes: [0; GUEST_KPCR_SIZE],
        }
    }
}

impl GuestKpcr {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_KPCR_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_KPCR_SIZE,
                actual: bytes.len(),
            });
        }
        let mut storage = [0; GUEST_KPCR_SIZE];
        storage.copy_from_slice(&bytes[..GUEST_KPCR_SIZE]);
        Ok(Self { bytes: storage })
    }

    pub fn encode(self) -> [u8; GUEST_KPCR_SIZE] {
        self.bytes
    }

    fn read_u32(&self, offset: usize) -> u32 {
        u32::from_be_bytes(
            self.bytes[offset..offset + 4]
                .try_into()
                .expect("KPCR field offset is in range"),
        )
    }

    fn write_u32(&mut self, offset: usize, value: u32) {
        self.bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    pub fn tls_pointer(&self) -> u32 {
        self.read_u32(GUEST_KPCR_TLS_POINTER_OFFSET)
    }

    pub fn set_tls_pointer(&mut self, value: u32) {
        self.write_u32(GUEST_KPCR_TLS_POINTER_OFFSET, value);
    }

    pub fn apc_software_interrupt_state(&self) -> u8 {
        self.bytes[GUEST_KPCR_APC_SOFTWARE_INTERRUPT_OFFSET]
    }

    pub fn set_apc_software_interrupt_state(&mut self, value: u8) {
        self.bytes[GUEST_KPCR_APC_SOFTWARE_INTERRUPT_OFFSET] = value;
    }

    pub fn current_irql(&self) -> u8 {
        self.bytes[GUEST_KPCR_CURRENT_IRQL_OFFSET]
    }

    pub fn set_current_irql(&mut self, value: u8) {
        self.bytes[GUEST_KPCR_CURRENT_IRQL_OFFSET] = value;
    }

    pub fn prcb_pointer(&self) -> u32 {
        self.read_u32(GUEST_KPCR_PRCB_POINTER_OFFSET)
    }

    pub fn set_prcb_pointer(&mut self, value: u32) {
        self.write_u32(GUEST_KPCR_PRCB_POINTER_OFFSET, value);
    }

    pub fn pcr_pointer(&self) -> u64 {
        u64::from_be_bytes(
            self.bytes[GUEST_KPCR_PCR_POINTER_OFFSET..GUEST_KPCR_PCR_POINTER_OFFSET + 8]
                .try_into()
                .expect("KPCR PCR pointer offset is in range"),
        )
    }

    pub fn set_pcr_pointer(&mut self, value: u64) {
        self.bytes[GUEST_KPCR_PCR_POINTER_OFFSET..GUEST_KPCR_PCR_POINTER_OFFSET + 8]
            .copy_from_slice(&value.to_be_bytes());
    }

    pub fn stack_base(&self) -> u32 {
        self.read_u32(GUEST_KPCR_STACK_BASE_OFFSET)
    }

    pub fn set_stack_base(&mut self, value: u32) {
        self.write_u32(GUEST_KPCR_STACK_BASE_OFFSET, value);
    }

    pub fn stack_end(&self) -> u32 {
        self.read_u32(GUEST_KPCR_STACK_END_OFFSET)
    }

    pub fn set_stack_end(&mut self, value: u32) {
        self.write_u32(GUEST_KPCR_STACK_END_OFFSET, value);
    }

    pub fn current_thread(&self) -> u32 {
        self.read_u32(GUEST_KPCR_CURRENT_THREAD_OFFSET)
    }

    pub fn set_current_thread(&mut self, value: u32) {
        self.write_u32(GUEST_KPCR_CURRENT_THREAD_OFFSET, value);
    }

    pub fn current_cpu(&self) -> u8 {
        self.bytes[GUEST_KPCR_CURRENT_CPU_OFFSET]
    }

    pub fn set_current_cpu(&mut self, value: u8) {
        self.bytes[GUEST_KPCR_CURRENT_CPU_OFFSET] = value;
    }

    pub fn dpc_active(&self) -> u32 {
        self.read_u32(GUEST_KPCR_DPC_ACTIVE_OFFSET)
    }

    pub fn set_dpc_active(&mut self, value: u32) {
        self.write_u32(GUEST_KPCR_DPC_ACTIVE_OFFSET, value);
    }

    pub fn prcb_data(&self) -> Result<GuestKprcb, KernelAbiError> {
        GuestKprcb::decode(
            &self.bytes[GUEST_KPCR_PRCB_DATA_OFFSET..GUEST_KPCR_PRCB_DATA_END_OFFSET],
        )
    }

    pub fn set_prcb_data(&mut self, prcb: &GuestKprcb) {
        self.bytes[GUEST_KPCR_PRCB_DATA_OFFSET..GUEST_KPCR_PRCB_DATA_END_OFFSET]
            .copy_from_slice(&prcb.bytes);
    }
}

/// Exact Xenon X_KPRCB storage embedded in each guest KPCR. Unknown bytes are
/// retained verbatim so unmodeled scheduler and interrupt state is not lost.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuestKprcb {
    bytes: [u8; GUEST_KPRCB_SIZE],
}

impl Default for GuestKprcb {
    fn default() -> Self {
        Self {
            bytes: [0; GUEST_KPRCB_SIZE],
        }
    }
}

impl GuestKprcb {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_KPRCB_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_KPRCB_SIZE,
                actual: bytes.len(),
            });
        }
        let mut storage = [0; GUEST_KPRCB_SIZE];
        storage.copy_from_slice(&bytes[..GUEST_KPRCB_SIZE]);
        Ok(Self { bytes: storage })
    }

    pub fn encode(self) -> [u8; GUEST_KPRCB_SIZE] {
        self.bytes
    }

    fn read_u32(&self, offset: usize) -> u32 {
        u32::from_be_bytes(
            self.bytes[offset..offset + 4]
                .try_into()
                .expect("KPRCB field offset is in range"),
        )
    }

    fn write_u32(&mut self, offset: usize, value: u32) {
        self.bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    pub fn current_thread(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_CURRENT_THREAD_OFFSET)
    }

    pub fn set_current_thread(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_CURRENT_THREAD_OFFSET, value);
    }

    pub fn next_thread(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_NEXT_THREAD_OFFSET)
    }

    pub fn set_next_thread(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_NEXT_THREAD_OFFSET, value);
    }

    pub fn idle_thread(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_IDLE_THREAD_OFFSET)
    }

    pub fn set_idle_thread(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_IDLE_THREAD_OFFSET, value);
    }

    pub fn current_cpu(&self) -> u8 {
        self.bytes[GUEST_KPRCB_CURRENT_CPU_OFFSET]
    }

    pub fn set_current_cpu(&mut self, value: u8) {
        self.bytes[GUEST_KPRCB_CURRENT_CPU_OFFSET] = value;
    }

    pub fn processor_mask(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_PROCESSOR_MASK_OFFSET)
    }

    pub fn set_processor_mask(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_PROCESSOR_MASK_OFFSET, value);
    }

    pub fn dpc_clock(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_DPC_CLOCK_OFFSET)
    }

    pub fn set_dpc_clock(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_DPC_CLOCK_OFFSET, value);
    }

    pub fn interrupt_clock(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_INTERRUPT_CLOCK_OFFSET)
    }

    pub fn set_interrupt_clock(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_INTERRUPT_CLOCK_OFFSET, value);
    }

    pub fn ipi_argument(&self, index: usize) -> Option<u32> {
        (index < 3).then(|| self.read_u32(GUEST_KPRCB_IPI_ARGUMENTS_OFFSET + index * 4))
    }

    pub fn set_ipi_argument(&mut self, index: usize, value: u32) -> bool {
        if index >= 3 {
            return false;
        }
        self.write_u32(GUEST_KPRCB_IPI_ARGUMENTS_OFFSET + index * 4, value);
        true
    }

    pub fn targeted_ipi_cpus_mask(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_TARGETED_IPI_CPUS_MASK_OFFSET)
    }

    pub fn set_targeted_ipi_cpus_mask(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_TARGETED_IPI_CPUS_MASK_OFFSET, value);
    }

    pub fn ipi_function(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_IPI_FUNCTION_OFFSET)
    }

    pub fn set_ipi_function(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_IPI_FUNCTION_OFFSET, value);
    }

    pub fn ipi_initiator_prcb(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_IPI_INITIATOR_PRCB_OFFSET)
    }

    pub fn set_ipi_initiator_prcb(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_IPI_INITIATOR_PRCB_OFFSET, value);
    }

    pub fn dpc_lock(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_DPC_LOCK_OFFSET)
    }

    pub fn set_dpc_lock(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_DPC_LOCK_OFFSET, value);
    }

    pub fn queued_dpcs_list_head(&self) -> Result<GuestListEntry, KernelAbiError> {
        GuestListEntry::decode(
            &self.bytes[GUEST_KPRCB_QUEUED_DPCS_OFFSET..GUEST_KPRCB_QUEUED_DPCS_OFFSET + 8],
        )
    }

    pub fn set_queued_dpcs_list_head(&mut self, value: GuestListEntry) {
        self.bytes[GUEST_KPRCB_QUEUED_DPCS_OFFSET..GUEST_KPRCB_QUEUED_DPCS_OFFSET + 8]
            .copy_from_slice(&value.encode());
    }

    pub fn dpc_active(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_DPC_ACTIVE_OFFSET)
    }

    pub fn set_dpc_active(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_DPC_ACTIVE_OFFSET, value);
    }

    pub fn spin_lock(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_SPIN_LOCK_OFFSET)
    }

    pub fn set_spin_lock(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_SPIN_LOCK_OFFSET, value);
    }

    pub fn enqueued_threads_list(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_ENQUEUED_THREADS_OFFSET)
    }

    pub fn set_enqueued_threads_list(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_ENQUEUED_THREADS_OFFSET, value);
    }

    pub fn unknown_mask(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_UNKNOWN_MASK_OFFSET)
    }

    pub fn set_unknown_mask(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_UNKNOWN_MASK_OFFSET, value);
    }

    pub fn terminating_threads_list(&self) -> Result<GuestListEntry, KernelAbiError> {
        GuestListEntry::decode(
            &self.bytes[GUEST_KPRCB_TERMINATING_THREADS_LIST_OFFSET
                ..GUEST_KPRCB_TERMINATING_THREADS_LIST_OFFSET + 8],
        )
    }

    pub fn set_terminating_threads_list(&mut self, value: GuestListEntry) {
        self.bytes[GUEST_KPRCB_TERMINATING_THREADS_LIST_OFFSET
            ..GUEST_KPRCB_TERMINATING_THREADS_LIST_OFFSET + 8]
            .copy_from_slice(&value.encode());
    }

    pub fn thread_exit_dpc(&self) -> Result<GuestDpc, KernelAbiError> {
        GuestDpc::decode(
            &self.bytes[GUEST_KPRCB_THREAD_EXIT_DPC_OFFSET
                ..GUEST_KPRCB_THREAD_EXIT_DPC_OFFSET + GUEST_DPC_SIZE],
        )
    }

    pub fn set_thread_exit_dpc(&mut self, value: GuestDpc) {
        self.bytes[GUEST_KPRCB_THREAD_EXIT_DPC_OFFSET
            ..GUEST_KPRCB_THREAD_EXIT_DPC_OFFSET + GUEST_DPC_SIZE]
            .copy_from_slice(&value.encode());
    }

    pub fn switch_thread_processor_dpc(&self) -> Result<GuestDpc, KernelAbiError> {
        GuestDpc::decode(
            &self.bytes[GUEST_KPRCB_SWITCH_THREAD_PROCESSOR_DPC_OFFSET
                ..GUEST_KPRCB_SWITCH_THREAD_PROCESSOR_DPC_OFFSET + GUEST_DPC_SIZE],
        )
    }

    pub fn set_switch_thread_processor_dpc(&mut self, value: GuestDpc) {
        self.bytes[GUEST_KPRCB_SWITCH_THREAD_PROCESSOR_DPC_OFFSET
            ..GUEST_KPRCB_SWITCH_THREAD_PROCESSOR_DPC_OFFSET + GUEST_DPC_SIZE]
            .copy_from_slice(&value.encode());
    }

    pub fn running_idle_thread(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_RUNNING_IDLE_THREAD_OFFSET)
    }

    pub fn set_running_idle_thread(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_RUNNING_IDLE_THREAD_OFFSET, value);
    }

    pub fn ready_thread_mask(&self) -> u32 {
        self.read_u32(GUEST_KPRCB_READY_THREAD_MASK_OFFSET)
    }

    pub fn set_ready_thread_mask(&mut self, value: u32) {
        self.write_u32(GUEST_KPRCB_READY_THREAD_MASK_OFFSET, value);
    }
}

/// Guest-visible Xenon KTHREAD layout from Xenia Canary's X_KTHREAD.
/// Unknown bytes are retained verbatim so fields not yet modeled are not lost.
pub const GUEST_KTHREAD_SIZE: usize = 0xAB0;

pub const GUEST_KTHREAD_STACK_BASE_OFFSET: usize = 0x5C;
pub const GUEST_KTHREAD_STACK_LIMIT_OFFSET: usize = 0x60;
pub const GUEST_KTHREAD_STACK_KERNEL_OFFSET: usize = 0x64;
pub const GUEST_KTHREAD_TLS_ADDRESS_OFFSET: usize = 0x68;
pub const GUEST_KTHREAD_STATE_OFFSET: usize = 0x6C;
pub const GUEST_KTHREAD_PRIORITY_OFFSET: usize = 0x70;
pub const GUEST_KTHREAD_APC_DISABLE_COUNT_OFFSET: usize = 0xB0;
pub const GUEST_KTHREAD_BASE_PRIORITY_OFFSET: usize = 0xB9;
pub const GUEST_KTHREAD_PRIORITY_DECREMENT_OFFSET: usize = 0xBA;
pub const GUEST_KTHREAD_BOOST_DISABLED_OFFSET: usize = 0xBB;
pub const GUEST_KTHREAD_SUSPEND_COUNT_OFFSET: usize = 0xBC;
pub const GUEST_KTHREAD_BASE_PRIORITY_COPY_OFFSET: usize = 0xC9;
pub const GUEST_KTHREAD_MAX_DYNAMIC_PRIORITY_OFFSET: usize = 0xCA;
pub const GUEST_KTHREAD_ALERTED_OFFSET: usize = 0x6D;
pub const GUEST_KTHREAD_ALERTABLE_OFFSET: usize = 0x6F;
pub const GUEST_KTHREAD_EXECUTING_KERNEL_APC_OFFSET: usize = 0x88;
pub const GUEST_KTHREAD_DEFERRED_APC_SOFTWARE_INTERRUPT_STATE_OFFSET: usize = 0x89;
pub const GUEST_KTHREAD_USER_APC_PENDING_OFFSET: usize = 0x8A;
pub const GUEST_KTHREAD_MAY_QUEUE_APCS_OFFSET: usize = 0x8B;
pub const GUEST_KTHREAD_WAIT_RESULT_OFFSET: usize = 0xA0;
pub const GUEST_KTHREAD_WAIT_IRQL_OFFSET: usize = 0xA4;
pub const GUEST_KTHREAD_PROCESSOR_MODE_OFFSET: usize = 0xA5;
pub const GUEST_KTHREAD_WAIT_NEXT_OFFSET: usize = 0xA6;
pub const GUEST_KTHREAD_WAIT_REASON_OFFSET: usize = 0xA7;
pub const GUEST_KTHREAD_WAIT_BLOCKS_OFFSET: usize = 0xA8;
pub const GUEST_KTHREAD_QUANTUM_OFFSET: usize = 0xB4;
pub const GUEST_KTHREAD_WAS_PREEMPTED_OFFSET: usize = 0xBD;
pub const GUEST_KTHREAD_TERMINATED_OFFSET: usize = 0xBE;
pub const GUEST_KTHREAD_CURRENT_CPU_OFFSET: usize = 0xBF;
pub const GUEST_KTHREAD_PRCB_POINTER_OFFSET: usize = 0xC0;
pub const GUEST_KTHREAD_PRCB_POINTER_COPY_OFFSET: usize = 0xC4;
pub const GUEST_KTHREAD_PROCESS_OFFSET: usize = 0x84;
pub const GUEST_KTHREAD_EXIT_STATUS_OFFSET: usize = 0x140;
pub const GUEST_KTHREAD_THREAD_ID_OFFSET: usize = 0x14C;
pub const GUEST_KTHREAD_START_ADDRESS_OFFSET: usize = 0x150;
pub const GUEST_KTHREAD_LAST_ERROR_OFFSET: usize = 0x160;
pub const GUEST_KTHREAD_CREATION_FLAGS_OFFSET: usize = 0x16C;
pub const GUEST_KTHREAD_VSCR_OFFSET: usize = 0x170;
pub const GUEST_KTHREAD_VMX_CONTEXT_OFFSET: usize = 0x180;
pub const GUEST_KTHREAD_FPSCR_OFFSET: usize = 0x980;
pub const GUEST_KTHREAD_FPU_CONTEXT_OFFSET: usize = 0x988;

/// Values observed in X_KTHREAD::thread_state (not the host scheduler enum).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum GuestKThreadState {
    Initialized = 0,
    Ready = 1,
    Running = 2,
    Standby = 3,
    Terminated = 4,
    Waiting = 5,
    Unknown = 6,
}

impl GuestKThreadState {
    pub fn from_raw(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::Initialized,
            1 => Self::Ready,
            2 => Self::Running,
            3 => Self::Standby,
            4 => Self::Terminated,
            5 => Self::Waiting,
            6 => Self::Unknown,
            _ => return None,
        })
    }
}

/// Exact 0xAB0-byte X_KTHREAD image. All multi-byte fields use guest big-endian
/// byte order; opaque scheduler/APC/VMX/FPU regions survive decode/encode.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuestKThread {
    bytes: [u8; GUEST_KTHREAD_SIZE],
}

impl Default for GuestKThread {
    fn default() -> Self {
        Self {
            bytes: [0; GUEST_KTHREAD_SIZE],
        }
    }
}

impl GuestKThread {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_KTHREAD_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_KTHREAD_SIZE,
                actual: bytes.len(),
            });
        }
        let mut value = Self::default();
        value.bytes.copy_from_slice(&bytes[..GUEST_KTHREAD_SIZE]);
        Ok(value)
    }

    pub fn encode(&self) -> [u8; GUEST_KTHREAD_SIZE] {
        self.bytes
    }

    pub fn dispatcher_header(&self) -> Result<GuestDispatcherHeader, KernelAbiError> {
        GuestDispatcherHeader::decode(&self.bytes[..GUEST_DISPATCH_HEADER_SIZE])
    }

    pub fn set_dispatcher_header(&mut self, header: GuestDispatcherHeader) {
        self.bytes[..GUEST_DISPATCH_HEADER_SIZE].copy_from_slice(&header.encode());
    }

    pub fn read_u32(&self, offset: usize) -> u32 {
        u32::from_be_bytes(
            self.bytes[offset..offset + 4]
                .try_into()
                .expect("validated KTHREAD field offset"),
        )
    }

    pub fn write_u32(&mut self, offset: usize, value: u32) {
        self.bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    pub fn stack_base(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_STACK_BASE_OFFSET)
    }

    pub fn set_stack_base(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_STACK_BASE_OFFSET, value);
    }

    pub fn stack_limit(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_STACK_LIMIT_OFFSET)
    }

    pub fn set_stack_limit(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_STACK_LIMIT_OFFSET, value);
    }

    pub fn stack_kernel(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_STACK_KERNEL_OFFSET)
    }

    pub fn set_stack_kernel(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_STACK_KERNEL_OFFSET, value);
    }

    pub fn tls_address(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_TLS_ADDRESS_OFFSET)
    }

    pub fn set_tls_address(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_TLS_ADDRESS_OFFSET, value);
    }

    /// The process the thread belongs to: a title's, at `address`.
    pub fn set_title_process(&mut self, address: u32) {
        const TITLE: u8 = 1;
        self.bytes[0x72] = TITLE;
        self.bytes[0x73] = TITLE;
        self.write_u32(0x84, address);
    }

    pub fn thread_state(&self) -> Option<GuestKThreadState> {
        GuestKThreadState::from_raw(self.bytes[GUEST_KTHREAD_STATE_OFFSET])
    }

    pub fn set_thread_state(&mut self, value: GuestKThreadState) {
        self.bytes[GUEST_KTHREAD_STATE_OFFSET] = value as u8;
    }

    pub fn priority(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_PRIORITY_OFFSET]
    }

    pub fn set_priority(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_PRIORITY_OFFSET] = value;
    }

    pub fn apc_disable_count(&self) -> i32 {
        self.read_u32(GUEST_KTHREAD_APC_DISABLE_COUNT_OFFSET) as i32
    }

    pub fn set_apc_disable_count(&mut self, value: i32) {
        self.write_u32(GUEST_KTHREAD_APC_DISABLE_COUNT_OFFSET, value as u32);
    }

    pub fn base_priority(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_BASE_PRIORITY_OFFSET]
    }

    pub fn set_base_priority(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_BASE_PRIORITY_OFFSET] = value;
    }

    pub fn base_priority_copy(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_BASE_PRIORITY_COPY_OFFSET]
    }

    pub fn set_base_priority_copy(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_BASE_PRIORITY_COPY_OFFSET] = value;
    }

    pub fn priority_decrement(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_PRIORITY_DECREMENT_OFFSET]
    }

    pub fn set_priority_decrement(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_PRIORITY_DECREMENT_OFFSET] = value;
    }

    pub fn boost_disabled(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_BOOST_DISABLED_OFFSET]
    }

    pub fn set_boost_disabled(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_BOOST_DISABLED_OFFSET] = value;
    }

    pub fn max_dynamic_priority(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_MAX_DYNAMIC_PRIORITY_OFFSET]
    }

    pub fn set_max_dynamic_priority(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_MAX_DYNAMIC_PRIORITY_OFFSET] = value;
    }

    pub fn alerted(&self, processor_mode: usize) -> Option<bool> {
        (processor_mode < 2).then(|| self.bytes[GUEST_KTHREAD_ALERTED_OFFSET + processor_mode] != 0)
    }

    pub fn set_alerted(&mut self, processor_mode: usize, value: bool) -> bool {
        if processor_mode >= 2 {
            return false;
        }
        self.bytes[GUEST_KTHREAD_ALERTED_OFFSET + processor_mode] = u8::from(value);
        true
    }

    pub fn alertable(&self) -> bool {
        self.bytes[GUEST_KTHREAD_ALERTABLE_OFFSET] != 0
    }

    pub fn set_alertable(&mut self, value: bool) {
        self.bytes[GUEST_KTHREAD_ALERTABLE_OFFSET] = u8::from(value);
    }

    pub fn executing_kernel_apc(&self) -> bool {
        self.bytes[GUEST_KTHREAD_EXECUTING_KERNEL_APC_OFFSET] != 0
    }

    pub fn set_executing_kernel_apc(&mut self, value: bool) {
        self.bytes[GUEST_KTHREAD_EXECUTING_KERNEL_APC_OFFSET] = u8::from(value);
    }

    pub fn deferred_apc_software_interrupt_state(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_DEFERRED_APC_SOFTWARE_INTERRUPT_STATE_OFFSET]
    }

    pub fn set_deferred_apc_software_interrupt_state(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_DEFERRED_APC_SOFTWARE_INTERRUPT_STATE_OFFSET] = value;
    }

    pub fn user_apc_pending(&self) -> bool {
        self.bytes[GUEST_KTHREAD_USER_APC_PENDING_OFFSET] != 0
    }

    pub fn set_user_apc_pending(&mut self, value: bool) {
        self.bytes[GUEST_KTHREAD_USER_APC_PENDING_OFFSET] = u8::from(value);
    }

    pub fn may_queue_apcs(&self) -> bool {
        self.bytes[GUEST_KTHREAD_MAY_QUEUE_APCS_OFFSET] != 0
    }

    pub fn set_may_queue_apcs(&mut self, value: bool) {
        self.bytes[GUEST_KTHREAD_MAY_QUEUE_APCS_OFFSET] = u8::from(value);
    }

    pub fn wait_result(&self) -> i32 {
        self.read_u32(GUEST_KTHREAD_WAIT_RESULT_OFFSET) as i32
    }

    pub fn set_wait_result(&mut self, value: i32) {
        self.write_u32(GUEST_KTHREAD_WAIT_RESULT_OFFSET, value as u32);
    }

    pub fn wait_irql(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_WAIT_IRQL_OFFSET]
    }

    pub fn set_wait_irql(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_WAIT_IRQL_OFFSET] = value;
    }

    pub fn processor_mode(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_PROCESSOR_MODE_OFFSET]
    }

    pub fn set_processor_mode(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_PROCESSOR_MODE_OFFSET] = value;
    }

    pub fn wait_next(&self) -> bool {
        self.bytes[GUEST_KTHREAD_WAIT_NEXT_OFFSET] != 0
    }

    pub fn set_wait_next(&mut self, value: bool) {
        self.bytes[GUEST_KTHREAD_WAIT_NEXT_OFFSET] = u8::from(value);
    }

    pub fn wait_reason(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_WAIT_REASON_OFFSET]
    }

    pub fn set_wait_reason(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_WAIT_REASON_OFFSET] = value;
    }

    pub fn wait_blocks(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_WAIT_BLOCKS_OFFSET)
    }

    pub fn set_wait_blocks(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_WAIT_BLOCKS_OFFSET, value);
    }

    pub fn quantum(&self) -> i32 {
        self.read_u32(GUEST_KTHREAD_QUANTUM_OFFSET) as i32
    }

    pub fn set_quantum(&mut self, value: i32) {
        self.write_u32(GUEST_KTHREAD_QUANTUM_OFFSET, value as u32);
    }

    pub fn was_preempted(&self) -> bool {
        self.bytes[GUEST_KTHREAD_WAS_PREEMPTED_OFFSET] != 0
    }

    pub fn set_was_preempted(&mut self, value: bool) {
        self.bytes[GUEST_KTHREAD_WAS_PREEMPTED_OFFSET] = u8::from(value);
    }

    pub fn terminated(&self) -> bool {
        self.bytes[GUEST_KTHREAD_TERMINATED_OFFSET] != 0
    }

    pub fn set_terminated(&mut self, value: bool) {
        self.bytes[GUEST_KTHREAD_TERMINATED_OFFSET] = u8::from(value);
    }

    pub fn current_cpu(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_CURRENT_CPU_OFFSET]
    }

    pub fn set_current_cpu(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_CURRENT_CPU_OFFSET] = value;
    }

    pub fn prcb_pointer(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_PRCB_POINTER_OFFSET)
    }

    pub fn set_prcb_pointer(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_PRCB_POINTER_OFFSET, value);
    }

    pub fn prcb_pointer_copy(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_PRCB_POINTER_COPY_OFFSET)
    }

    pub fn set_prcb_pointer_copy(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_PRCB_POINTER_COPY_OFFSET, value);
    }

    pub fn suspend_count(&self) -> u8 {
        self.bytes[GUEST_KTHREAD_SUSPEND_COUNT_OFFSET]
    }

    pub fn set_suspend_count(&mut self, value: u8) {
        self.bytes[GUEST_KTHREAD_SUSPEND_COUNT_OFFSET] = value;
    }

    pub fn process(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_PROCESS_OFFSET)
    }

    pub fn set_process(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_PROCESS_OFFSET, value);
    }

    pub fn exit_status(&self) -> i32 {
        self.read_u32(GUEST_KTHREAD_EXIT_STATUS_OFFSET) as i32
    }

    pub fn set_exit_status(&mut self, value: i32) {
        self.write_u32(GUEST_KTHREAD_EXIT_STATUS_OFFSET, value as u32);
    }

    pub fn thread_id(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_THREAD_ID_OFFSET)
    }

    pub fn set_thread_id(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_THREAD_ID_OFFSET, value);
    }

    pub fn start_address(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_START_ADDRESS_OFFSET)
    }

    pub fn set_start_address(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_START_ADDRESS_OFFSET, value);
    }

    pub fn last_error(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_LAST_ERROR_OFFSET)
    }

    pub fn set_last_error(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_LAST_ERROR_OFFSET, value);
    }

    pub fn creation_flags(&self) -> u32 {
        self.read_u32(GUEST_KTHREAD_CREATION_FLAGS_OFFSET)
    }

    pub fn set_creation_flags(&mut self, value: u32) {
        self.write_u32(GUEST_KTHREAD_CREATION_FLAGS_OFFSET, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_layout_matches_xenia_canary_xthread_reference_offsets() {
        // Reference: src/xenia/kernel/xthread.h (XAPC and X_KPRCB).
        assert_eq!(GUEST_APC_SIZE, 0x28);
        assert_eq!(GUEST_DPC_SIZE, 0x1C);
        assert_eq!(GUEST_KPRCB_CURRENT_THREAD_OFFSET, 0x00);
        assert_eq!(GUEST_KPRCB_PROCESSOR_MASK_OFFSET, 0x10);
        assert_eq!(GUEST_KPRCB_DPC_ACTIVE_OFFSET, 0x50);
        assert_eq!(GUEST_KPRCB_THREAD_EXIT_DPC_OFFSET, 0x168);
        assert_eq!(GUEST_KPRCB_TERMINATING_THREADS_LIST_OFFSET, 0x184);
        assert_eq!(GUEST_KPRCB_SWITCH_THREAD_PROCESSOR_DPC_OFFSET, 0x18C);
        assert_eq!(GUEST_KPRCB_SIZE, 0x1A8);
    }

    #[test]
    fn dispatcher_header_round_trips_guest_big_endian_fields() {
        let header = GuestDispatcherHeader {
            object_type: GuestObjectType::EventNotification as u8,
            flags: 0xA5,
            size_or_hand: 0x10,
            inserted_or_debug_active: 0x01,
            signal_state: -2,
            wait_list_forward: 0x8200_1234,
            wait_list_backward: 0x8300_5678,
        };
        let bytes = header.encode();
        assert_eq!(&bytes[4..8], &(-2i32).to_be_bytes());
        assert_eq!(&bytes[8..12], &0x8200_1234u32.to_be_bytes());
        assert_eq!(GuestDispatcherHeader::decode(&bytes), Ok(header));
        assert_eq!(
            header.known_object_type(),
            Some(GuestObjectType::EventNotification)
        );
    }

    #[test]
    fn object_header_round_trips_signed_and_unsigned_fields() {
        let header = GuestObjectHeader {
            pointer_count: -1,
            handle_count: 3,
            object_type_pointer: 0x8200_ABCD,
            flags: -2,
            hash_index: -7,
            padding: 0x5A,
        };
        let bytes = header.encode();
        assert_eq!(&bytes[0..4], &(-1i32).to_be_bytes());
        assert_eq!(GuestObjectHeader::decode(&bytes), Ok(header));
    }

    #[test]
    fn abi_decoders_reject_short_guest_buffers() {
        assert_eq!(
            GuestDispatcherHeader::decode(&[0; 15]),
            Err(KernelAbiError::BufferTooSmall {
                expected: 16,
                actual: 15
            })
        );
        assert_eq!(
            GuestObjectHeader::decode(&[0; 8]),
            Err(KernelAbiError::BufferTooSmall {
                expected: 16,
                actual: 8
            })
        );
    }

    #[test]
    fn dispatcher_header_preserves_unknown_type_values() {
        let header = GuestDispatcherHeader {
            object_type: 0xFE,
            ..GuestDispatcherHeader::default()
        };
        assert_eq!(header.known_object_type(), None);
        assert_eq!(GuestDispatcherHeader::decode(&header.encode()), Ok(header));
    }
    #[test]
    fn kthread_layout_uses_xenon_offsets_and_big_endian_fields() {
        let mut thread = GuestKThread::default();
        thread.set_dispatcher_header(GuestDispatcherHeader {
            object_type: GuestObjectType::Thread as u8,
            signal_state: 0,
            ..GuestDispatcherHeader::default()
        });
        thread.set_stack_base(0x8123_4000);
        thread.set_stack_limit(0x8123_0000);
        thread.set_stack_kernel(0x8122_F000);
        thread.set_tls_address(0x8200_1000);
        thread.set_thread_state(GuestKThreadState::Running);
        thread.set_priority(0x2A);
        thread.set_process(0x8200_2000);
        thread.set_exit_status(0xC000_0001u32 as i32);
        thread.set_thread_id(0x1234_5678);
        thread.set_start_address(0x8200_ABCD);
        thread.set_last_error(5);
        thread.set_creation_flags(1);
        thread.set_current_cpu(5);
        assert!(thread.set_alerted(0, true));
        assert!(thread.set_alerted(1, false));
        thread.set_alertable(true);
        thread.set_executing_kernel_apc(true);
        thread.set_deferred_apc_software_interrupt_state(1);
        thread.set_user_apc_pending(true);
        thread.set_may_queue_apcs(true);
        thread.set_wait_result(0xC000_0001u32 as i32);
        thread.set_wait_irql(2);
        thread.set_processor_mode(1);
        thread.set_wait_next(true);
        thread.set_wait_reason(5);
        thread.set_wait_blocks(0x8123_9000);
        thread.set_quantum(-6);
        thread.set_was_preempted(true);
        thread.set_terminated(false);
        thread.set_prcb_pointer(0x8123_4000);
        thread.set_prcb_pointer_copy(0x8123_8000);

        let bytes = thread.encode();
        assert_eq!(bytes.len(), 0xAB0);
        assert_eq!(&bytes[0x5C..0x60], &0x8123_4000u32.to_be_bytes());
        assert_eq!(&bytes[0x14C..0x150], &0x1234_5678u32.to_be_bytes());
        assert_eq!(bytes[GUEST_KTHREAD_CURRENT_CPU_OFFSET], 5);
        assert_eq!(bytes[GUEST_KTHREAD_ALERTED_OFFSET], 1);
        assert_eq!(bytes[GUEST_KTHREAD_ALERTABLE_OFFSET], 1);
        assert_eq!(
            &bytes[GUEST_KTHREAD_WAIT_RESULT_OFFSET..GUEST_KTHREAD_WAIT_RESULT_OFFSET + 4],
            &0xC000_0001u32.to_be_bytes()
        );
        assert_eq!(bytes[GUEST_KTHREAD_WAIT_IRQL_OFFSET], 2);
        assert_eq!(bytes[GUEST_KTHREAD_PROCESSOR_MODE_OFFSET], 1);
        assert_eq!(bytes[GUEST_KTHREAD_WAIT_NEXT_OFFSET], 1);
        assert_eq!(bytes[GUEST_KTHREAD_WAIT_REASON_OFFSET], 5);
        assert_eq!(
            &bytes[GUEST_KTHREAD_WAIT_BLOCKS_OFFSET..GUEST_KTHREAD_WAIT_BLOCKS_OFFSET + 4],
            &0x8123_9000u32.to_be_bytes()
        );
        assert_eq!(
            &bytes[GUEST_KTHREAD_QUANTUM_OFFSET..GUEST_KTHREAD_QUANTUM_OFFSET + 4],
            &(-6i32).to_be_bytes()
        );
        assert_eq!(bytes[GUEST_KTHREAD_WAS_PREEMPTED_OFFSET], 1);
        assert_eq!(bytes[GUEST_KTHREAD_TERMINATED_OFFSET], 0);
        assert_eq!(
            &bytes[GUEST_KTHREAD_PRCB_POINTER_OFFSET..GUEST_KTHREAD_PRCB_POINTER_OFFSET + 4],
            &0x8123_4000u32.to_be_bytes()
        );
        assert_eq!(
            &bytes[GUEST_KTHREAD_PRCB_POINTER_COPY_OFFSET
                ..GUEST_KTHREAD_PRCB_POINTER_COPY_OFFSET + 4],
            &0x8123_8000u32.to_be_bytes()
        );
        let decoded_thread = GuestKThread::decode(&bytes).unwrap();
        assert_eq!(decoded_thread.current_cpu(), 5);
        assert_eq!(decoded_thread.alerted(0), Some(true));
        assert_eq!(decoded_thread.alerted(1), Some(false));
        assert!(decoded_thread.alertable());
        assert!(decoded_thread.executing_kernel_apc());
        assert_eq!(decoded_thread.deferred_apc_software_interrupt_state(), 1);
        assert!(decoded_thread.user_apc_pending());
        assert!(decoded_thread.may_queue_apcs());
        assert_eq!(decoded_thread.wait_result(), 0xC000_0001u32 as i32);
        assert_eq!(decoded_thread.wait_irql(), 2);
        assert_eq!(decoded_thread.processor_mode(), 1);
        assert!(decoded_thread.wait_next());
        assert_eq!(decoded_thread.wait_reason(), 5);
        assert_eq!(decoded_thread.wait_blocks(), 0x8123_9000);
        assert_eq!(decoded_thread.quantum(), -6);
        assert!(decoded_thread.was_preempted());
        assert!(!decoded_thread.terminated());
        assert_eq!(decoded_thread.prcb_pointer(), 0x8123_4000);
        assert_eq!(decoded_thread.prcb_pointer_copy(), 0x8123_8000);
        assert_eq!(GuestKThread::decode(&bytes).unwrap(), thread);
        assert_eq!(thread.thread_state(), Some(GuestKThreadState::Running));
        assert_eq!(thread.exit_status(), 0xC000_0001u32 as i32);
        assert_eq!(
            thread.dispatcher_header().unwrap().known_object_type(),
            Some(GuestObjectType::Thread)
        );
    }

    #[test]
    fn kthread_round_trip_preserves_opaque_vmx_and_fpu_contexts() {
        let mut bytes = vec![0u8; GUEST_KTHREAD_SIZE];
        bytes[GUEST_KTHREAD_VSCR_OFFSET..GUEST_KTHREAD_VMX_CONTEXT_OFFSET]
            .copy_from_slice(&[0xA5; 16]);
        bytes[GUEST_KTHREAD_VMX_CONTEXT_OFFSET..GUEST_KTHREAD_FPSCR_OFFSET].copy_from_slice(
            &[0x5A; GUEST_KTHREAD_FPSCR_OFFSET - GUEST_KTHREAD_VMX_CONTEXT_OFFSET],
        );
        bytes[GUEST_KTHREAD_FPSCR_OFFSET..GUEST_KTHREAD_FPU_CONTEXT_OFFSET]
            .copy_from_slice(&[0x3C; 8]);
        bytes[GUEST_KTHREAD_FPU_CONTEXT_OFFSET..0xA88]
            .copy_from_slice(&[0xC3; 0xA88 - GUEST_KTHREAD_FPU_CONTEXT_OFFSET]);

        let decoded = GuestKThread::decode(&bytes).unwrap();
        assert_eq!(decoded.encode().as_slice(), bytes.as_slice());
    }

    #[test]
    fn kthread_decoder_rejects_truncated_guest_memory() {
        assert_eq!(
            GuestKThread::decode(&[0; GUEST_KTHREAD_SIZE - 1]),
            Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_KTHREAD_SIZE,
                actual: GUEST_KTHREAD_SIZE - 1,
            })
        );
    }

    #[test]
    fn kthread_state_values_match_xenon_guest_abi_not_host_enum_order() {
        assert_eq!(GuestKThreadState::Terminated as u8, 4);
        assert_eq!(GuestKThreadState::Waiting as u8, 5);
        assert_eq!(
            GuestKThreadState::from_raw(3),
            Some(GuestKThreadState::Standby)
        );
        assert_eq!(GuestKThreadState::from_raw(7), None);
    }
    #[test]
    fn kwait_block_round_trips_all_guest_fields_in_big_endian_order() {
        let wait_block = GuestKWaitBlock {
            wait_list_entry: GuestListEntry {
                forward: 0x8200_1000,
                backward: 0x8200_2000,
            },
            thread: 0x8200_3000,
            object: 0x8200_4000,
            next_wait_block: 0x8200_5000,
            wait_result_xstatus: 0x1234,
            wait_type: GuestWaitType::WaitAny as u16,
        };
        let bytes = wait_block.encode();
        assert_eq!(bytes.len(), GUEST_KWAIT_BLOCK_SIZE);
        assert_eq!(&bytes[0..4], &0x8200_1000u32.to_be_bytes());
        assert_eq!(&bytes[20..22], &0x1234u16.to_be_bytes());
        assert_eq!(GuestKWaitBlock::decode(&bytes), Ok(wait_block));
        assert_eq!(wait_block.known_wait_type(), Some(GuestWaitType::WaitAny));
    }

    #[test]
    fn kwait_block_preserves_unknown_wait_type_values() {
        let wait_block = GuestKWaitBlock {
            wait_type: 0xBEEF,
            ..GuestKWaitBlock::default()
        };
        let decoded = GuestKWaitBlock::decode(&wait_block.encode()).unwrap();
        assert_eq!(decoded.wait_type, 0xBEEF);
        assert_eq!(decoded.known_wait_type(), None);
    }

    #[test]
    fn kwait_block_and_list_entry_reject_truncated_buffers() {
        assert_eq!(
            GuestKWaitBlock::decode(&[0; GUEST_KWAIT_BLOCK_SIZE - 1]),
            Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_KWAIT_BLOCK_SIZE,
                actual: GUEST_KWAIT_BLOCK_SIZE - 1,
            })
        );
        assert_eq!(
            GuestListEntry::decode(&[0; GUEST_LIST_ENTRY_SIZE - 1]),
            Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_LIST_ENTRY_SIZE,
                actual: GUEST_LIST_ENTRY_SIZE - 1,
            })
        );
    }
}

#[cfg(test)]
mod apc_kpcr_abi_tests {
    use super::{
        GUEST_APC_SIZE, GUEST_KPCR_SIZE, GUEST_KPRCB_SIZE, GuestApc, GuestDpc, GuestKpcr,
        GuestKprcb, GuestListEntry,
    };

    #[test]
    fn guest_apc_round_trips_big_endian_fields() {
        let apc = GuestApc {
            object_type: 0x0012,
            processor_mode: 1,
            enqueued: 1,
            thread: 0x1020_3040,
            list_entry: GuestListEntry {
                forward: 0x1122_3344,
                backward: 0x5566_7788,
            },
            kernel_routine: 0xAABB_CCDD,
            rundown_routine: 0x0102_0304,
            normal_routine: 0x1020_3040,
            normal_context: 0x5060_7080,
            argument1: 0x90A0_B0C0,
            argument2: 0xD0E0_F000,
        };
        let encoded = apc.encode();
        assert_eq!(encoded.len(), GUEST_APC_SIZE);
        assert_eq!(&encoded[0..2], &[0x00, 0x12]);
        assert_eq!(&encoded[4..8], &[0x10, 0x20, 0x30, 0x40]);
        assert_eq!(GuestApc::decode(&encoded), Ok(apc));
    }

    #[test]
    fn guest_kprcb_round_trips_scheduler_and_ipi_fields() {
        let mut bytes = [0xA5; GUEST_KPRCB_SIZE];
        bytes[0x40] = 0x3C;
        let mut prcb = GuestKprcb::decode(&bytes).unwrap();
        prcb.set_current_thread(0x8123_4000);
        prcb.set_next_thread(0x8123_5000);
        prcb.set_idle_thread(0x8123_6000);
        prcb.set_current_cpu(5);
        prcb.set_processor_mask(1 << 5);
        prcb.set_dpc_clock(0x1122_3344);
        prcb.set_interrupt_clock(0x5566_7788);
        assert!(prcb.set_ipi_argument(0, 0x1020_3040));
        assert!(prcb.set_ipi_argument(1, 0x5060_7080));
        assert!(prcb.set_ipi_argument(2, 0x90A0_B0C0));
        assert!(!prcb.set_ipi_argument(3, 0xDEAD_BEEF));
        assert_eq!(prcb.ipi_argument(3), None);
        prcb.set_targeted_ipi_cpus_mask(0x3F);
        prcb.set_ipi_function(0x8200_1000);
        prcb.set_ipi_initiator_prcb(0x8123_7000);
        prcb.set_dpc_lock(0x1111_2222);
        prcb.set_queued_dpcs_list_head(GuestListEntry {
            forward: 0x8123_9000,
            backward: 0x8123_A000,
        });
        prcb.set_dpc_active(1);
        prcb.set_spin_lock(0x3333_4444);
        prcb.set_enqueued_threads_list(0x8123_B000);
        prcb.set_ready_thread_mask(0xA5A5_5A5A);
        prcb.set_unknown_mask(0x5A5A_A5A5);
        prcb.set_terminating_threads_list(GuestListEntry {
            forward: 0x8123_C000,
            backward: 0x8123_D000,
        });
        let thread_exit_dpc = GuestDpc {
            object_type: 19,
            selected_cpu_number: 1,
            desired_cpu_number: 2,
            list_entry: GuestListEntry {
                forward: 0x8123_E000,
                backward: 0x8123_F000,
            },
            routine: 0x8200_2000,
            context: 0x8200_3000,
            argument1: 0x8200_4000,
            argument2: 0x8200_5000,
        };
        prcb.set_thread_exit_dpc(thread_exit_dpc);
        let switch_dpc = GuestDpc {
            routine: 0x8200_6000,
            ..thread_exit_dpc
        };
        prcb.set_switch_thread_processor_dpc(switch_dpc);
        prcb.set_running_idle_thread(0x8123_8000);

        let encoded = prcb.encode();
        assert_eq!(encoded.len(), 0x1A8);
        assert_eq!(&encoded[0..4], &0x8123_4000u32.to_be_bytes());
        assert_eq!(encoded[0x0C], 5);
        assert_eq!(&encoded[0x10..0x14], &(1u32 << 5).to_be_bytes());
        assert_eq!(encoded[0x40], 0x3C);
        let decoded = GuestKprcb::decode(&encoded).unwrap();
        assert_eq!(decoded.current_thread(), 0x8123_4000);
        assert_eq!(decoded.next_thread(), 0x8123_5000);
        assert_eq!(decoded.idle_thread(), 0x8123_6000);
        assert_eq!(decoded.current_cpu(), 5);
        assert_eq!(decoded.processor_mask(), 1 << 5);
        assert_eq!(decoded.dpc_clock(), 0x1122_3344);
        assert_eq!(decoded.interrupt_clock(), 0x5566_7788);
        assert_eq!(decoded.ipi_argument(0), Some(0x1020_3040));
        assert_eq!(decoded.ipi_argument(1), Some(0x5060_7080));
        assert_eq!(decoded.ipi_argument(2), Some(0x90A0_B0C0));
        assert_eq!(decoded.targeted_ipi_cpus_mask(), 0x3F);
        assert_eq!(decoded.ipi_function(), 0x8200_1000);
        assert_eq!(decoded.ipi_initiator_prcb(), 0x8123_7000);
        assert_eq!(decoded.dpc_lock(), 0x1111_2222);
        assert_eq!(
            decoded.queued_dpcs_list_head().unwrap(),
            GuestListEntry {
                forward: 0x8123_9000,
                backward: 0x8123_A000,
            }
        );
        assert_eq!(decoded.dpc_active(), 1);
        assert_eq!(decoded.spin_lock(), 0x3333_4444);
        assert_eq!(decoded.enqueued_threads_list(), 0x8123_B000);
        assert_eq!(decoded.unknown_mask(), 0x5A5A_A5A5);
        assert_eq!(
            decoded.terminating_threads_list().unwrap(),
            GuestListEntry {
                forward: 0x8123_C000,
                backward: 0x8123_D000,
            }
        );
        assert_eq!(decoded.thread_exit_dpc().unwrap(), thread_exit_dpc);
        assert_eq!(decoded.switch_thread_processor_dpc().unwrap(), switch_dpc);
        assert_eq!(decoded.running_idle_thread(), 0x8123_8000);
        assert_eq!(decoded.ready_thread_mask(), 0xA5A5_5A5A);
    }

    #[test]
    fn guest_kpcr_updates_known_fields_and_preserves_unknown_bytes() {
        let mut bytes = [0xA5; GUEST_KPCR_SIZE];
        bytes[0x40] = 0x3C;
        let mut kpcr = GuestKpcr::decode(&bytes).unwrap();
        kpcr.set_tls_pointer(0x1020_3040);
        kpcr.set_pcr_pointer(0x5060_7080_90A0_B0C0);
        kpcr.set_stack_base(0x9000_0000);
        kpcr.set_stack_end(0x8FFF_0000);
        kpcr.set_current_thread(0x1234_5678);
        kpcr.set_current_cpu(5);
        kpcr.set_current_irql(2);
        kpcr.set_apc_software_interrupt_state(1);
        kpcr.set_prcb_pointer(0x8123_4000);
        kpcr.set_dpc_active(1);
        let decoded = GuestKpcr::decode(&kpcr.encode()).unwrap();
        assert_eq!(decoded.tls_pointer(), 0x1020_3040);
        assert_eq!(decoded.pcr_pointer(), 0x5060_7080_90A0_B0C0);
        assert_eq!(decoded.stack_base(), 0x9000_0000);
        assert_eq!(decoded.stack_end(), 0x8FFF_0000);
        assert_eq!(decoded.current_thread(), 0x1234_5678);
        assert_eq!(decoded.current_cpu(), 5);
        assert_eq!(decoded.current_irql(), 2);
        assert_eq!(decoded.apc_software_interrupt_state(), 1);
        assert_eq!(decoded.prcb_pointer(), 0x8123_4000);
        assert_eq!(decoded.dpc_active(), 1);
        let embedded_prcb = decoded.prcb_data().unwrap();
        assert_eq!(embedded_prcb.current_thread(), 0x1234_5678);
        assert_eq!(embedded_prcb.current_cpu(), 5);
        assert_eq!(decoded.encode()[0x40], 0x3C);
    }
}
#[cfg(test)]
mod dpc_abi_tests {
    use super::{GUEST_DPC_SIZE, GuestDpc, GuestListEntry};

    #[test]
    fn guest_dpc_round_trips_big_endian_fields_and_cpu_selection() {
        let dpc = GuestDpc {
            object_type: 0x0013,
            selected_cpu_number: 2,
            desired_cpu_number: 4,
            list_entry: GuestListEntry {
                forward: 0x8123_0000,
                backward: 0x8123_0000,
            },
            routine: 0x8200_1000,
            context: 0x8200_2000,
            argument1: 0x1122_3344,
            argument2: 0x5566_7788,
        };
        let bytes = dpc.encode();
        assert_eq!(bytes.len(), GUEST_DPC_SIZE);
        assert_eq!(&bytes[0..4], &[0x00, 0x13, 0x02, 0x04]);
        assert_eq!(GuestDpc::decode(&bytes), Ok(dpc));
    }
}

#[cfg(test)]
mod kernel_object_abi_tests {
    use super::{
        GUEST_KMUTANT_SIZE, GUEST_KSEMAPHORE_SIZE, GUEST_KTIMER_SIZE, GuestDispatcherHeader,
        GuestKMutant, GuestKSemaphore, GuestKTimer, GuestListEntry, GuestObjectType,
    };

    fn thread_dispatcher_header() -> GuestDispatcherHeader {
        GuestDispatcherHeader {
            object_type: GuestObjectType::Thread as u8,
            signal_state: 1,
            ..GuestDispatcherHeader::default()
        }
    }

    #[test]
    fn guest_semaphore_round_trips_header_and_limit() {
        let mut semaphore = GuestKSemaphore::default();
        semaphore.set_dispatcher_header(thread_dispatcher_header());
        semaphore.set_limit(0x1234_5678);
        let encoded = semaphore.encode();
        assert_eq!(encoded.len(), GUEST_KSEMAPHORE_SIZE);
        assert_eq!(&encoded[0x10..0x14], &0x1234_5678u32.to_be_bytes());
        let decoded = GuestKSemaphore::decode(&encoded).unwrap();
        assert_eq!(decoded.limit(), 0x1234_5678);
        assert_eq!(
            decoded.dispatcher_header().unwrap(),
            thread_dispatcher_header()
        );
    }

    #[test]
    fn guest_mutant_round_trips_owner_abandoned_and_list_state() {
        let mut bytes = [0xA5; GUEST_KMUTANT_SIZE];
        let mut mutant = GuestKMutant::decode(&bytes).unwrap();
        mutant.set_dispatcher_header(thread_dispatcher_header());
        mutant.set_list_entry(GuestListEntry {
            forward: 0x8123_4000,
            backward: 0x8123_5000,
        });
        mutant.set_owner(0x8200_1000);
        mutant.set_abandoned(true);
        bytes = mutant.encode();
        assert_eq!(bytes.len(), GUEST_KMUTANT_SIZE);
        assert_eq!(&bytes[0x18..0x1C], &0x8200_1000u32.to_be_bytes());
        assert_eq!(bytes[0x1C], 1);
        let decoded = GuestKMutant::decode(&bytes).unwrap();
        assert_eq!(decoded.owner(), 0x8200_1000);
        assert!(decoded.abandoned());
        assert_eq!(
            decoded.list_entry().unwrap(),
            GuestListEntry {
                forward: 0x8123_4000,
                backward: 0x8123_5000,
            }
        );
        assert_eq!(bytes[0x1D..0x20], [0xA5; 3]);
    }

    #[test]
    fn guest_timer_round_trips_due_time_list_dpc_and_period() {
        let mut timer = GuestKTimer::default();
        timer.set_dispatcher_header(thread_dispatcher_header());
        timer.set_due_time(0x1122_3344_5566_7788);
        timer.set_table_bucket_entry(GuestListEntry {
            forward: 0x8123_4000,
            backward: 0x8123_5000,
        });
        timer.set_dpc(0x8200_1000);
        timer.set_period(250);
        let encoded = timer.encode();
        assert_eq!(encoded.len(), GUEST_KTIMER_SIZE);
        assert_eq!(
            &encoded[0x10..0x18],
            &0x1122_3344_5566_7788u64.to_be_bytes()
        );
        assert_eq!(&encoded[0x20..0x24], &0x8200_1000u32.to_be_bytes());
        assert_eq!(&encoded[0x24..0x28], &250u32.to_be_bytes());
        let decoded = GuestKTimer::decode(&encoded).unwrap();
        assert_eq!(decoded.due_time(), 0x1122_3344_5566_7788);
        assert_eq!(
            decoded.table_bucket_entry().unwrap(),
            GuestListEntry {
                forward: 0x8123_4000,
                backward: 0x8123_5000,
            }
        );
        assert_eq!(decoded.dpc(), 0x8200_1000);
        assert_eq!(decoded.period(), 250);
    }
}
