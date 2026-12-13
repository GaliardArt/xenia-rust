//! New Rust implementation track for Xenia Canary.
//! This crate starts with small, testable primitives; it does not yet emulate games.

pub mod address_space;
pub mod cpu;
pub mod imports;
pub mod kernel;
pub mod kernel_abi;
pub mod kernel_exports;
pub mod layout;
pub mod loader;
pub mod memory;
pub mod pe;
pub mod security;
pub mod xex;

pub use address_space::{AddressSpaceError, GuestAddressSpace, MemoryPermissions};
pub use cpu::{
    PPC_FP_UNAVAILABLE_VECTOR, PPC_INSTRUCTION_STORAGE_VECTOR, PPC_MSR_FE0, PPC_MSR_FE1,
    PPC_MSR_FP, PPC_PROGRAM_EXCEPTION_VECTOR,
    PPC_SRR1_FP_ENABLED_EXCEPTION, PPC_SRR1_IMPRECISE, PpcError, PpcException, PpcFpExceptionMode,
    PpcInterpreter, PpcState,
};
pub use imports::{
    XEX_HEADER_IMPORT_LIBRARIES, XexImportError, XexImportLibrary, XexImportTable,
    parse_xex_import_table,
};
pub use kernel::{
    GuestProcess, GuestProcessState, GuestScheduler, GuestThread, GuestThreadState, Handle,
    KernelApc, KernelCall, KernelDpc, KernelError, KernelExecutionError, KernelExportDescriptor,
    KernelExportTable, KernelImportSymbol, KernelModuleRegistry, KernelRuntime, LoadedXexProcess,
    NtStatus, ObjectTable, STATUS_ABANDONED_WAIT_0, STATUS_INVALID_HANDLE,
    STATUS_INVALID_PARAMETER, STATUS_KERNEL_APC, STATUS_NOT_SUPPORTED, STATUS_OBJECT_TYPE_MISMATCH,
    STATUS_SUCCESS, STATUS_TIMEOUT, STATUS_TOO_MANY_POSTS, STATUS_USER_APC, ThreadId, WaitResult,
    XENON_HARDWARE_THREADS, XenonExecutionLoop,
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
    XEX_HEADER_FILE_FORMAT_INFO, XEX_HEADER_IMAGE_BASE_ADDRESS, XexLoadError, XexLoadedImage,
    XexResolvedImport, load_xex2_image,
};
pub use memory::{GuestAddress, GuestMemory, GuestMemoryAccess, MemoryError};
pub use pe::{PeError, PeSection, XboxPeImage, parse_xbox_pe32};
pub use security::{
    SecurityInfoError, XexPageDescriptor, XexSecurityInfo, parse_xex2_security_info,
};
pub use xex::{XEX_HEADER_ENTRY_POINT, XexError, XexHeader, XexOptionalHeader, parse_xex2_header};
