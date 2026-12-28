//! New Rust implementation track for Xenia Canary.
//! This crate starts with small, testable primitives; it does not yet emulate games.

pub mod address_space;
pub mod apu;
#[cfg(target_os = "linux")]
pub mod audio_output;
pub mod cpu;
pub mod fast_hash;
mod file_reads;
pub mod gpu;
pub mod gpu_framebuffer;
pub mod guest_arena;
pub mod guest_printf;
mod host_clock;
pub mod imports;
pub mod input;
pub mod jit;
pub mod kernel;
pub mod kernel_abi;
pub mod kernel_exports;
pub mod layout;
pub mod loader;
pub mod lzx;
pub mod memory;
pub mod pe;
pub mod physical_memory;
pub mod security;
pub mod stall;
pub mod stfs;
pub mod vfs;
pub mod xex;
pub mod xex_crypto;
pub mod xiso;
pub mod xma;

pub use address_space::{AddressSpaceError, GuestAddressSpace, MemoryPermissions};
pub use cpu::{
    PPC_ALIGNMENT_VECTOR, PPC_ALTIVEC_UNAVAILABLE_VECTOR, PPC_DATA_SEGMENT_VECTOR,
    PPC_DATA_STORAGE_VECTOR, PPC_DECREMENTER_VECTOR, PPC_DSISR_STORE,
    PPC_EXTERNAL_INTERRUPT_VECTOR, PPC_FP_UNAVAILABLE_VECTOR, PPC_HYPERVISOR_DECREMENTER_VECTOR,
    PPC_INSTRUCTION_ADDRESS_BREAKPOINT_VECTOR, PPC_INSTRUCTION_SEGMENT_VECTOR,
    PPC_INSTRUCTION_STORAGE_VECTOR, PPC_MACHINE_CHECK_VECTOR, PPC_MAINTENANCE_VECTOR, PPC_MSR_BE,
    PPC_MSR_EE, PPC_MSR_FE0, PPC_MSR_FE1, PPC_MSR_FP, PPC_MSR_HV, PPC_MSR_ME, PPC_MSR_PR,
    PPC_MSR_SE, PPC_MSR_SF, PPC_MSR_VP, PPC_PERFORMANCE_MONITOR_VECTOR,
    PPC_PROGRAM_EXCEPTION_VECTOR, PPC_SPR_DECREMENTER, PPC_SPR_HYPERVISOR_DECREMENTER,
    PPC_SPR_HYPERVISOR_SRR0, PPC_SPR_HYPERVISOR_SRR1, PPC_SRR1_FP_ENABLED_EXCEPTION,
    PPC_SRR1_IMPRECISE, PPC_SYSTEM_CALL_VECTOR, PPC_SYSTEM_RESET_VECTOR, PPC_THERMAL_VECTOR,
    PPC_TRACE_VECTOR, PPC_VECTOR_ASSIST_VECTOR, PPC_VPU_ASSIST_VECTOR, PPC_VPU_UNAVAILABLE_VECTOR,
    PpcError, PpcException, PpcFpExceptionMode, PpcInterpreter, PpcMemoryAccess,
    PpcProgramExceptionCause, PpcState,
};
pub use gpu::{
    GpuCommandBlocker, GpuCommandProgress, GpuConfigError, GpuDrawBackend, GpuDrawBackendError,
    GpuDrawCommand, GpuDrawDecodeError, GpuDrawIndexError, GpuDrawIndexSource,
    GpuInterruptCallback, GpuPm4DecodeError, GpuPm4Packet, GpuPm4PacketKind, GpuRingConfig,
    GpuSwapRequest, GpuSwapTextureFetch, GpuSwapTextureFetchError, GpuWritebackConfig,
    GuestGpuSnapshot, GuestGpuState, GuestPhysicalCpuWriteSample, GuestPhysicalCpuWriteTrace,
    decode_gpu_draw_packet, decode_gpu_swap_texture_fetch, decode_pm4_packets,
    resolve_gpu_draw_indices,
};
pub use gpu_framebuffer::{GuestSwapFrame, GuestSwapFrameError, read_guest_swap_frame_rgba8};
pub use imports::{
    XEX_HEADER_IMPORT_LIBRARIES, XexImportError, XexImportLibrary, XexImportTable,
    parse_xex_import_table,
};
pub use kernel::{
    GuestProcess, GuestProcessState, GuestScheduler, GuestThread, GuestThreadState, Handle,
    KernelApc, KernelCall, KernelDpc, KernelError, KernelExecutionError, KernelExportDescriptor,
    KernelExportTable, KernelImportSymbol, KernelModuleRegistry, KernelRuntime, LoadedXexProcess,
    NtStatus, ObjectTable, ParallelCpus, STATUS_ABANDONED_WAIT_0, STATUS_INVALID_HANDLE,
    STATUS_INVALID_PARAMETER, STATUS_KERNEL_APC, STATUS_NOT_SUPPORTED, STATUS_OBJECT_TYPE_MISMATCH,
    STATUS_SUCCESS, STATUS_TIMEOUT, STATUS_TOO_MANY_POSTS, STATUS_USER_APC, ThreadId, Turn,
    UserProfile, WaitResult, XENON_HARDWARE_THREADS, XenonExecutionLoop,
};
pub use kernel_abi::{
    GUEST_APC_SIZE, GUEST_DISPATCH_HEADER_SIZE, GUEST_DPC_SIZE, GUEST_KMUTANT_SIZE,
    GUEST_KPCR_APC_SOFTWARE_INTERRUPT_OFFSET, GUEST_KPCR_CURRENT_CPU_OFFSET,
    GUEST_KPCR_CURRENT_IRQL_OFFSET, GUEST_KPCR_CURRENT_THREAD_OFFSET, GUEST_KPCR_DPC_ACTIVE_OFFSET,
    GUEST_KPCR_PCR_POINTER_OFFSET, GUEST_KPCR_PRCB_POINTER_OFFSET, GUEST_KPCR_SIZE,
    GUEST_KPCR_STACK_BASE_OFFSET, GUEST_KPCR_STACK_END_OFFSET, GUEST_KPCR_TLS_POINTER_OFFSET,
    GUEST_KPRCB_SIZE, GUEST_KSEMAPHORE_SIZE, GUEST_KTHREAD_ALERTABLE_OFFSET,
    GUEST_KTHREAD_ALERTED_OFFSET, GUEST_KTHREAD_CREATION_FLAGS_OFFSET,
    GUEST_KTHREAD_CURRENT_CPU_OFFSET, GUEST_KTHREAD_DEFERRED_APC_SOFTWARE_INTERRUPT_STATE_OFFSET,
    GUEST_KTHREAD_EXECUTING_KERNEL_APC_OFFSET, GUEST_KTHREAD_EXIT_STATUS_OFFSET,
    GUEST_KTHREAD_FPSCR_OFFSET, GUEST_KTHREAD_FPU_CONTEXT_OFFSET, GUEST_KTHREAD_LAST_ERROR_OFFSET,
    GUEST_KTHREAD_MAY_QUEUE_APCS_OFFSET, GUEST_KTHREAD_PRCB_POINTER_COPY_OFFSET,
    GUEST_KTHREAD_PRCB_POINTER_OFFSET, GUEST_KTHREAD_PRIORITY_OFFSET, GUEST_KTHREAD_PROCESS_OFFSET,
    GUEST_KTHREAD_PROCESSOR_MODE_OFFSET, GUEST_KTHREAD_QUANTUM_OFFSET, GUEST_KTHREAD_SIZE,
    GUEST_KTHREAD_STACK_BASE_OFFSET, GUEST_KTHREAD_STACK_KERNEL_OFFSET,
    GUEST_KTHREAD_STACK_LIMIT_OFFSET, GUEST_KTHREAD_START_ADDRESS_OFFSET,
    GUEST_KTHREAD_STATE_OFFSET, GUEST_KTHREAD_SUSPEND_COUNT_OFFSET,
    GUEST_KTHREAD_TERMINATED_OFFSET, GUEST_KTHREAD_THREAD_ID_OFFSET,
    GUEST_KTHREAD_TLS_ADDRESS_OFFSET, GUEST_KTHREAD_USER_APC_PENDING_OFFSET,
    GUEST_KTHREAD_VMX_CONTEXT_OFFSET, GUEST_KTHREAD_VSCR_OFFSET, GUEST_KTHREAD_WAIT_BLOCKS_OFFSET,
    GUEST_KTHREAD_WAIT_IRQL_OFFSET, GUEST_KTHREAD_WAIT_NEXT_OFFSET,
    GUEST_KTHREAD_WAIT_REASON_OFFSET, GUEST_KTHREAD_WAIT_RESULT_OFFSET,
    GUEST_KTHREAD_WAS_PREEMPTED_OFFSET, GUEST_KTIMER_SIZE, GUEST_KWAIT_BLOCK_SIZE,
    GUEST_LIST_ENTRY_SIZE, GUEST_OBJECT_HEADER_SIZE, GuestApc, GuestDispatcherHeader, GuestDpc,
    GuestKMutant, GuestKSemaphore, GuestKThread, GuestKThreadState, GuestKTimer, GuestKWaitBlock,
    GuestKpcr, GuestKprcb, GuestListEntry, GuestObjectHeader, GuestObjectType, GuestWaitType,
    KernelAbiError,
};
pub use kernel_exports::{KernelExportInfo, KernelExportKind, XAM_EXPORTS, XBOXKRNL_EXPORTS};
pub use layout::{ImageLayout, LayoutError, LoadedSection, plan_image_layout};
pub use loader::{
    XEX_HEADER_FILE_FORMAT_INFO, XEX_HEADER_IMAGE_BASE_ADDRESS, XexExecutionInfo, XexLoadError,
    XexLoadedImage, XexResolvedImport, load_xex2_image, load_xex2_image_with_keys,
};
pub use memory::{GuestAddress, GuestMemory, GuestMemoryAccess, MemoryError};
pub use pe::{PeError, PeSection, XboxPeImage, parse_xbox_pe32};
pub use physical_memory::{
    GuestPhysicalMemory, PhysicalGuestMemoryError, gpu_physical_to_guest_address,
};
pub use security::{
    SecurityInfoError, XexPageDescriptor, XexSecurityInfo, parse_xex2_security_info,
};
pub use xex::{XEX_HEADER_ENTRY_POINT, XexError, XexHeader, XexOptionalHeader, parse_xex2_header};
