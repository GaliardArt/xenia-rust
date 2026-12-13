//! Export metadata generated from the Xenia Canary ordinal tables.
//!
//! This is a name/ordinal catalog only; entries are not implied to have Rust
//! implementations. The upstream Xenia source is distributed under BSD terms.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KernelExportKind {
    Function,
    Variable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KernelExportInfo {
    pub ordinal: u16,
    pub name: &'static str,
    pub kind: KernelExportKind,
}

pub const XBOXKRNL_EXPORTS: &[KernelExportInfo] = &[
    KernelExportInfo {
        ordinal: 0x0001,
        name: "DbgBreakPoint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0002,
        name: "DbgBreakPointWithStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0003,
        name: "DbgPrint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0004,
        name: "DbgPrompt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0005,
        name: "DumpGetRawDumpInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0006,
        name: "DumpWriteDump",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0007,
        name: "ExAcquireReadWriteLockExclusive",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0008,
        name: "ExAcquireReadWriteLockShared",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0009,
        name: "ExAllocatePool",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x000A,
        name: "ExAllocatePoolWithTag",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x000B,
        name: "ExAllocatePoolTypeWithTag",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x000C,
        name: "ExConsoleGameRegion",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x000D,
        name: "ExCreateThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x000E,
        name: "ExEventObjectType",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x000F,
        name: "ExFreePool",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0010,
        name: "ExGetXConfigSetting",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0011,
        name: "ExInitializeReadWriteLock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0012,
        name: "ExMutantObjectType",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0013,
        name: "ExQueryPoolBlockSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0014,
        name: "ExRegisterThreadNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0015,
        name: "ExRegisterTitleTerminateNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0016,
        name: "ExReleaseReadWriteLock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0017,
        name: "ExSemaphoreObjectType",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0018,
        name: "ExSetXConfigSetting",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0019,
        name: "ExTerminateThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x001A,
        name: "ExTerminateTitleProcess",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x001B,
        name: "ExThreadObjectType",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x001C,
        name: "ExTimerObjectType",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x001D,
        name: "MmDoubleMapMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x001E,
        name: "MmUnmapMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x001F,
        name: "XeKeysGetConsoleCertificate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0020,
        name: "FscGetCacheElementCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0021,
        name: "FscSetCacheElementCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0022,
        name: "HalGetCurrentAVPack",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0023,
        name: "HalGpioControl",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0024,
        name: "HalOpenCloseODDTray",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0025,
        name: "HalReadWritePCISpace",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0026,
        name: "HalRegisterPowerDownNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0027,
        name: "HalRegisterSMCNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0028,
        name: "HalReturnToFirmware",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0029,
        name: "HalSendSMCMessage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x002A,
        name: "HalSetAudioEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x002B,
        name: "InterlockedFlushSList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x002C,
        name: "InterlockedPopEntrySList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x002D,
        name: "InterlockedPushEntrySList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x002E,
        name: "IoAcquireDeviceObjectLock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x002F,
        name: "IoAllocateIrp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0030,
        name: "IoBuildAsynchronousFsdRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0031,
        name: "IoBuildDeviceIoControlRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0032,
        name: "IoBuildSynchronousFsdRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0033,
        name: "IoCallDriver",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0034,
        name: "IoCheckShareAccess",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0035,
        name: "IoCompleteRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0036,
        name: "IoCompletionObjectType",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0037,
        name: "IoCreateDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0038,
        name: "IoCreateFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0039,
        name: "IoDeleteDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x003A,
        name: "IoDeviceObjectType",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x003B,
        name: "IoDismountVolume",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x003C,
        name: "IoDismountVolumeByFileHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x003D,
        name: "IoDismountVolumeByName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x003E,
        name: "IoFileObjectType",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x003F,
        name: "IoFreeIrp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0040,
        name: "IoInitializeIrp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0041,
        name: "IoInvalidDeviceRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0042,
        name: "ExSetBetaFeaturesEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0043,
        name: "IoQueueThreadIrp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0044,
        name: "IoReleaseDeviceObjectLock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0045,
        name: "IoRemoveShareAccess",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0046,
        name: "IoSetIoCompletion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0047,
        name: "IoSetShareAccess",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0048,
        name: "IoStartNextPacket",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0049,
        name: "IoStartNextPacketByKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004A,
        name: "IoStartPacket",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004B,
        name: "IoSynchronousDeviceIoControlRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004C,
        name: "IoSynchronousFsdRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004D,
        name: "KeAcquireSpinLockAtRaisedIrql",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004E,
        name: "KeAlertResumeThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004F,
        name: "KeAlertThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0050,
        name: "KeBlowFuses",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0051,
        name: "KeBoostPriorityThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0052,
        name: "KeBugCheck",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0053,
        name: "KeBugCheckEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0054,
        name: "KeCancelTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0055,
        name: "KeConnectInterrupt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0056,
        name: "KeContextFromKframes",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0057,
        name: "KeContextToKframes",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0058,
        name: "KeCreateUserMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0059,
        name: "KeDebugMonitorData",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x005A,
        name: "KeDelayExecutionThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x005B,
        name: "KeDeleteUserMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x005C,
        name: "KeDisconnectInterrupt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x005D,
        name: "KeEnableFpuExceptions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x005E,
        name: "KeEnablePPUPerformanceMonitor",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x005F,
        name: "KeEnterCriticalRegion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0060,
        name: "KeEnterUserMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0061,
        name: "KeFlushCacheRange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0062,
        name: "KeFlushCurrentEntireTb",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0063,
        name: "KeFlushEntireTb",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0064,
        name: "KeFlushUserModeCurrentTb",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0065,
        name: "KeFlushUserModeTb",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0066,
        name: "KeGetCurrentProcessType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0067,
        name: "KeGetPMWRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0068,
        name: "KeGetPRVRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0069,
        name: "KeGetSocRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006A,
        name: "KeGetSpecialPurposeRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006B,
        name: "KeLockL2",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006C,
        name: "KeUnlockL2",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006D,
        name: "KeInitializeApc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006E,
        name: "KeInitializeDeviceQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006F,
        name: "KeInitializeDpc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0070,
        name: "KeInitializeEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0071,
        name: "KeInitializeInterrupt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0072,
        name: "KeInitializeMutant",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0073,
        name: "KeInitializeQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0074,
        name: "KeInitializeSemaphore",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0075,
        name: "KeInitializeTimerEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0076,
        name: "KeInsertByKeyDeviceQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0077,
        name: "KeInsertDeviceQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0078,
        name: "KeInsertHeadQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0079,
        name: "KeInsertQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007A,
        name: "KeInsertQueueApc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007B,
        name: "KeInsertQueueDpc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007C,
        name: "KeIpiGenericCall",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007D,
        name: "KeLeaveCriticalRegion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007E,
        name: "KeLeaveUserMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007F,
        name: "KePulseEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0080,
        name: "KeQueryBackgroundProcessors",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0081,
        name: "KeQueryBasePriorityThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0082,
        name: "KeQueryInterruptTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0083,
        name: "KeQueryPerformanceFrequency",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0084,
        name: "KeQuerySystemTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0085,
        name: "KeRaiseIrqlToDpcLevel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0086,
        name: "KeRegisterDriverNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0087,
        name: "KeReleaseMutant",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0088,
        name: "KeReleaseSemaphore",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0089,
        name: "KeReleaseSpinLockFromRaisedIrql",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008A,
        name: "KeRemoveByKeyDeviceQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008B,
        name: "KeRemoveDeviceQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008C,
        name: "KeRemoveEntryDeviceQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008D,
        name: "KeRemoveQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008E,
        name: "KeRemoveQueueDpc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008F,
        name: "KeResetEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0090,
        name: "KeRestoreFloatingPointState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0091,
        name: "KeRestoreVectorUnitState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0092,
        name: "KeResumeThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0093,
        name: "KeRetireDpcList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0094,
        name: "KeRundownQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0095,
        name: "KeSaveFloatingPointState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0096,
        name: "KeSaveVectorUnitState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0097,
        name: "KeSetAffinityThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0098,
        name: "KeSetBackgroundProcessors",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0099,
        name: "KeSetBasePriorityThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x009A,
        name: "KeSetCurrentProcessType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x009B,
        name: "KeSetCurrentStackPointers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x009C,
        name: "KeSetDisableBoostThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x009D,
        name: "KeSetEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x009E,
        name: "KeSetEventBoostPriority",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x009F,
        name: "KeSetPMWRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00A0,
        name: "KeSetPowerMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00A1,
        name: "KeSetPRVRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00A2,
        name: "KeSetPriorityClassThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00A3,
        name: "KeSetPriorityThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00A4,
        name: "KeSetSocRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00A5,
        name: "KeSetSpecialPurposeRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00A6,
        name: "KeSetTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00A7,
        name: "KeSetTimerEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00A8,
        name: "KeStallExecutionProcessor",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00A9,
        name: "KeSuspendThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00AA,
        name: "KeSweepDcacheRange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00AB,
        name: "KeSweepIcacheRange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00AC,
        name: "KeTestAlertThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00AD,
        name: "KeTimeStampBundle",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x00AE,
        name: "KeTryToAcquireSpinLockAtRaisedIrql",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00AF,
        name: "KeWaitForMultipleObjects",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00B0,
        name: "KeWaitForSingleObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00B1,
        name: "KfAcquireSpinLock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00B2,
        name: "KfRaiseIrql",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00B3,
        name: "KfLowerIrql",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00B4,
        name: "KfReleaseSpinLock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00B5,
        name: "KiBugCheckData",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x00B6,
        name: "LDICreateDecompression",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00B7,
        name: "LDIDecompress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00B8,
        name: "LDIDestroyDecompression",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00B9,
        name: "MmAllocatePhysicalMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00BA,
        name: "MmAllocatePhysicalMemoryEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00BB,
        name: "MmCreateKernelStack",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00BC,
        name: "MmDeleteKernelStack",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00BD,
        name: "MmFreePhysicalMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00BE,
        name: "MmGetPhysicalAddress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00BF,
        name: "MmIsAddressValid",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C0,
        name: "MmLockAndMapSegmentArray",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C1,
        name: "MmLockUnlockBufferPages",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C2,
        name: "MmMapIoSpace",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C3,
        name: "MmPersistPhysicalMemoryAllocation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C4,
        name: "MmQueryAddressProtect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C5,
        name: "MmQueryAllocationSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C6,
        name: "MmQueryStatistics",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C7,
        name: "MmSetAddressProtect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C8,
        name: "MmSplitPhysicalMemoryAllocation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C9,
        name: "MmUnlockAndUnmapSegmentArray",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CA,
        name: "MmUnmapIoSpace",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CB,
        name: "Nls844UnicodeCaseTable",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x00CC,
        name: "NtAllocateVirtualMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CD,
        name: "NtCancelTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CE,
        name: "NtClearEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CF,
        name: "NtClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D0,
        name: "NtCreateDirectoryObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D1,
        name: "NtCreateEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D2,
        name: "NtCreateFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D3,
        name: "NtCreateIoCompletion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D4,
        name: "NtCreateMutant",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D5,
        name: "NtCreateSemaphore",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D6,
        name: "NtCreateSymbolicLinkObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D7,
        name: "NtCreateTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D8,
        name: "NtDeleteFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D9,
        name: "NtDeviceIoControlFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DA,
        name: "NtDuplicateObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DB,
        name: "NtFlushBuffersFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DC,
        name: "NtFreeVirtualMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DD,
        name: "NtMakeTemporaryObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DE,
        name: "NtOpenDirectoryObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DF,
        name: "NtOpenFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E0,
        name: "NtOpenSymbolicLinkObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E1,
        name: "NtProtectVirtualMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E2,
        name: "NtPulseEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E3,
        name: "NtQueueApcThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E4,
        name: "NtQueryDirectoryFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E5,
        name: "NtQueryDirectoryObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E6,
        name: "NtQueryEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E7,
        name: "NtQueryFullAttributesFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E8,
        name: "NtQueryInformationFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E9,
        name: "NtQueryIoCompletion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00EA,
        name: "NtQueryMutant",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00EB,
        name: "NtQuerySemaphore",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00EC,
        name: "NtQuerySymbolicLinkObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00ED,
        name: "NtQueryTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00EE,
        name: "NtQueryVirtualMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00EF,
        name: "NtQueryVolumeInformationFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00F0,
        name: "NtReadFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00F1,
        name: "NtReadFileScatter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00F2,
        name: "NtReleaseMutant",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00F3,
        name: "NtReleaseSemaphore",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00F4,
        name: "NtRemoveIoCompletion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00F5,
        name: "NtResumeThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00F6,
        name: "NtSetEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00F7,
        name: "NtSetInformationFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00F8,
        name: "NtSetIoCompletion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00F9,
        name: "NtSetSystemTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FA,
        name: "NtSetTimerEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FB,
        name: "NtSignalAndWaitForSingleObjectEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FC,
        name: "NtSuspendThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FD,
        name: "NtWaitForSingleObjectEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FE,
        name: "NtWaitForMultipleObjectsEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FF,
        name: "NtWriteFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0100,
        name: "NtWriteFileGather",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0101,
        name: "NtYieldExecution",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0102,
        name: "ObCreateObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0103,
        name: "ObCreateSymbolicLink",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0104,
        name: "ObDeleteSymbolicLink",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0105,
        name: "ObDereferenceObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0106,
        name: "ObDirectoryObjectType",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0107,
        name: "ObGetWaitableObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0108,
        name: "ObInsertObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0109,
        name: "ObIsTitleObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x010A,
        name: "ObLookupAnyThreadByThreadId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x010B,
        name: "ObLookupThreadByThreadId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x010C,
        name: "ObMakeTemporaryObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x010D,
        name: "ObOpenObjectByName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x010E,
        name: "ObOpenObjectByPointer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x010F,
        name: "ObReferenceObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0110,
        name: "ObReferenceObjectByHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0111,
        name: "ObReferenceObjectByName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0112,
        name: "ObSymbolicLinkObjectType",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0113,
        name: "ObTranslateSymbolicLink",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0114,
        name: "RtlAnsiStringToUnicodeString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0115,
        name: "RtlAppendStringToString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0116,
        name: "RtlAppendUnicodeStringToString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0117,
        name: "RtlAppendUnicodeToString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0118,
        name: "RtlAssert",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0119,
        name: "RtlCaptureContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x011A,
        name: "RtlCompareMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x011B,
        name: "RtlCompareMemoryUlong",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x011C,
        name: "RtlCompareString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x011D,
        name: "RtlCompareStringN",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x011E,
        name: "RtlCompareUnicodeString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x011F,
        name: "RtlCompareUnicodeStringN",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0120,
        name: "RtlCompareUtf8ToUnicode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0121,
        name: "RtlCopyString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0122,
        name: "RtlCopyUnicodeString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0123,
        name: "RtlCreateUnicodeString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0124,
        name: "RtlDowncaseUnicodeChar",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0125,
        name: "RtlEnterCriticalSection",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0126,
        name: "RtlFillMemoryUlong",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0127,
        name: "RtlFreeAnsiString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0128,
        name: "RtlFreeUnicodeString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0129,
        name: "RtlGetCallersAddress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x012A,
        name: "RtlGetStackLimits",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x012B,
        name: "RtlImageXexHeaderField",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x012C,
        name: "RtlInitAnsiString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x012D,
        name: "RtlInitUnicodeString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x012E,
        name: "RtlInitializeCriticalSection",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x012F,
        name: "RtlInitializeCriticalSectionAndSpinCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0130,
        name: "RtlLeaveCriticalSection",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0131,
        name: "RtlLookupFunctionEntry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0132,
        name: "RtlLowerChar",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0133,
        name: "RtlMultiByteToUnicodeN",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0134,
        name: "RtlMultiByteToUnicodeSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0135,
        name: "RtlNtStatusToDosError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0136,
        name: "RtlRaiseException",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0137,
        name: "RtlRaiseStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0138,
        name: "RtlRip",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0139,
        name: "_scprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013A,
        name: "_snprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013B,
        name: "sprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013C,
        name: "_scwprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013D,
        name: "_snwprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013E,
        name: "swprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013F,
        name: "RtlTimeFieldsToTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0140,
        name: "RtlTimeToTimeFields",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0141,
        name: "RtlTryEnterCriticalSection",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0142,
        name: "RtlUnicodeStringToAnsiString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0143,
        name: "RtlUnicodeToMultiByteN",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0144,
        name: "RtlUnicodeToMultiByteSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0145,
        name: "RtlUnicodeToUtf8",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0146,
        name: "RtlUnicodeToUtf8Size",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0147,
        name: "RtlUnwind",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0148,
        name: "RtlUnwind2",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0149,
        name: "RtlUpcaseUnicodeChar",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x014A,
        name: "RtlUpperChar",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x014B,
        name: "RtlVirtualUnwind",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x014C,
        name: "_vscprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x014D,
        name: "_vsnprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x014E,
        name: "vsprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x014F,
        name: "_vscwprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0150,
        name: "_vsnwprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0151,
        name: "vswprintf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0152,
        name: "KeTlsAlloc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0153,
        name: "KeTlsFree",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0154,
        name: "KeTlsGetValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0155,
        name: "KeTlsSetValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0156,
        name: "XboxHardwareInfo",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0157,
        name: "XboxKrnlBaseVersion",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0158,
        name: "XboxKrnlVersion",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0159,
        name: "XeCryptAesKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x015A,
        name: "XeCryptAesEcb",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x015B,
        name: "XeCryptAesCbc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x015C,
        name: "XeCryptBnDwLeDhEqualBase",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x015D,
        name: "XeCryptBnDwLeDhInvalBase",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x015E,
        name: "XeCryptBnDwLeDhModExp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x015F,
        name: "XeCryptBnDw_Copy",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0160,
        name: "XeCryptBnDw_SwapLeBe",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0161,
        name: "XeCryptBnDw_Zero",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0162,
        name: "XeCryptBnDwLePkcs1Format",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0163,
        name: "XeCryptBnDwLePkcs1Verify",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0164,
        name: "XeCryptBnQwBeSigCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0165,
        name: "XeCryptBnQwBeSigFormat",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0166,
        name: "XeCryptBnQwBeSigVerify",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0167,
        name: "XeCryptBnQwNeModExp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0168,
        name: "XeCryptBnQwNeModExpRoot",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0169,
        name: "XeCryptBnQwNeModInv",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x016A,
        name: "XeCryptBnQwNeModMul",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x016B,
        name: "XeCryptBnQwNeRsaKeyGen",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x016C,
        name: "XeCryptBnQwNeRsaPrvCrypt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x016D,
        name: "XeCryptBnQwNeRsaPubCrypt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x016E,
        name: "XeCryptBnQw_Copy",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x016F,
        name: "XeCryptBnQw_SwapDwQw",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0170,
        name: "XeCryptBnQw_SwapDwQwLeBe",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0171,
        name: "XeCryptBnQw_SwapLeBe",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0172,
        name: "XeCryptBnQw_Zero",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0173,
        name: "XeCryptChainAndSumMac",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0174,
        name: "XeCryptDesParity",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0175,
        name: "XeCryptDesKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0176,
        name: "XeCryptDesEcb",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0177,
        name: "XeCryptDesCbc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0178,
        name: "XeCryptDes3Key",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0179,
        name: "XeCryptDes3Ecb",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x017A,
        name: "XeCryptDes3Cbc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x017B,
        name: "XeCryptHmacMd5Init",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x017C,
        name: "XeCryptHmacMd5Update",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x017D,
        name: "XeCryptHmacMd5Final",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x017E,
        name: "XeCryptHmacMd5",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x017F,
        name: "XeCryptHmacShaInit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0180,
        name: "XeCryptHmacShaUpdate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0181,
        name: "XeCryptHmacShaFinal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0182,
        name: "XeCryptHmacSha",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0183,
        name: "XeCryptHmacShaVerify",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0184,
        name: "XeCryptMd5Init",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0185,
        name: "XeCryptMd5Update",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0186,
        name: "XeCryptMd5Final",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0187,
        name: "XeCryptMd5",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0188,
        name: "XeCryptParveEcb",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0189,
        name: "XeCryptParveCbcMac",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x018A,
        name: "XeCryptRandom",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x018B,
        name: "XeCryptRc4Key",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x018C,
        name: "XeCryptRc4Ecb",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x018D,
        name: "XeCryptRc4",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x018E,
        name: "XeCryptRotSumSha",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x018F,
        name: "XeCryptShaInit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0190,
        name: "XeCryptShaUpdate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0191,
        name: "XeCryptShaFinal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0192,
        name: "XeCryptSha",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0193,
        name: "XexExecutableModuleHandle",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0194,
        name: "XexCheckExecutablePrivilege",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0195,
        name: "XexGetModuleHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0196,
        name: "XexGetModuleSection",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0197,
        name: "XexGetProcedureAddress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0198,
        name: "XexLoadExecutable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0199,
        name: "XexLoadImage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019A,
        name: "XexLoadImageFromMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019B,
        name: "XexLoadImageHeaders",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019C,
        name: "XexPcToFileHeader",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019D,
        name: "KiApcNormalRoutineNop_",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019E,
        name: "XexRegisterPatchDescriptor",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019F,
        name: "XexSendDeferredNotifications",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A0,
        name: "XexStartExecutable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A1,
        name: "XexUnloadImage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A2,
        name: "XexUnloadImageAndExitThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A3,
        name: "XexUnloadTitleModules",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A4,
        name: "XexVerifyImageHeaders",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A5,
        name: "__C_specific_handler",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A6,
        name: "DbgLoadImageSymbols",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A7,
        name: "DbgUnLoadImageSymbols",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A8,
        name: "RtlImageDirectoryEntryToData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A9,
        name: "RtlImageNtHeader",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AA,
        name: "ExDebugMonitorService",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AB,
        name: "MmDbgReadCheck",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AC,
        name: "MmDbgReleaseAddress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AD,
        name: "MmDbgWriteCheck",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AE,
        name: "ExLoadedCommandLine",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x01AF,
        name: "ExLoadedImageName",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x01B0,
        name: "VdBlockUntilGUIIdle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B1,
        name: "VdCallGraphicsNotificationRoutines",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B2,
        name: "VdDisplayFatalError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B3,
        name: "VdEnableClosedCaption",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B4,
        name: "VdEnableDisableClockGating",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B5,
        name: "VdEnableDisablePowerSavingMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B6,
        name: "VdEnableRingBufferRPtrWriteBack",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B7,
        name: "VdGenerateGPUCSCCoefficients",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B8,
        name: "VdGetClosedCaptionReadyStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B9,
        name: "VdGetCurrentDisplayGamma",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BA,
        name: "VdGetCurrentDisplayInformation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BB,
        name: "VdGetDisplayModeOverride",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BC,
        name: "VdGetGraphicsAsicID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BD,
        name: "VdGetSystemCommandBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BE,
        name: "VdGlobalDevice",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x01BF,
        name: "VdGlobalXamDevice",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x01C0,
        name: "VdGpuClockInMHz",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x01C1,
        name: "VdHSIOCalibrationLock",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x01C2,
        name: "VdInitializeEngines",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C3,
        name: "VdInitializeRingBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C4,
        name: "VdInitializeScaler",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C5,
        name: "VdInitializeScalerCommandBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C6,
        name: "VdIsHSIOTrainingSucceeded",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C7,
        name: "VdPersistDisplay",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C8,
        name: "VdQuerySystemCommandBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C9,
        name: "VdQueryVideoFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CA,
        name: "VdQueryVideoMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CB,
        name: "VdReadDVERegisterUlong",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CC,
        name: "VdReadWriteHSIOCalibrationFlag",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CD,
        name: "VdRegisterGraphicsNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CE,
        name: "VdRegisterXamGraphicsNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CF,
        name: "VdSendClosedCaptionData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D0,
        name: "VdSetCGMSOption",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D1,
        name: "VdSetColorProfileAdjustment",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D2,
        name: "VdSetCscMatricesOverride",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D3,
        name: "VdSetDisplayMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D4,
        name: "VdSetDisplayModeOverride",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D5,
        name: "VdSetGraphicsInterruptCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D6,
        name: "VdSetHDCPOption",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D7,
        name: "VdSetMacrovisionOption",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D8,
        name: "VdSetSystemCommandBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D9,
        name: "VdSetSystemCommandBufferGpuIdentifierAddress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DA,
        name: "VdSetWSSData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DB,
        name: "VdSetWSSOption",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DC,
        name: "VdShutdownEngines",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DD,
        name: "VdTurnDisplayOff",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DE,
        name: "VdTurnDisplayOn",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DF,
        name: "KiApcNormalRoutineNop",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E0,
        name: "VdWriteDVERegisterUlong",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E1,
        name: "XVoicedHeadsetPresent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E2,
        name: "XVoicedSubmitPacket",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E3,
        name: "XVoicedClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E4,
        name: "XVoicedActivate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E5,
        name: "XInputdGetCapabilities",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E6,
        name: "XInputdReadState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E7,
        name: "XInputdWriteState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E8,
        name: "XInputdNotify",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E9,
        name: "XInputdRawState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01EA,
        name: "HidGetCapabilities",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01EB,
        name: "HidReadKeys",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01EC,
        name: "XInputdGetDeviceStats",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01ED,
        name: "XInputdResetDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01EE,
        name: "XInputdSetRingOfLight",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01EF,
        name: "XInputdSetRFPowerMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F0,
        name: "XInputdSetRadioFrequency",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F1,
        name: "HidGetLastInputTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F2,
        name: "XAudioRenderDriverInitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F3,
        name: "XAudioRegisterRenderDriverClient",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F4,
        name: "XAudioUnregisterRenderDriverClient",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F5,
        name: "XAudioSubmitRenderDriverFrame",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F6,
        name: "XAudioRenderDriverLock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F7,
        name: "XAudioGetVoiceCategoryVolumeChangeMask",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F8,
        name: "XAudioGetVoiceCategoryVolume",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F9,
        name: "XAudioSetVoiceCategoryVolume",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FA,
        name: "XAudioBeginDigitalBypassMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FB,
        name: "XAudioEndDigitalBypassMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FC,
        name: "XAudioSubmitDigitalPacket",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FD,
        name: "XAudioQueryDriverPerformance",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FE,
        name: "XAudioGetRenderDriverThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FF,
        name: "XAudioGetSpeakerConfig",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0200,
        name: "XAudioSetSpeakerConfig",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0201,
        name: "NicSetUnicastAddress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0202,
        name: "NicAttach",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0203,
        name: "NicDetach",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0204,
        name: "NicXmit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0205,
        name: "NicUpdateMcastMembership",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0206,
        name: "NicFlushXmitQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0207,
        name: "NicShutdown",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0208,
        name: "NicGetLinkState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0209,
        name: "NicGetStats",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020A,
        name: "NicGetOpt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020B,
        name: "NicSetOpt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020C,
        name: "DrvSetSysReqCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020D,
        name: "DrvSetUserBindingCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020E,
        name: "DrvSetContentStorageCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020F,
        name: "DrvSetAutobind",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0210,
        name: "DrvGetContentStorageNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0211,
        name: "MtpdBeginTransaction",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0212,
        name: "MtpdCancelTransaction",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0213,
        name: "MtpdEndTransaction",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0214,
        name: "MtpdGetCurrentDevices",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0215,
        name: "MtpdReadData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0216,
        name: "MtpdReadEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0217,
        name: "MtpdResetDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0218,
        name: "MtpdSendData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0219,
        name: "MtpdVerifyProximity",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021A,
        name: "XUsbcamSetCaptureMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021B,
        name: "XUsbcamGetConfig",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021C,
        name: "XUsbcamSetConfig",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021D,
        name: "XUsbcamGetState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021E,
        name: "XUsbcamReadFrame",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021F,
        name: "XUsbcamSnapshot",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0220,
        name: "XUsbcamSetView",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0221,
        name: "XUsbcamGetView",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0222,
        name: "XUsbcamCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0223,
        name: "XUsbcamDestroy",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0224,
        name: "XMACreateContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0225,
        name: "XMAInitializeContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0226,
        name: "XMAReleaseContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0227,
        name: "XMAEnableContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0228,
        name: "XMADisableContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0229,
        name: "XMAGetOutputBufferWriteOffset",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022A,
        name: "XMASetOutputBufferReadOffset",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022B,
        name: "XMAGetOutputBufferReadOffset",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022C,
        name: "XMASetOutputBufferValid",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022D,
        name: "XMAIsOutputBufferValid",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022E,
        name: "XMASetInputBuffer0Valid",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022F,
        name: "XMAIsInputBuffer0Valid",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0230,
        name: "XMASetInputBuffer1Valid",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0231,
        name: "XMAIsInputBuffer1Valid",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0232,
        name: "XMASetInputBuffer0",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0233,
        name: "XMASetInputBuffer1",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0234,
        name: "XMAGetPacketMetadata",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0235,
        name: "XMABlockWhileInUse",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0236,
        name: "XMASetLoopData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0237,
        name: "XMASetInputBufferReadOffset",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0238,
        name: "XMAGetInputBufferReadOffset",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0239,
        name: "ExIsBetaFeatureEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023A,
        name: "XeKeysGetFactoryChallenge",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023B,
        name: "XeKeysSetFactoryResponse",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023C,
        name: "XeKeysInitializeFuses",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023D,
        name: "XeKeysSaveBootLoader",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023E,
        name: "XeKeysSaveKeyVault",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023F,
        name: "XeKeysGetStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0240,
        name: "XeKeysGeneratePrivateKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0241,
        name: "XeKeysGetKeyProperties",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0242,
        name: "XeKeysSetKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0243,
        name: "XeKeysGenerateRandomKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0244,
        name: "XeKeysGetKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0245,
        name: "XeKeysGetDigest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0246,
        name: "XeKeysGetConsoleID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0247,
        name: "XeKeysGetConsoleType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0248,
        name: "XeKeysQwNeRsaPrvCrypt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0249,
        name: "XeKeysHmacSha",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024A,
        name: "XInputdPassThroughRFCommand",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024B,
        name: "XeKeysAesCbc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024C,
        name: "XeKeysDes2Cbc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024D,
        name: "XeKeysDesCbc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024E,
        name: "XeKeysObscureKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024F,
        name: "XeKeysHmacShaUsingKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0250,
        name: "XeKeysSaveBootLoaderEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0251,
        name: "XeKeysAesCbcUsingKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0252,
        name: "XeKeysDes2CbcUsingKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0253,
        name: "XeKeysDesCbcUsingKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0254,
        name: "XeKeysObfuscate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0255,
        name: "XeKeysUnObfuscate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0256,
        name: "XeKeysConsolePrivateKeySign",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0257,
        name: "XeKeysConsoleSignatureVerification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0258,
        name: "XeKeysVerifyRSASignature",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0259,
        name: "StfsCreateDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025A,
        name: "StfsControlDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025B,
        name: "VdSwap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025C,
        name: "HalFsbInterruptCount",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x025D,
        name: "XeKeysSaveSystemUpdate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025E,
        name: "XeKeysLockSystemUpdate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025F,
        name: "XeKeysExecute",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0260,
        name: "XeKeysGetVersions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0261,
        name: "XInputdPowerDownDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0262,
        name: "AniBlockOnAnimation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0263,
        name: "AniTerminateAnimation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0264,
        name: "XUsbcamReset",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0265,
        name: "AniSetLogo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0266,
        name: "KeCertMonitorData",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0267,
        name: "HalIsExecutingPowerDownDpc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0268,
        name: "VdInitializeEDRAM",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0269,
        name: "VdRetrainEDRAM",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x026A,
        name: "VdRetrainEDRAMWorker",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x026B,
        name: "VdHSIOTrainCount",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x026C,
        name: "HalGetPowerUpCause",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x026D,
        name: "VdHSIOTrainingStatus",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x026E,
        name: "RgcBindInfo",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x026F,
        name: "VdReadEEDIDBlock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0270,
        name: "VdEnumerateVideoModes",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0271,
        name: "VdEnableHDCP",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0272,
        name: "VdRegisterHDCPNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0273,
        name: "HidReadMouseChanges",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0274,
        name: "DumpSetCollectionFacility",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0275,
        name: "XexTransformImageKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0276,
        name: "XAudioOverrideSpeakerConfig",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0277,
        name: "XInputdReadTextKeystroke",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0278,
        name: "DrvXenonButtonPressed",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0279,
        name: "DrvBindToUser",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027A,
        name: "XexGetModuleImportVersions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027B,
        name: "RtlComputeCrc32",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027C,
        name: "XeKeysSetRevocationList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027D,
        name: "HalRegisterPowerDownCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027E,
        name: "VdGetDisplayDiscoveryData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027F,
        name: "XInputdSendStayAliveRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0280,
        name: "XVoicedSendVPort",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0281,
        name: "XVoicedGetBatteryStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0282,
        name: "XInputdFFGetDeviceInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0283,
        name: "XInputdFFSetEffect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0284,
        name: "XInputdFFUpdateEffect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0285,
        name: "XInputdFFEffectOperation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0286,
        name: "XInputdFFDeviceControl",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0287,
        name: "XInputdFFSetDeviceGain",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0288,
        name: "XInputdFFCancelIo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0289,
        name: "XInputdFFSetRumble",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028A,
        name: "NtAllocateEncryptedMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028B,
        name: "NtFreeEncryptedMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028C,
        name: "XeKeysExSaveKeyVault",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028D,
        name: "XeKeysExSetKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028E,
        name: "XeKeysExGetKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028F,
        name: "DrvSetDeviceConfigChangeCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0290,
        name: "DrvDeviceConfigChange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0291,
        name: "HalRegisterHdDvdRomNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0292,
        name: "XeKeysSecurityInitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0293,
        name: "XeKeysSecurityLoadSettings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0294,
        name: "XeKeysSecuritySaveSettings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0295,
        name: "XeKeysSecuritySetDetected",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0296,
        name: "XeKeysSecurityGetDetected",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0297,
        name: "XeKeysSecuritySetActivated",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0298,
        name: "XeKeysSecurityGetActivated",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0299,
        name: "XeKeysDvdAuthAP25InstallTable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029A,
        name: "XeKeysDvdAuthAP25GetTableVersion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029B,
        name: "XeKeysGetProtectedFlag",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029C,
        name: "XeKeysSetProtectedFlag",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029D,
        name: "KeEnablePFMInterrupt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029E,
        name: "KeDisablePFMInterrupt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029F,
        name: "KeSetProfilerISR",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A0,
        name: "VdStartDisplayDiscovery",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A1,
        name: "VdSetHDCPRevocationList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A2,
        name: "XeKeysGetUpdateSequence",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A3,
        name: "XeKeysDvdAuthExActivate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A4,
        name: "KeGetImagePageTableEntry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A5,
        name: "HalRegisterBackgroundModeTransitionCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A6,
        name: "AniStartBootAnimation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A7,
        name: "HalClampUnclampOutputDACs",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A8,
        name: "HalPowerDownToBackgroundMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A9,
        name: "HalNotifyAddRemoveBackgroundTask",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02AA,
        name: "HalCallBackgroundModeNotificationRoutines",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02AB,
        name: "HalFsbResetCount",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x02AC,
        name: "HalGetMemoryInformation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02AD,
        name: "XInputdGetLastTextInputTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02AE,
        name: "VdEnableWMAProOverHDMI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02AF,
        name: "XeKeysRevokeSaveSettings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B0,
        name: "XInputdSetTextMessengerIndicator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B1,
        name: "MicDeviceRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B2,
        name: "XeKeysGetMediaID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B3,
        name: "XeKeysLoadKeyVault",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B4,
        name: "KeGetVidInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B5,
        name: "HalNotifyBackgroundModeTransitionComplete",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B6,
        name: "IoAcquireCancelSpinLock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B7,
        name: "IoReleaseCancelSpinLock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B8,
        name: "NtCancelIoFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B9,
        name: "NtCancelIoFileEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BA,
        name: "HalFinalizePowerLossRecovery",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BB,
        name: "HalSetPowerLossRecovery",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BC,
        name: "ExReadModifyWriteXConfigSettingUlong",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BD,
        name: "HalRegisterXamPowerDownCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BE,
        name: "ExCancelAlarm",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BF,
        name: "ExInitializeAlarm",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C0,
        name: "ExSetAlarm",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C1,
        name: "XexActivationGetNonce",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C2,
        name: "XexActivationSetLicense",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C3,
        name: "IptvSetBoundaryKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C4,
        name: "IptvSetSessionKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C5,
        name: "IptvVerifyOmac1Signature",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C6,
        name: "IptvGetAesCtrTransform",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C7,
        name: "SataCdRomRecordReset",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C8,
        name: "XInputdSetTextDeviceKeyLocks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C9,
        name: "XInputdGetTextDeviceKeyLocks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CA,
        name: "XexActivationVerifyOwnership",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CB,
        name: "XexDisableVerboseDbgPrint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CC,
        name: "SvodCreateDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CD,
        name: "RtlCaptureStackBackTrace",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CE,
        name: "XeKeysRevokeUpdateDynamic",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CF,
        name: "XexImportTraceEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D0,
        name: "ExRegisterXConfigNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D1,
        name: "XeKeysSecuritySetStat",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D2,
        name: "VdQueryRealVideoMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D3,
        name: "XexSetExecutablePrivilege",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D4,
        name: "XAudioSuspendRenderDriverClients",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D5,
        name: "IptvGetSessionKeyHash",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D6,
        name: "VdSetCGMSState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D7,
        name: "VdSetSCMSState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D8,
        name: "KeFlushMultipleTb",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D9,
        name: "VdGetOption",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02DA,
        name: "VdSetOption",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02DB,
        name: "UsbdBootEnumerationDoneEvent",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x02DC,
        name: "StfsDeviceErrorEvent",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x02DD,
        name: "ExTryToAcquireReadWriteLockExclusive",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02DE,
        name: "ExTryToAcquireReadWriteLockShared",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02DF,
        name: "XexSetLastKdcTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E0,
        name: "XInputdControl",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E1,
        name: "RmcDeviceRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E2,
        name: "LDIResetDecompression",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E3,
        name: "NicRegisterDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E4,
        name: "UsbdAddDeviceComplete",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E5,
        name: "UsbdCancelAsyncTransfer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E6,
        name: "UsbdGetDeviceSpeed",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E7,
        name: "UsbdGetDeviceTopology",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E8,
        name: "UsbdGetEndpointDescriptor",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E9,
        name: "UsbdIsDeviceAuthenticated",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02EA,
        name: "UsbdOpenDefaultEndpoint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02EB,
        name: "UsbdOpenEndpoint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02EC,
        name: "UsbdQueueAsyncTransfer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02ED,
        name: "UsbdQueueCloseDefaultEndpoint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02EE,
        name: "UsbdQueueCloseEndpoint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02EF,
        name: "UsbdRemoveDeviceComplete",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F0,
        name: "KeRemoveQueueApc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F1,
        name: "UsbdDriverLoadRequiredEvent",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x02F2,
        name: "UsbdGetRequiredDrivers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F3,
        name: "UsbdRegisterDriverObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F4,
        name: "UsbdUnregisterDriverObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F5,
        name: "UsbdCallAndBlockOnDpcRoutine",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F6,
        name: "UsbdResetDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F7,
        name: "UsbdGetDeviceDescriptor",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F8,
        name: "NomnilGetExtension",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F9,
        name: "NomnilStartCloseDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FA,
        name: "WifiBeginAuthentication",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FB,
        name: "WifiCheckCounterMeasures",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FC,
        name: "WifiChooseAuthenCipherSetFromBSSID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FD,
        name: "WifiCompleteAuthentication",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FE,
        name: "WifiGetAssociationIE",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FF,
        name: "WifiOnMICError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0300,
        name: "WifiPrepareAuthenticationContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0301,
        name: "WifiRecvEAPOLPacket",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0302,
        name: "WifiDeduceNetworkType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0303,
        name: "NicUnregisterDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0304,
        name: "DumpXitThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0305,
        name: "XInputdSetWifiChannel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0306,
        name: "NomnilSetLed",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0307,
        name: "WifiCalculateRegulatoryDomain",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0308,
        name: "WifiSelectAdHocChannel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0309,
        name: "WifiChannelToFrequency",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030A,
        name: "MmGetPoolPagesType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030B,
        name: "ExExpansionInstall",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030C,
        name: "ExExpansionCall",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030D,
        name: "PsCamDeviceRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030E,
        name: "McaDeviceRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030F,
        name: "DetroitDeviceRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0310,
        name: "XeCryptSha256Init",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0311,
        name: "XeCryptSha256Update",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0312,
        name: "XeCryptSha256Final",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0313,
        name: "XeCryptSha256",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0314,
        name: "XeCryptSha384Init",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0315,
        name: "XeCryptSha384Update",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0316,
        name: "XInputdGetDevicePid",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0317,
        name: "HalGetNotedArgonErrors",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0318,
        name: "XeCryptSha384Final",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0319,
        name: "HalReadArgonEeprom",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031A,
        name: "HalWriteArgonEeprom",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031B,
        name: "XeKeysFcrtLoad",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031C,
        name: "XeKeysFcrtSave",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031D,
        name: "XeKeysFcrtSet",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031E,
        name: "XeCryptSha384",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031F,
        name: "XeCryptSha512Init",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0320,
        name: "XAudioRegisterRenderDriverMECClient",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0321,
        name: "XAudioUnregisterRenderDriverMECClient",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0322,
        name: "XAudioCaptureRenderDriverFrame",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0323,
        name: "XeCryptSha512Update",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0324,
        name: "XeCryptSha512Final",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0325,
        name: "XeCryptSha512",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0326,
        name: "XeCryptBnQwNeCompare",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0327,
        name: "XVoicedGetDirectionalData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0328,
        name: "DrvSetMicArrayStartCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0329,
        name: "DevAuthGetStatistics",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032A,
        name: "NullCableRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032B,
        name: "XeKeysRevokeIsDeviceRevoked",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032C,
        name: "DumpUpdateDumpSettings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032D,
        name: "EtxConsumerDisableEventType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032E,
        name: "EtxConsumerEnableEventType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032F,
        name: "EtxConsumerProcessLogs",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0330,
        name: "EtxConsumerRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0331,
        name: "EtxConsumerUnregister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0332,
        name: "EtxProducerLog",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0333,
        name: "EtxProducerLogV",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0334,
        name: "EtxProducerRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0335,
        name: "EtxProducerUnregister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0336,
        name: "EtxConsumerFlushBuffers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0337,
        name: "EtxProducerLogXwpp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0338,
        name: "EtxProducerLogXwppV",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0339,
        name: "UsbdEnableDisableRootHubPort",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033A,
        name: "EtxBufferRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033B,
        name: "EtxBufferUnregister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033C,
        name: "DumpRegisterDedicatedDataBlock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033D,
        name: "XeKeysDvdAuthExSave",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033E,
        name: "XeKeysDvdAuthExInstall",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033F,
        name: "XexShimDisable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0340,
        name: "XexShimEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0341,
        name: "XexShimEntryDisable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0342,
        name: "XexShimEntryEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0343,
        name: "XexShimEntryRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0344,
        name: "XexShimLock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0345,
        name: "XboxKrnlVersion4Digit",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0346,
        name: "XeKeysObfuscateEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0347,
        name: "XeKeysUnObfuscateEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0348,
        name: "XexTitleHash",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0349,
        name: "XexTitleHashClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034A,
        name: "XexTitleHashContinue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034B,
        name: "XexTitleHashOpen",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034C,
        name: "XAudioGetRenderDriverTic",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034D,
        name: "XAudioEnableDucker",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034E,
        name: "XAudioSetDuckerLevel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034F,
        name: "XAudioIsDuckerEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0350,
        name: "XAudioGetDuckerLevel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0351,
        name: "XAudioGetDuckerThreshold",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0352,
        name: "XAudioSetDuckerThreshold",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0353,
        name: "XAudioGetDuckerAttackTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0354,
        name: "XAudioSetDuckerAttackTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0355,
        name: "XAudioGetDuckerReleaseTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0356,
        name: "XAudioSetDuckerReleaseTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0357,
        name: "XAudioGetDuckerHoldTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0358,
        name: "XAudioSetDuckerHoldTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0359,
        name: "DevAuthShouldAlwaysEnforce",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035A,
        name: "XAudioGetUnderrunCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035B,
        name: "DrvSetAudioLatencyCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035C,
        name: "XVoicedIsActiveProcess",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035D,
        name: "KeExecuteOnProtectedStack",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035E,
        name: "XeKeysVerifyPIRSSignature",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035F,
        name: "XeCryptAesCtr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0360,
        name: "XeCryptAesCbcMac",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0361,
        name: "XeCryptAesDmMac",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0362,
        name: "EmaExecute",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0363,
        name: "XeKeysGetTruncatedSecondaryConsoleId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0364,
        name: "ExFreeDebugPool",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0365,
        name: "VdQueryVideoCapabilities",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0366,
        name: "UsbdGetDeviceRootPortType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0367,
        name: "VdGet3dVideoFormat",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0368,
        name: "VdGetWSS2Data",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0369,
        name: "VdSet3dVideoFormat",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036A,
        name: "VdSetWSS2Data",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036B,
        name: "XexReserveCodeBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036C,
        name: "XexCommitCodeBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036D,
        name: "RtlSetVectoredExceptionHandler",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036E,
        name: "RtlClearVectoredExceptionHandler",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036F,
        name: "XAudioSetProcessFrameCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0370,
        name: "UsbdGetRootHubDeviceNode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0371,
        name: "UsbdGetPortDeviceNode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0372,
        name: "UsbdGetNatalHub",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0373,
        name: "UsbdGetNatalHardwareVersion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0374,
        name: "UsbdNatalHubRegisterNotificationCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0375,
        name: "KeCallAndBlockOnDpcRoutine",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0376,
        name: "KeCallAndWaitForDpcRoutine",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0377,
        name: "TidDeviceRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0378,
        name: "DmPrintData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0379,
        name: "VdSetStudioRGBMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037A,
        name: "UsbdTitleDriverResetAllUnrecognizedPorts",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037B,
        name: "UsbdTitleDriverSetUnrecognizedPort",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037C,
        name: "UsbdResetEndpoint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037D,
        name: "UsbdSetTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037E,
        name: "UsbdCancelTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037F,
        name: "UsbdQueueIsochTransfer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0380,
        name: "KeSetPageRelocationCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0381,
        name: "XexRegisterUsermodeModule",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0383,
        name: "TitleDeviceAuthRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0384,
        name: "KeRegisterSwapNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0385,
        name: "XInputdGetFailedConnectionOrBind",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0386,
        name: "XInputdSetFailedConnectionOrBindCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0388,
        name: "XInputdSetMinMaxAuthDelay",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0389,
        name: "VgcHandler_SetHandlers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x038A,
        name: "VvcHandlerCancelTransfers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x038B,
        name: "VvcHandlerRetrieveVoiceExtension",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x038D,
        name: "MmResetLowestAvailablePages",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0394,
        name: "VeSetHandlers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0395,
        name: "HalConfigureVeDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0396,
        name: "XeCryptSha224Init",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0397,
        name: "XeCryptAesCreateKeySchedule",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0398,
        name: "XeCryptAesEncryptOne",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0399,
        name: "XeCryptAesDecryptOne",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039A,
        name: "XeCryptAesCbcEncrypt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039B,
        name: "XeCryptAesCbcDecrypt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039C,
        name: "XeCryptAesGcmInitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039D,
        name: "XeCryptAesGcmUpdate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039E,
        name: "XeCryptAesGcmFinalize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039F,
        name: "XeCryptEccGetCurveParameters",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A0,
        name: "XeCryptEccEcdhGenerateKeypair",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A1,
        name: "XeCryptEccEcdhExponentiate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A2,
        name: "XeCryptEccEcdsaGenerateSignature",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A3,
        name: "XeCryptEccEcdsaVerifySignature",
        kind: KernelExportKind::Function,
    },
];

pub const XAM_EXPORTS: &[KernelExportInfo] = &[
    KernelExportInfo {
        ordinal: 0x0001,
        name: "NetDll_WSAStartup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0002,
        name: "NetDll_WSACleanup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0003,
        name: "NetDll_socket",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0004,
        name: "NetDll_closesocket",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0005,
        name: "NetDll_shutdown",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0006,
        name: "NetDll_ioctlsocket",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0007,
        name: "NetDll_setsockopt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0008,
        name: "NetDll_getsockopt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0009,
        name: "NetDll_getsockname",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x000A,
        name: "NetDll_getpeername",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x000B,
        name: "NetDll_bind",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x000C,
        name: "NetDll_connect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x000D,
        name: "NetDll_listen",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x000E,
        name: "NetDll_accept",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x000F,
        name: "NetDll_select",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0010,
        name: "NetDll_WSAGetOverlappedResult",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0011,
        name: "NetDll_WSACancelOverlappedIO",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0012,
        name: "NetDll_recv",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0013,
        name: "NetDll_WSARecv",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0014,
        name: "NetDll_recvfrom",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0015,
        name: "NetDll_WSARecvFrom",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0016,
        name: "NetDll_send",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0017,
        name: "NetDll_WSASend",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0018,
        name: "NetDll_sendto",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0019,
        name: "NetDll_WSASendTo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x001A,
        name: "NetDll_inet_addr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x001B,
        name: "NetDll_WSAGetLastError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x001C,
        name: "NetDll_WSASetLastError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x001D,
        name: "NetDll_WSACreateEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x001E,
        name: "NetDll_WSACloseEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x001F,
        name: "NetDll_WSASetEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0020,
        name: "NetDll_WSAResetEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0021,
        name: "NetDll_WSAWaitForMultipleEvents",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0022,
        name: "NetDll___WSAFDIsSet",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0023,
        name: "NetDll_WSAEventSelect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0024,
        name: "NetDll_WSAStartupEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0033,
        name: "NetDll_XNetStartup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0034,
        name: "NetDll_XNetCleanup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0035,
        name: "NetDll_XNetRandom",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0036,
        name: "NetDll_XNetCreateKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0037,
        name: "NetDll_XNetRegisterKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0038,
        name: "NetDll_XNetUnregisterKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0039,
        name: "NetDll_XNetXnAddrToInAddr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x003A,
        name: "NetDll_XNetServerToInAddr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x003B,
        name: "NetDll_XNetTsAddrToInAddr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x003C,
        name: "NetDll_XNetInAddrToXnAddr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x003D,
        name: "NetDll_XNetInAddrToServer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x003E,
        name: "NetDll_XNetInAddrToString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x003F,
        name: "NetDll_XNetUnregisterInAddr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0040,
        name: "NetDll_XNetXnAddrToMachineId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0041,
        name: "NetDll_XNetConnect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0042,
        name: "NetDll_XNetGetConnectStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0043,
        name: "NetDll_XNetDnsLookup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0044,
        name: "NetDll_XNetDnsRelease",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0045,
        name: "NetDll_XNetQosListen",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0046,
        name: "NetDll_XNetQosLookup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0047,
        name: "NetDll_XNetQosServiceLookup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0048,
        name: "NetDll_XNetQosRelease",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0049,
        name: "NetDll_XNetGetTitleXnAddr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004A,
        name: "NetDll_XNetGetDebugXnAddr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004B,
        name: "NetDll_XNetGetEthernetLinkStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004C,
        name: "NetDll_XNetGetBroadcastVersionStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004D,
        name: "NetDll_XNetQosGetListenStats",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004E,
        name: "NetDll_XNetGetOpt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x004F,
        name: "NetDll_XNetSetOpt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0050,
        name: "NetDll_XNetStartupEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0051,
        name: "NetDll_XNetReplaceKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0052,
        name: "NetDll_XNetGetXnAddrPlatform",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0053,
        name: "NetDll_XNetGetSystemLinkPort",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0054,
        name: "NetDll_XNetSetSystemLinkPort",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0055,
        name: "NetDll_XNetDnsReverseLookup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0056,
        name: "NetDll_XNetDnsReverseRelease",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0065,
        name: "NetDll_XnpLoadConfigParams",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0066,
        name: "NetDll_XnpSaveConfigParams",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0067,
        name: "NetDll_XnpConfigUPnP",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0068,
        name: "NetDll_XnpConfig",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0069,
        name: "NetDll_XnpGetConfigStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006A,
        name: "NetDll_XnpLoadMachineAccount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006B,
        name: "NetDll_XnpSaveMachineAccount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006C,
        name: "NetDll_XnpCapture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006D,
        name: "NetDll_XnpEthernetInterceptSetCallbacks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006E,
        name: "NetDll_XnpEthernetInterceptXmit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x006F,
        name: "NetDll_XnpEthernetInterceptRecv",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0070,
        name: "NetDll_XnpLogonGetStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0071,
        name: "NetDll_XnpLogonGetQFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0072,
        name: "NetDll_XnpLogonSetQFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0073,
        name: "NetDll_XnpLogonSetQEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0074,
        name: "NetDll_XnpLogonClearQEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0075,
        name: "NetDll_XnpLogonGetQVals",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0076,
        name: "NetDll_XnpLogonSetQVals",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0077,
        name: "NetDll_XnpLogonSetPState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0078,
        name: "NetDll_XnpGetVlanXboxName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0079,
        name: "NetDll_XnpSetVlanXboxName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007A,
        name: "NetDll_XnpGetActiveSocketList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007B,
        name: "NetDll_XnpNoteSystemTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007C,
        name: "NetDll_XnpRegisterKeyForCallerType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007D,
        name: "NetDll_XnpUnregisterKeyForCallerType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007E,
        name: "NetDll_XnpLogonGetChallenge",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x007F,
        name: "NetDll_XnpLogonClearChallenge",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0080,
        name: "NetDll_XnpLogonSetChallengeResponse",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0081,
        name: "NetDll_XnpGetSecAssocList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0082,
        name: "NetDll_XnpGetKeyList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0083,
        name: "NetDll_XnpGetQosLookupList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0084,
        name: "NetDll_XnpPersistTitleState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0085,
        name: "NetDll_XnpReplaceKeyForCallerType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0086,
        name: "NetDll_XnpEthernetInterceptSetExtendedReceiveCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0087,
        name: "NetDll_XnpQosHistoryLoad",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0088,
        name: "NetDll_XnpQosHistorySaveMeasurements",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0089,
        name: "NetDll_XnpQosHistoryGetEntries",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008A,
        name: "NetDll_XnpQosHistoryGetAggregateMeasurement",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008B,
        name: "NetDll_XnpToolSetCallbacks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008C,
        name: "NetDll_XnpToolIpProxyInject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008D,
        name: "NetDll_XnpUpdateConfigParams",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008E,
        name: "NetDll_XnpEthernetInterceptXmitAsIp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x008F,
        name: "NetDll_XnpConfigUPnPPortAndExternalAddr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0097,
        name: "NetDll_XmlDownloadStart",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0098,
        name: "NetDll_XmlDownloadContinue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0099,
        name: "NetDll_XmlDownloadStop",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x009A,
        name: "NetDll_XmlDownloadGetParseTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x009B,
        name: "NetDll_XmlDownloadGetReceivedDataSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C6,
        name: "XnpGetXwppMemoryLogSnapshot",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C7,
        name: "XnpGetXwppRuntimeFilter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00C9,
        name: "NetDll_XHttpStartup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CA,
        name: "NetDll_XHttpShutdown",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CB,
        name: "NetDll_XHttpOpen",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CC,
        name: "NetDll_XHttpCloseHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CD,
        name: "NetDll_XHttpConnect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CE,
        name: "NetDll_XHttpSetStatusCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00CF,
        name: "NetDll_XHttpOpenRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D0,
        name: "NetDll_XHttpOpenRequestUsingMemory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D1,
        name: "NetDll_XHttpSendRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D2,
        name: "NetDll_XHttpReceiveResponse",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D3,
        name: "NetDll_XHttpQueryHeaders",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D4,
        name: "NetDll_XHttpReadData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D5,
        name: "NetDll_XHttpWriteData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D6,
        name: "NetDll_XHttpQueryOption",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D7,
        name: "NetDll_XHttpSetOption",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D8,
        name: "NetDll_XHttpDoWork",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00D9,
        name: "NetDll_XHttpSetCredentials",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DA,
        name: "NetDll_XHttpQueryAuthSchemes",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DB,
        name: "NetDll_XHttpCrackUrlW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DC,
        name: "NetDll_XHttpCrackUrl",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DD,
        name: "NetDll_XHttpCreateUrl",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DE,
        name: "NetDll_XHttpCreateUrlW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00DF,
        name: "NetDll_XHttpResetPerfCounters",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00E0,
        name: "NetDll_XHttpGetPerfCounters",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FB,
        name: "NetDll_UpnpStartup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FC,
        name: "NetDll_UpnpCleanup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FD,
        name: "NetDll_UpnpSearchCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FE,
        name: "NetDll_UpnpSearchGetDevices",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x00FF,
        name: "NetDll_UpnpDescribeCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0100,
        name: "NetDll_UpnpDescribeGetResults",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0101,
        name: "NetDll_UpnpActionCalculateWorkBufferSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0102,
        name: "NetDll_UpnpActionCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0103,
        name: "NetDll_UpnpActionGetResults",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0104,
        name: "NetDll_UpnpEventCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0105,
        name: "NetDll_UpnpEventGetCurrentState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0106,
        name: "NetDll_UpnpEventUnsubscribe",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0107,
        name: "NetDll_UpnpDoWork",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0108,
        name: "NetDll_UpnpCloseHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x012D,
        name: "XNetLogonGetLoggedOnUsers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x012E,
        name: "XNetLogonGetNatType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x012F,
        name: "XNetLogonTaskStart",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0130,
        name: "XNetLogonTaskClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0131,
        name: "XNetLogonTaskContinue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0132,
        name: "XNetLogonGetServiceInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0133,
        name: "XNetLogonGetUserPrivileges",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0134,
        name: "XNetLogonSetConsoleCertificate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0135,
        name: "XNetLogonGetMachineID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0136,
        name: "XNetLogonGetTitleID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0137,
        name: "XNetLogonGetTitleVersion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0138,
        name: "XNetLogonGetServiceNetworkID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0139,
        name: "XNetLogonGetDnsString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013A,
        name: "XNetLogonSetTitleID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013B,
        name: "XNetLogonGetExtendedStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013C,
        name: "XNetLogonClearTicketCaches",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013D,
        name: "XNetLogonInitOverrideInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013E,
        name: "XNetLogonGetLastUPnPStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x013F,
        name: "XNetLogonGetFlowToken",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0140,
        name: "XNetLogonGetTicketOpt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0141,
        name: "XNetLogonSetTicketOpt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0142,
        name: "XNetLogonGetState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0190,
        name: "XamInputGetCapabilities",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0191,
        name: "XamInputGetState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0192,
        name: "XamInputSetState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0193,
        name: "XamInputGetKeystroke",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0194,
        name: "XamInputEnableAutobind",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0195,
        name: "XamInputRawState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0196,
        name: "XamEnableSystemAppInput",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0197,
        name: "XamInputGetDeviceStats",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0198,
        name: "XamInputGetKeystrokeEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0199,
        name: "XamInputGetKeystrokeHud",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019A,
        name: "XamInputSetLayoutKeyboard",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019B,
        name: "XamInputToggleKeyLocks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019C,
        name: "XamInputResetLayoutKeyboard",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019D,
        name: "XamInputGetKeystrokeHudEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019E,
        name: "XamInputSetKeyboardTranslationHud",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x019F,
        name: "XamSetInactivityTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A0,
        name: "XamEnableInactivityProcessing",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A1,
        name: "XamResetInactivity",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A2,
        name: "XamSetInactivityTimeFromConfig",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A3,
        name: "XamLoaderGetMediaInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A4,
        name: "XamLoaderLaunchTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A5,
        name: "XamLoaderLaunchTitleEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A6,
        name: "XamLoaderSetLaunchData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A7,
        name: "XamLoaderGetLaunchDataSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A8,
        name: "XamLoaderGetLaunchData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01A9,
        name: "XamLoaderTerminateTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AA,
        name: "XamLoaderGetDvdTrayState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AB,
        name: "XamLoaderGetGameInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AC,
        name: "XamLoaderLaunchTitleOnDvd",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AD,
        name: "XamLoaderSetSpindleSpeed",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AE,
        name: "XamTaskCreateQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01AF,
        name: "XamTaskSchedule",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B0,
        name: "XamTaskReschedule",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B1,
        name: "XamTaskCloseHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B2,
        name: "XamTaskCancel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B3,
        name: "XamTaskShouldExit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B4,
        name: "XamTaskWaitOnCompletion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B5,
        name: "XamTaskModify",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B6,
        name: "XamTaskGetCurrentTask",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B7,
        name: "XamTaskGetAttributes",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B8,
        name: "XamExecutingOnBehalfOfTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01B9,
        name: "XamInputSendStayAliveRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BA,
        name: "XamInputGetUserVibrationLevel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BB,
        name: "XamIsSystemTitleId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BC,
        name: "XamLoaderIsTitleTerminatePending",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BD,
        name: "XamInputSetTextMessengerIndicator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BE,
        name: "XamLoaderGetPriorTitleId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01BF,
        name: "XamIsXbox1TitleId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C0,
        name: "XamInputSetKeyLocks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C1,
        name: "XamInputGetKeyLocks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C2,
        name: "XamTaskGetStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C3,
        name: "XamGetRootObj",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C4,
        name: "XamDevAuthSetFault",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C5,
        name: "XamGetDefaultSystemImage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C6,
        name: "XamGetWCNConfigFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C7,
        name: "XamSetPowerMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C8,
        name: "XamExecuteChallenge",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01C9,
        name: "XamGetDefaultImage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CA,
        name: "XamMuteSound",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CB,
        name: "XamGetOnlineSchema",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CC,
        name: "XamSetDashContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CD,
        name: "XamGetDashContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CE,
        name: "XamIsCurrentTitleDash",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01CF,
        name: "XamGetCurrentTitleId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D0,
        name: "XamSetCurrentTitleDash",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D1,
        name: "XamAllocHeapFreeSpace",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D2,
        name: "XamSetDashContextEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D3,
        name: "XamGetDashContextEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D4,
        name: "XamSetHudContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D5,
        name: "XamGetHudContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D6,
        name: "XCustomGetBannerImage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D7,
        name: "Refresh",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D8,
        name: "XCustomSetAction",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01D9,
        name: "XCustomGetLastActionPress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DA,
        name: "XCustomSetDynamicActions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DB,
        name: "XCustomBroadcastActionEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DC,
        name: "XCustomGetLastActionPressEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DD,
        name: "XCustomRegisterDynamicActions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DE,
        name: "XCustomUnregisterDynamicActions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01DF,
        name: "XCustomGetCurrentGamercard",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E0,
        name: "XamDbgPrint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E1,
        name: "XamDbgSetOutputLevel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E2,
        name: "XamDbgSetBreakLevel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E3,
        name: "XamLoaderGetMediaInfoEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E4,
        name: "XamLoaderSetGameInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E5,
        name: "XamFormatMessage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E6,
        name: "XamUniSortCmpString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E7,
        name: "XamFormatTimeString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E8,
        name: "XamFormatDateString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01E9,
        name: "XamGetLocaleDateFormat",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01EA,
        name: "XamAlloc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01EB,
        name: "XamAllocEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01EC,
        name: "XamFree",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01ED,
        name: "XamAllocSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01EE,
        name: "XamAllocMountIPTVHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01EF,
        name: "XamAllocUnmountIPTVHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F0,
        name: "XamAllocFreeIPTVHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F1,
        name: "XamDeviceRemap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F2,
        name: "XamLoaderGetClearCache",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F3,
        name: "XamLoaderSetClearCache",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F4,
        name: "XMsgInProcessCall",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F5,
        name: "XMsgCompleteIORequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F6,
        name: "XMsgSystemProcessCall",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F7,
        name: "XMsgStartIORequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F8,
        name: "XMsgCancelIORequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01F9,
        name: "XMsgAcquireAsyncMessageFromOverlapped",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FA,
        name: "XMsgReleaseAsyncMessageToOverlapped",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FB,
        name: "XamGetOverlappedResult",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FC,
        name: "XMsgStartIORequestEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FD,
        name: "XamAppAllocateInterappWorkspace",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FE,
        name: "XamAppGetInterappWorkspace",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x01FF,
        name: "XamAppFreeInterappWorkspace",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0200,
        name: "XamFeatureEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0201,
        name: "XamFeatureEnforceImageBudget",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0202,
        name: "XamFeatureSetMask",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0203,
        name: "XamFeatureEnableDisable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0204,
        name: "XuiControlSetItemAssociation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0205,
        name: "XamGetTitleGlobalStorageValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0206,
        name: "XamSetTitleGlobalStorageValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0207,
        name: "XamUserValidateAvatarManifest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0208,
        name: "XamUserGetDeviceContext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0209,
        name: "XamUserLookupDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020A,
        name: "XamUserGetXUID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020B,
        name: "XamUserLogon",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020C,
        name: "XamUserGetGamerTag",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020D,
        name: "XamUserGetUserIndexMask",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020E,
        name: "XamUserGetName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x020F,
        name: "XamLookupCommonStringByIndex",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0210,
        name: "XamUserGetSigninState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0211,
        name: "XamUserGetIndexFromXUID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0212,
        name: "XamUserCheckPrivilege",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0213,
        name: "XamUserAreUsersFriends",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0214,
        name: "XamSetUserPresetPresenceState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0215,
        name: "XamGetUserPresetPresenceState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0216,
        name: "XamUserGetUserFlagsFromXUID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0217,
        name: "XamUserGetMembershipTierFromXUID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0218,
        name: "XamUserGetOnlineCountryFromXUID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0219,
        name: "XamUserReadProfileSettings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021A,
        name: "XamUserWriteProfileSettings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021B,
        name: "XamUserGetMembershipTier",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021C,
        name: "XamUserGetUserFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021D,
        name: "XamUserGetRequestedUserIndexMask",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021E,
        name: "XamUserIsGuest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x021F,
        name: "XamUserProfileSync",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0220,
        name: "XamUserFlushLogonQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0221,
        name: "XamUserIsOnlineEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0222,
        name: "XamUserGetCachedUserFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0223,
        name: "XamAreMixedAccountsSignedIn",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0224,
        name: "XamUserLogonEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0225,
        name: "XamSetUserShowMessengerFriends",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0226,
        name: "XamGetUserShowMessengerFriends",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0227,
        name: "XamUserGetSigninInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0228,
        name: "XamUserIsPartial",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0229,
        name: "XamUserGetOnlineLanguageFromXUID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022A,
        name: "XamUserReadProfileSettingsEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022B,
        name: "XamSystemUpdaterLogon",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022C,
        name: "XamUserGetUsersMissingAvatars",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022D,
        name: "XamIsChildAccountSignedIn",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022E,
        name: "XamUserPrefetchProfileSettings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x022F,
        name: "XamUserInvalidateProfileSetting",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0230,
        name: "XamProfileCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0231,
        name: "XamProfileCreateEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0232,
        name: "XamProfileEnumerate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0233,
        name: "XamProfileDelete",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0234,
        name: "XamProfileGetCreationStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0235,
        name: "XamProfileFindAccount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0236,
        name: "XamProfileRenameAccount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0237,
        name: "XamProfileOpen",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0238,
        name: "XamProfileClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0239,
        name: "XamProfileSaveAccountInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023A,
        name: "XamProfileLoadAccountInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023B,
        name: "XamProfileRecoverTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023C,
        name: "XamProfileSaveWindowsLiveCredentials",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023D,
        name: "XamProfileLoadWindowsLiveCredentials",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023E,
        name: "XamProfileIsSaveWindowsLiveCredsEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x023F,
        name: "XamProfileSetSaveWindowsLiveCredsEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0240,
        name: "XamSetProfileReadTestHook",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0241,
        name: "XamProfileGetLastSync",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0242,
        name: "XamAccountRecoveryRecoverTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0243,
        name: "XamProfileControlPec",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0244,
        name: "XamAppLoad",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0245,
        name: "XamAppUnloadSelf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0246,
        name: "XamAppUnloadStack",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0247,
        name: "XamSendMessageToLoadedApps",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0248,
        name: "XamAppRequestLoad",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0249,
        name: "XamAppUnrequestLoad",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024A,
        name: "XamNavigate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024B,
        name: "XamRegisterSysApp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024C,
        name: "XamUnregisterSysApp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024D,
        name: "XamAppReinitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024E,
        name: "XamCreateEnumeratorHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x024F,
        name: "XamGetPrivateEnumStructureFromHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0250,
        name: "XamEnumerate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0251,
        name: "XamLoadSysApp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0252,
        name: "XamUnloadSysApp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0253,
        name: "XamReloadSysApp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0254,
        name: "XamAppLoadPass2SysApps",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0255,
        name: "XamProfileGetLiveLegalLocale",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0256,
        name: "XamUserIsParentalControlled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0257,
        name: "XamContentLaunchImageFromFileInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0258,
        name: "XamContentCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0259,
        name: "XamContentCreateEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025A,
        name: "XamContentClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025B,
        name: "XamContentDelete",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025C,
        name: "XamContentCreateEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025D,
        name: "XamContentCreateDeviceEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025E,
        name: "XamContentGetDeviceData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x025F,
        name: "XamContentGetDeviceName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0260,
        name: "XamContentSetThumbnail",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0261,
        name: "XamContentGetThumbnail",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0262,
        name: "XamContentGetCreator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0263,
        name: "XamContentLaunchImage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0264,
        name: "XamContentGetAttributes",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0265,
        name: "XamContentGetDeviceState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0266,
        name: "XamContentGetLicenseMask",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0267,
        name: "XamContentFlush",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0268,
        name: "XamContentResolve",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0269,
        name: "XamContentOpenFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x026A,
        name: "XamContentInstall",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x026B,
        name: "XamContentLockUnlockPackageHeaders",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x026C,
        name: "XamContentCopyInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x026D,
        name: "XamContentMoveInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x026E,
        name: "XamContentGetMetaDataInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x026F,
        name: "XamContentCreateEnumeratorInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0270,
        name: "XamContentDeleteInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0271,
        name: "XamContentCreateInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0272,
        name: "XamContentSetThumbnailInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0273,
        name: "XamContentLaunchImageInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0274,
        name: "XamContentWritePackageHeader",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0275,
        name: "XamContentDismountAndClosePackage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0276,
        name: "XamContentResolveInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0277,
        name: "XamContentGetAttributesInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0278,
        name: "XamContentOpenFileInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0279,
        name: "XamContentAggregateCreateEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027A,
        name: "XamContentCreateAndMountPackage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027B,
        name: "XamContentOpenPackageFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027C,
        name: "XamContentMountPackage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027D,
        name: "XamContentFlushPackage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027E,
        name: "XamContentClosePackageFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x027F,
        name: "XamContentDuplicateFileHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0280,
        name: "XamGetExecutionId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0281,
        name: "XamGetGameRatings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0282,
        name: "XamGetSystemVersion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0283,
        name: "XamContentGetLocalizedString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0284,
        name: "XamContentGetDefaultDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0285,
        name: "XamContentInstallInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0286,
        name: "XamContentSetMediaMetaDataInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0287,
        name: "XamContentGetDeviceSerialNumber",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0288,
        name: "XamContentGetMountedPackageByRootName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0289,
        name: "XamContentRegisterChangeCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028A,
        name: "XamNotifyCreateListener",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028B,
        name: "XNotifyGetNext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028C,
        name: "XNotifyPositionUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028D,
        name: "XNotifyDelayUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028E,
        name: "XNotifyBroadcast",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x028F,
        name: "XNotifyRegisterArea",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0290,
        name: "XNotifyQueueUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0291,
        name: "XamNotifyCreateListenerInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0292,
        name: "XNotifyUISetOptions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0293,
        name: "XNotifyUIGetOptions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0294,
        name: "XamContentLaunchImageInternalEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0295,
        name: "XamShutdown",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0296,
        name: "XamAllocDevkitHeapAvailable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0297,
        name: "XamNotifyCreateListenerRangeInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0298,
        name: "XNotifyQueueUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0299,
        name: "XamAppRequestLoadEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029A,
        name: "XuiPNGTextureLoader",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029B,
        name: "XuiRenderGetXuiDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029C,
        name: "XuiDefault_False",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029D,
        name: "XamUserGetReportingInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029E,
        name: "XamUpdateStart",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x029F,
        name: "XamUpdateGetProgress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A0,
        name: "XamUpdateGetExtenderInstance",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A1,
        name: "XamUpdateFinish",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A2,
        name: "XamUpdateAttachExtenderInstance",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A3,
        name: "XamUpdateAllocateExtenderBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A4,
        name: "XamRestartTitleLoadAfterUpdate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A5,
        name: "XamUIThreadDisableFontPatching",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A6,
        name: "XamUpdateGetBaseSystemVersion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A7,
        name: "XamUpdateGetCurrentSystemVersion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A8,
        name: "XamUIThreadEnableFontPatching",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02A9,
        name: "XamTerminateTitleForUpdate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02AA,
        name: "XamSystemUpdateInstallLocal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02AB,
        name: "XamUpdateChainPass3FromPass2",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02AD,
        name: "XamInputGetCapabilitiesEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02AE,
        name: "XamUserIsUnsafeProgrammingAllowed",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02AF,
        name: "XamDevAuthSetFaultEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B0,
        name: "XamUpdateGetData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B1,
        name: "XamCacheIntegrityCheck",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B2,
        name: "XamCacheStoreFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B3,
        name: "XamCacheFetchFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B4,
        name: "XamCacheOpenFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B5,
        name: "XamCacheCloseFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B6,
        name: "XamGetCachedTitleName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B7,
        name: "XamCacheReset",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B8,
        name: "XamGetCachedGamerTag",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02B9,
        name: "XamGetCachedGamerTagW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BA,
        name: "XamCacheDeleteFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BB,
        name: "XamCacheRenameFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BC,
        name: "XamShowSigninUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BD,
        name: "XamShowSigninUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BE,
        name: "XamShowSigninUIp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02BF,
        name: "XamShowFriendsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C0,
        name: "XamShowMessagesUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C1,
        name: "XamShowKeyboardUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C2,
        name: "XamShowQuickChatUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C3,
        name: "XamShowVoiceMailUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C4,
        name: "XamShowGamerCardUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C5,
        name: "XamShowAchievementsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C6,
        name: "XamShowPlayerReviewUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C7,
        name: "XamShowMarketplaceUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C8,
        name: "XamShowPlayersUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02C9,
        name: "XamShowUpdaterUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CA,
        name: "XamShowMessageBoxUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CB,
        name: "XamShowDeviceSelectorUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CC,
        name: "XamShowMessageComposeUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CD,
        name: "XamShowGameInviteUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CE,
        name: "XamShowFriendRequestUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02CF,
        name: "XamShowCreateProfileUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D0,
        name: "XamShowGamesUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D1,
        name: "XamShowLiveSignupUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D2,
        name: "XamShowFriendsUIp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D3,
        name: "XamShowComplaintUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D4,
        name: "XamShowReputationUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D5,
        name: "XamShowGamerCardUIForXUID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D6,
        name: "XamShowForcedNameChangeUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D7,
        name: "XamShowLiveUpsellUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D8,
        name: "XamShowPasscodeVerifyUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02D9,
        name: "XamShowDirtyDiscErrorUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02DA,
        name: "XamShowSignupCreditCardUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02DB,
        name: "XamShowPrivateChatInviteUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02DC,
        name: "XamShowMessageBoxUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02DD,
        name: "XamShowRecentMessageUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02DE,
        name: "XamShowRecentMessageUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02DF,
        name: "XamShowMessagesUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E0,
        name: "XamShowAchievementDetailsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E1,
        name: "XamShowPersonalizationUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E2,
        name: "XamShowChangeGamerTileUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E3,
        name: "XamShowVoiceSettingsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E4,
        name: "XamShowVideoChatInviteUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E5,
        name: "XamShowCustomMessageComposeUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E6,
        name: "XamShowCustomPlayerListUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E7,
        name: "XamShowMarketplaceDownloadItemsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E8,
        name: "XamShowMarketplaceUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02E9,
        name: "XamShowMessageBox",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02EA,
        name: "XamIsSysUiInvokedByXenonButton",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02EB,
        name: "XamIsSysUiInvokedByTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02EC,
        name: "XamIsUIActive",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02ED,
        name: "XamSysUiDisableAutoClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02EE,
        name: "XamUserCreateAchievementEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02EF,
        name: "XamReadTile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F0,
        name: "XamWriteGamerTile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F1,
        name: "XamWriteTile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F2,
        name: "XamReadImage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F3,
        name: "XamUserCreateTitlesPlayedEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F4,
        name: "XamDecompressPNGToTexture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F5,
        name: "XamReadTileToTexture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F6,
        name: "XamReadString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F7,
        name: "XamUserCreateStatsEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F8,
        name: "XamPrepareGamerTiles",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02F9,
        name: "XamClearTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FA,
        name: "XamReadStrings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FB,
        name: "XamWriteGamerTileEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FC,
        name: "XamReadTileEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FD,
        name: "XamReadTileToTextureEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FE,
        name: "XamShowMessengerUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x02FF,
        name: "XamShowKeyboardUIMessenger",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0300,
        name: "XamShowLiveUpsellUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0301,
        name: "XamShowJoinSessionInProgressUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0302,
        name: "XamShowGraduateUserUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0303,
        name: "XamShowGamerCardUIForXUIDp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0304,
        name: "XamShowGuideUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0305,
        name: "XamShowPartyUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0306,
        name: "XamShowPartyInviteUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0307,
        name: "XamUserAddRecentPlayer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0308,
        name: "XamUserUpdateRecentPlayer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0309,
        name: "XamUserCreatePlayerEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030A,
        name: "XamParseGamerTileKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030B,
        name: "XamShowCommunitySessionsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030C,
        name: "XamVoiceCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030D,
        name: "XamVoiceHeadsetPresent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030E,
        name: "XamVoiceSubmitPacket",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x030F,
        name: "XamVoiceClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0310,
        name: "XamVoiceGetBatteryStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0311,
        name: "Refresh_",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0312,
        name: "Refresh_0",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0313,
        name: "XamShowJoinSessionByIdInProgressUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0314,
        name: "XamShowPartyJoinInProgressUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0315,
        name: "XamBuildSharedSystemResourceLocator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0316,
        name: "XamSessionCreateHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0317,
        name: "XamSessionRefObjByHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0318,
        name: "XamVoiceGetMicArrayStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0319,
        name: "XamVoiceSetAudioCaptureRoutine",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031A,
        name: "XamVoiceGetDirectionalData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031B,
        name: "XamBuildResourceLocator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031C,
        name: "XamBuildLegacySystemResourceLocator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031D,
        name: "XamBuildGamercardResourceLocator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031E,
        name: "XamBuildDynamicResourceLocator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x031F,
        name: "XamBuildXamResourceLocator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0320,
        name: "XuiAnimRun",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0321,
        name: "XuiApplyLocale",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0322,
        name: "XuiBubbleMessage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0323,
        name: "XuiControlIsBackButton",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0324,
        name: "XuiControlIsNavButton",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0325,
        name: "XuiCreateObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0326,
        name: "XuiDestroyObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0327,
        name: "XuiDynamicCast",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0328,
        name: "XuiElementAddChild",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0329,
        name: "XuiElementFindNamedFrame",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032A,
        name: "XuiElementGetChildById",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032B,
        name: "XuiElementGetFirstChild",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032C,
        name: "XuiElementGetFocus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032D,
        name: "XuiElementGetFocusUser",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032E,
        name: "XuiElementGetId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x032F,
        name: "XuiElementGetLastChild",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0330,
        name: "XuiElementGetNext",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0331,
        name: "XuiElementGetParent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0332,
        name: "XuiElementGetUserFocus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0333,
        name: "XuiElementInitFocus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0334,
        name: "XuiElementInitUserFocus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0335,
        name: "XuiElementPlayTimeline",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0336,
        name: "XuiElementSetBounds",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0337,
        name: "XuiElementSetFocus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0338,
        name: "XuiElementSetUserFocus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0339,
        name: "XuiElementTreeGetFocus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033A,
        name: "XuiFindClass",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033B,
        name: "XuiFreeStringTable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033C,
        name: "XuiGetBaseObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033D,
        name: "XuiGetClass",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033E,
        name: "XuiGetObjectClass",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x033F,
        name: "XuiGetOuter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0340,
        name: "XuiInit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0341,
        name: "XuiLoadFromBinary",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0342,
        name: "XuiLoadStringTableFromFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0343,
        name: "XuiVisualGetBasePath",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0344,
        name: "XuiLookupStringTable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0345,
        name: "XuiNavButtonGetPressPath",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0346,
        name: "XuiObjectFromHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0347,
        name: "XuiObjectGetProperty",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0348,
        name: "XuiObjectGetPropertyId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0349,
        name: "XuiProcessInput",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034A,
        name: "XuiRegisterClass",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034B,
        name: "XuiRenderBegin",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034C,
        name: "XuiRenderCreateDC",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034D,
        name: "XuiRenderDCDeviceChanged",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034E,
        name: "XuiRenderDestroyDC",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x034F,
        name: "XuiRenderEnd",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0350,
        name: "XuiRenderGetBackBufferSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0351,
        name: "XuiRenderInit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0352,
        name: "XuiRenderInitShared",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0353,
        name: "XuiRenderPresent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0354,
        name: "XuiRenderSetViewTransform",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0355,
        name: "XuiRenderUninit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0356,
        name: "XamShowNuiGuideUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0357,
        name: "XuiSceneCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0358,
        name: "XuiSceneNavigateBack",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0359,
        name: "XuiSceneNavigateFirst",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035A,
        name: "XuiSceneNavigateForward",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035B,
        name: "XuiScenePlayBackFromTransition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035C,
        name: "XuiScenePlayBackToTransition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035D,
        name: "XuiScenePlayFromTransition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035E,
        name: "XuiScenePlayToTransition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x035F,
        name: "XuiSendMessage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0360,
        name: "XuiSetLocale",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0361,
        name: "XuiUninit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0362,
        name: "XuiUnregisterClass",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0363,
        name: "XuiTextElementSetText",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0364,
        name: "XuiSetTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0365,
        name: "XuiTimersRun",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0366,
        name: "XuiTextElementGetText",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0367,
        name: "XuiVisualSetBasePath",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0368,
        name: "XuiHandleIsValid",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0369,
        name: "XuiAlloc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036A,
        name: "XuiFree",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036B,
        name: "XuiDefault_True",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036C,
        name: "XuiDefault_EmptyString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036D,
        name: "XuiDefault_IntegerZero",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036E,
        name: "XuiCopyString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x036F,
        name: "XuiRealloc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0370,
        name: "XuiControlPlayOptionalVisual",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0371,
        name: "XuiKillTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0372,
        name: "XuiElementEnableInput",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0373,
        name: "XuiElementInputEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0374,
        name: "XuiIsInstanceOf",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0375,
        name: "XuiResourceComposeLocator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0376,
        name: "XuiResourceLocatorIsAbsolute",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0377,
        name: "XuiBroadcastMessage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0378,
        name: "XuiElementDisallowRecursiveTimelineControl",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0379,
        name: "XUIElementPropVal_Construct",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037A,
        name: "XUIElementPropVal_Destruct",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037B,
        name: "XUIElementPropVal_SetString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037C,
        name: "XuiObjectSetProperty",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037D,
        name: "XuiElementGetOpacity",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037E,
        name: "XuiElementSetOpacity",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x037F,
        name: "XuiEditSetTextLimit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0380,
        name: "XuiEditGetTextLimit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0381,
        name: "XuiSliderSetValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0382,
        name: "XuiSliderGetValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0383,
        name: "XuiSliderSetRange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0384,
        name: "XuiElementUnlink",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0385,
        name: "XuiElementInsertChild",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0386,
        name: "XuiSceneNavigateBackToFirst",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0387,
        name: "XuiProgressBarSetRange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0388,
        name: "XuiProgressBarSetValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0389,
        name: "XuiProgressBarGetValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x038A,
        name: "XuiControlAttachVisual",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x038B,
        name: "XuiCreateTextureBrush",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x038C,
        name: "XuiDestroyBrush",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x038D,
        name: "XUIElementPropVal_SetColorFromUint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x038E,
        name: "XuiFigureSetFill",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x038F,
        name: "XuiSliderGetRange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0390,
        name: "XuiFigureSetTexture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0391,
        name: "XuiControlGetItemAssociation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0392,
        name: "XuiResourceLoadAll",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0393,
        name: "XuiImageElementSetImagePath",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0394,
        name: "XuiImageElementGetImagePath",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0395,
        name: "XuiControlGetVisual",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0396,
        name: "XuiControlGetNavigation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0397,
        name: "XuiLookupStringTableByIndex",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0398,
        name: "XUIElementPropVal_SetBool",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0399,
        name: "XuiElementHasFocus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039A,
        name: "XUIElementPropVal_SetUint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039B,
        name: "XUIElementPropVal_Clear",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039C,
        name: "XuiEditSetTextFormatInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039D,
        name: "XuiCreateSolidBrush",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039E,
        name: "XuiSceneInterruptTransitions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x039F,
        name: "XuiResourceOpen",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A0,
        name: "XuiResourceRead",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A1,
        name: "XuiResourceClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A2,
        name: "XuiVisualCreateInstance",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A3,
        name: "XuiElementGetTimeline",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A4,
        name: "GetCodecVersion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A5,
        name: "XuiElementIsDescendant",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A6,
        name: "XuiSetMessageFilter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A7,
        name: "XuiAttachTextureBrush",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A8,
        name: "XuiElementBeginRender",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03A9,
        name: "XuiElementEndRender",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03AA,
        name: "XuiDrawShape",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03AB,
        name: "XuiSelectBrushEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03AC,
        name: "XuiFigureGetShape",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03AD,
        name: "XuiFillRect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03AE,
        name: "XuiVec2TransformCoord",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03AF,
        name: "XuiMatrixMultiply",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03B0,
        name: "XuiElementGetXForm",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03B1,
        name: "XuiElementSetPosition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03B2,
        name: "XuiSelectBrush",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03B3,
        name: "XuiElementRenderChildren",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03B4,
        name: "XuiFreeUnusedTextures",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03B5,
        name: "XuiListEnableItemOverride",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03B6,
        name: "XuiListGetDefaultItemSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03B7,
        name: "XuiResourceSeek",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03B8,
        name: "XuiElementDiscardResources",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03B9,
        name: "XuiTabSceneGoto",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03BA,
        name: "XuiTabSceneGetCurrentTab",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03BB,
        name: "XamShowWhatsOnUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03BC,
        name: "XamShowEditProfileUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03BD,
        name: "XamShowStorePickerUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03BE,
        name: "XamShowTermsOfUseUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03BF,
        name: "XamShowJoinPartyUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03C0,
        name: "XamShowWordRegisterUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03C1,
        name: "XamOverrideHudOpenType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03C2,
        name: "XamShowAchievementsUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03C3,
        name: "XamUserGetUserTenure",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03C4,
        name: "XamUserGetSubscriptionType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03C5,
        name: "XamShowGameVoiceChannelUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03C6,
        name: "XamShowAvatarAwardsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03C7,
        name: "XamShowAvatarAwardGamesUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03C8,
        name: "XamShowVideoRichPresenceUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03C9,
        name: "XamHudGetUserIndex",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03CA,
        name: "XGetAudioFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03CB,
        name: "XGetAVPack",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03CC,
        name: "XGetGameRegion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03CD,
        name: "XGetLanguage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03CE,
        name: "XapipGetLocale",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03CF,
        name: "XGetVideoFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03D0,
        name: "XGetVideoStandard",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03D1,
        name: "XGetVideoMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03D2,
        name: "XamGetLanguage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03D3,
        name: "XUITimeline_Run",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03D4,
        name: "XamSetAutomation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03D5,
        name: "XAutomationpBindController",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03D6,
        name: "XAutomationpUnbindController",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03D7,
        name: "XAutomationpInputXenonButton",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03D8,
        name: "XAutomationpInputPress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03D9,
        name: "XAutomationpInputSetState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03DA,
        name: "XamEnableOverdraw",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03DB,
        name: "g_XuiAutomation",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x03DC,
        name: "XamVoiceGetMicArrayAudio",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03DD,
        name: "XampSystemInput",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03DE,
        name: "XamInputControl",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03DF,
        name: "XuiElementGetPosition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03E0,
        name: "XamIsMessageBoxActive",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03E1,
        name: "XamIsBackgroundSceneInTransition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03E2,
        name: "XuiElementTreeHasFocus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03E3,
        name: "XuiFigureClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03E4,
        name: "GamerCardStartup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03E5,
        name: "GamerCardCleanup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03E6,
        name: "GamerCardRegisterControls",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03E7,
        name: "GamerCardUnregisterControls",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03E8,
        name: "RtlFindFirstFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03E9,
        name: "RtlFindNextFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03EA,
        name: "RtlGetModuleFileName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03EB,
        name: "RtlOutputDebugString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03EC,
        name: "RtlRemoveDirectory",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03ED,
        name: "RtlSleep",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03EE,
        name: "RtlGetLastError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03EF,
        name: "RtlSetLastError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03F0,
        name: "RtlSetLastNTError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03F1,
        name: "RtlDebugPrint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03F2,
        name: "RtlDebugError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03F3,
        name: "XDebugWarning",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03F4,
        name: "RtlDebugTrace",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03F5,
        name: "RtlDebugEntry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03F6,
        name: "RtlDebugExit",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03F7,
        name: "RtlGetAttributesOnHeapAlloc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03F8,
        name: "RtlSetAttributesOnHeapAlloc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03F9,
        name: "XuiFigureSetShape",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03FA,
        name: "RtlCreateHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03FB,
        name: "RtlDestroyHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03FC,
        name: "RtlAllocateHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03FD,
        name: "RtlAllocateHeapSlowly",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03FE,
        name: "RtlReAllocateHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x03FF,
        name: "RtlFreeHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0400,
        name: "RtlFreeHeapSlowly",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0401,
        name: "RtlSizeHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0402,
        name: "RtlZeroHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0403,
        name: "RtlDebugWalkHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0404,
        name: "RtlWalkHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0405,
        name: "RtlLockHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0406,
        name: "RtlUnlockHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0407,
        name: "RtlValidateHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0408,
        name: "RtlDebugCompactHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0409,
        name: "RtlCompactHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x040A,
        name: "XamAppSetTestOption",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x040B,
        name: "XamAppReportError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x040C,
        name: "XamIsNuiUIActive",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x040D,
        name: "XamVerifyPasscode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x040E,
        name: "OutputDebugStringA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x040F,
        name: "DebugBreak",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0410,
        name: "GetCurrentThreadId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0411,
        name: "XDebugError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0412,
        name: "XDebugWarning_",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0413,
        name: "RtlDebugSetLevel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0414,
        name: "CloseHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0415,
        name: "GetTickCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0416,
        name: "GetLastError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0417,
        name: "SetFilePointer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0418,
        name: "SetFilePointerEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0419,
        name: "SetLastError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x041A,
        name: "MultiByteToWideChar",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x041B,
        name: "WideCharToMultiByte",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x041C,
        name: "ReadFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x041D,
        name: "FlushFileBuffers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x041E,
        name: "WriteFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x041F,
        name: "OutputDebugStringW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0420,
        name: "SetEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0421,
        name: "XapiFormatTimeOut",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0422,
        name: "CreateMutexA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0423,
        name: "OpenMutexA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0424,
        name: "ReleaseMutex",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0425,
        name: "WaitForSingleObject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0426,
        name: "WaitForSingleObjectEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0427,
        name: "GetFileSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0428,
        name: "GetFileSizeEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0429,
        name: "XapiDirectoryInformationToFindData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x042A,
        name: "XapiFormatObjectAttributes",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x042B,
        name: "ResetEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x042C,
        name: "wsprintfA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x042D,
        name: "wsprintfW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x042E,
        name: "GetOverlappedResult",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x042F,
        name: "QueryPerformanceCounter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0430,
        name: "QueryPerformanceFrequency",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0431,
        name: "LocalAlloc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0432,
        name: "LocalFree",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0433,
        name: "RaiseException",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0434,
        name: "RtlUniform",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0435,
        name: "RtlRandom",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0436,
        name: "Sleep",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0437,
        name: "SleepEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0438,
        name: "XMemSet",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0439,
        name: "XRegisterThreadNotifyRoutine",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x043A,
        name: "XGetOverlappedExtendedError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x043B,
        name: "XGetOverlappedResult",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x043C,
        name: "CreateThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x043D,
        name: "ResumeThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x043E,
        name: "ExitThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x043F,
        name: "GetTimeZoneInformation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0440,
        name: "GetSystemTimeAsFileTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0441,
        name: "SystemTimeToFileTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0442,
        name: "FileTimeToSystemTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0443,
        name: "GetSystemTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0444,
        name: "GetLocalTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0445,
        name: "CreateDirectoryA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0446,
        name: "CreateEventA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0447,
        name: "CreateFileA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0448,
        name: "DeleteFileA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0449,
        name: "FindFirstFileA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x044A,
        name: "FindNextFileA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x044B,
        name: "GetFileAttributesA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x044C,
        name: "XamLoaderGetCurrentTitleD3DVersion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x044D,
        name: "GetFileAttributesExA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x044E,
        name: "GetModuleHandleA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x044F,
        name: "GetDiskFreeSpaceExA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0450,
        name: "CopyFileA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0451,
        name: "SetEndOfFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0452,
        name: "XamFamilyAddParentalExemptionToList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0453,
        name: "XamFamilyIsParentalValidationRequired",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0454,
        name: "PIXBeginCapture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0455,
        name: "PIXEndCapture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0456,
        name: "PIXAddCounter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0457,
        name: "PIXGetGPUSlot",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0458,
        name: "SetWaitableTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0459,
        name: "CancelWaitableTimer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x045A,
        name: "CreateWaitableTimerA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x045B,
        name: "DuplicateHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x045C,
        name: "XapipCreateThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x045D,
        name: "lstrcpyA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x045E,
        name: "lstrcpyW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x045F,
        name: "lstrcpynA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0460,
        name: "lstrcpynW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0461,
        name: "lstrcatA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0462,
        name: "lstrcatW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0463,
        name: "lstrlenA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0464,
        name: "lstrlenW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0465,
        name: "IsBadReadPtr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0466,
        name: "IsBadWritePtr",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0467,
        name: "FileTimeToLocalFileTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0468,
        name: "XMemCpy",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0469,
        name: "XMemCpyStreaming",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x046A,
        name: "XamHudSetUserIndex",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x046B,
        name: "XamShowNuiTroubleshooterUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x046C,
        name: "XamTestShowNuiTroubleshooterUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x046D,
        name: "XamShowPasscodeVerifyUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x046E,
        name: "XamShowNuiAchievementsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x046F,
        name: "XamShowNuiCommunitySessionsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0470,
        name: "XamShowNuiDeviceSelectorUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0471,
        name: "XamShowNuiDirtyDiscErrorUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0472,
        name: "XamShowNuiFriendsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0473,
        name: "XamShowNuiGameInviteUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0474,
        name: "XamShowNuiGamerCardUIForXUID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0475,
        name: "XamShowNuiMarketplaceDownloadItemsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0476,
        name: "XamShowNuiMarketplaceUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0477,
        name: "XamShowNuiMessageBoxUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0478,
        name: "XamShowNuiPartyUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0479,
        name: "XamShowNuiFriendRequestUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x047A,
        name: "XamShowNuiSigninUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x047B,
        name: "XamShowNuiControllerRequiredUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x047C,
        name: "XamShowNuiGamesUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x047D,
        name: "XamShowNuiHardwareRequiredUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x047E,
        name: "XamCacheStoreFileByString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x047F,
        name: "XamCacheFetchFileByString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0480,
        name: "XamCacheDeleteFileByString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0481,
        name: "XamGetCachedTitleNameEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0482,
        name: "XamXlfsInitializeUploadQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0483,
        name: "XamXlfsUninitializeUploadQueue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0484,
        name: "XamXlfsMountUploadQueueInstance",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0485,
        name: "XamXlfsUnmountUploadQueueInstance",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0486,
        name: "XamVoiceRecordUserPrivileges",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0487,
        name: "XamXlfsInitializeUploadQueueWithTestHooks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0488,
        name: "XamXlfsNotifyContentDeletion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0489,
        name: "XMemAlloc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x048A,
        name: "XMemFree",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x048B,
        name: "XMemSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x048C,
        name: "XamVoiceSetMicArrayIdleUsers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x048D,
        name: "XamVoiceMuteMicArray",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x048E,
        name: "XamVoiceGetMicArrayUnderrunStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x048F,
        name: "XuiSceneEnableTransitionDependency",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0490,
        name: "XamVoiceGetMicArrayAudioEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0491,
        name: "XamVoiceDisableMicArray",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0492,
        name: "XamUserGetDeviceId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0493,
        name: "XamUpdateEtxLogUpdateTaskStart",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0494,
        name: "XamUpdateEtxLogUpdateTaskSuccess",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0495,
        name: "XamUpdateEtxLogUpdateTaskFailure",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0496,
        name: "XamEtxFlushLogs",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0497,
        name: "XamVoiceIsActiveProcess",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0498,
        name: "XamInactivityGetInactivityInterruptTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0499,
        name: "XamInactivitySetInactivityInterruptTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x049A,
        name: "XamInactivityGetLastActivityTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x049B,
        name: "XamInactivitySetDetectionTaskPeriod",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x049C,
        name: "XamInactivityEnablePowerDown",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x049D,
        name: "XamUpdateGetChainMarker",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x049E,
        name: "XGetVideoCapabilities",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x049F,
        name: "XMsgProcessRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04A0,
        name: "XGetDisplaySize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04A1,
        name: "XamInputNonControllerGetRaw",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04A2,
        name: "XamInputNonControllerSetRaw",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04A3,
        name: "XamVoiceSetMicArrayBeamAngle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04A4,
        name: "XamUserGetAge",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04A5,
        name: "XamUserGetAgeGroup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04A6,
        name: "XamVoiceGetMicArrayFilenameDesc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04A7,
        name: "XamLoaderGetState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04A8,
        name: "XamTaskQueryProperty",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04A9,
        name: "XamGetLocale",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04AA,
        name: "XamQueryTimeZoneInformation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04AB,
        name: "XamSetTimeZoneInformation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04AC,
        name: "XamLaunchURI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04AF,
        name: "XamShowNuiMessagesUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04B0,
        name: "XMPRegisterCodec",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04B1,
        name: "XamNavigateBack",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04B2,
        name: "XamPushBackURI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04B3,
        name: "XamUserOverrideDeviceBindings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04B4,
        name: "XamUserOverrideBindingCallbacks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04B5,
        name: "XamUserOverrideUserInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04B6,
        name: "XamUserContentRestrictionGetFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04B7,
        name: "XamUserContentRestrictionGetRating",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04B8,
        name: "XamUserContentRestrictionCheckAccess",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04B9,
        name: "XamShowFitnessBodyProfileUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04BA,
        name: "XamFitnessAddBodyProfileRecord",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04BB,
        name: "XamFamilyGetMembers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04BC,
        name: "XampXAuthStartup",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04BD,
        name: "XampXAuthShutdown",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04BE,
        name: "XamGetToken",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04BF,
        name: "XamFreeToken",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04C0,
        name: "XamGetAppliesTo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04C1,
        name: "XamFitnessClearBodyProfileRecords",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04C2,
        name: "XamFitnessGetCurrentBodyProfileRecord",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04C3,
        name: "XamFitnessGetAllBodyProfileRecords",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04C4,
        name: "XamFitnessGetAllTitleSummaries",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04C5,
        name: "XamFitnessGetOverallSummary",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04C6,
        name: "XamFitnessAddFitnessEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04C7,
        name: "XamLrcGetInput",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04C8,
        name: "XamLrcGetInputWithSeek",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04C9,
        name: "XamLrcSetMediaState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04CA,
        name: "XamPixSetDirtyCounters",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04CB,
        name: "XamFitnessCreateFitnessEventEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04CC,
        name: "XamFitnessInitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04CD,
        name: "XamRequestToken",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04CE,
        name: "XamResolveURI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04CF,
        name: "XamContentGetOnlineCreator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04D0,
        name: "XamShowBrandedKeyboardUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04D1,
        name: "XamBackgroundDownloadNetworkStorageEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04D2,
        name: "XamBackgroundDownloadNetworkStorageIsEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04D3,
        name: "XamShowNuiJoinSessionInProgressUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04D4,
        name: "XamBase64Decode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04D5,
        name: "XamCertDecode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04D6,
        name: "XamCertDecodeRsaPublicKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04D7,
        name: "XamCertValidateStruct",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04D8,
        name: "XamFitnessConvertByteMetToFloatMet",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04D9,
        name: "XamXgiBlobTrackerSetMockInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04DA,
        name: "XamFitnessMsgTimeToSystemTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04DB,
        name: "XamFitnessSystemTimeToMsgTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04DC,
        name: "XamShowFitnessWarnAboutPrivacyUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04DD,
        name: "XamShowFitnessWarnAboutTimeUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04DE,
        name: "XamFitnessUnInitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04DF,
        name: "XamBackgroundDownloadNetworkStorageOnContentChange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04E0,
        name: "XamLiveBaseConfigureInMemoryMockResponse",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04E1,
        name: "InjectConnectionServerNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04E2,
        name: "XamFitnessConvertFloatMetToByteMet",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04E3,
        name: "XamGetGamerTileKeyFromGamertag",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04E4,
        name: "XamBackgroundDownloadNetworkStorageRegisterChangeCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04E5,
        name: "XamFindOrCreateInternalPassportAccount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04E6,
        name: "XOnlinepFriendsRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04E7,
        name: "XOnlinepFriendsAcceptRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04E8,
        name: "XOnlinepFriendsRejectRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04E9,
        name: "XOnlinepFriendsRemove",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04EA,
        name: "XFriendsCreateEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04EB,
        name: "XamBackgroundDownloadNetworkStorageIsRunning",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04EC,
        name: "XamCertGetSerialNumber",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04ED,
        name: "XamShowOptionsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04EE,
        name: "XampXAuthGetTitleBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04EF,
        name: "XamGetSTSTokenCache",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04F0,
        name: "XamUserGetOnlineXUIDFromOfflineXUID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04F1,
        name: "XamIsUserUsingMetricSystem",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04F2,
        name: "XamShowNuiVideoRichPresenceUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04F3,
        name: "XamAppAllocateInterappWorkspaceEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04F4,
        name: "XampKioskSetTestMock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04F5,
        name: "XamNetworkStatusGetInformation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04F6,
        name: "XamNetworkStatusAddAddress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04F7,
        name: "XamUserReadUserPreference",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04F8,
        name: "XamUserWriteUserPreference",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04F9,
        name: "XamShowFitnessClearUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04FA,
        name: "XamFitnessClearAll",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04FB,
        name: "XamFitnessGetPrivacySettings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04FC,
        name: "XamWaitForNSAL",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04FD,
        name: "XamMarkInternalAccountTrustedOnConsole",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04FE,
        name: "XamBackgroundDownloadNetworkStorageGetProgress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x04FF,
        name: "XamCopyFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0500,
        name: "XamMoveFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0501,
        name: "XamDeleteFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0502,
        name: "XamUserOverrideGlobalState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0503,
        name: "XamGetAdaptersCollection",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0504,
        name: "XampKioskIsSimulationMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0505,
        name: "XamIsUIThread",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0506,
        name: "XamInputSendXenonButtonPress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0507,
        name: "XamDebugGetURISchemeCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0508,
        name: "XamDebugGetURISchemeInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0509,
        name: "XamGetOnlineCountryFromLocale",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x050A,
        name: "XTestOnlineIsConnectedToLive",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x050B,
        name: "XamGetConsoleFriendlyName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x050C,
        name: "XamSetConsoleFriendlyName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x050D,
        name: "XamGetCountry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x050E,
        name: "XamPackageManagerGetFilePathW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x050F,
        name: "XamGetCurrentDemand",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0510,
        name: "XamCompleteDemand",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0511,
        name: "XamDemand",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0512,
        name: "XamFormatSystemDateString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0513,
        name: "XamDebugGetBackURI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0514,
        name: "XamIsCurrentTitleIptv",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0515,
        name: "XamIsIptvEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0516,
        name: "XamIsDvrRecording",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0517,
        name: "XamIptvUninstall",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0518,
        name: "XamGetDvrStorage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0519,
        name: "XamSetDvrStorage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x051A,
        name: "XamIptvGetServiceName",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x051B,
        name: "XamNuiHudGetEngagedEnrollmentIndex",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x051C,
        name: "XamProfileSetCachedWindowsLiveEmail",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x051D,
        name: "XamProfileGetCachedWindowsLiveEmail",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x051E,
        name: "XamUserResetSubscriptionType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x051F,
        name: "XamLrcSetTitlePort",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0520,
        name: "XamLrcVerifyClientId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0521,
        name: "XamLrcEncryptDecryptTitleMessage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0522,
        name: "XamFitnessGetSyncStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0523,
        name: "XamFitnessInitializeForOneUser",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0524,
        name: "XamFitnessGetSuggestedPrivacySettings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0525,
        name: "XampFitnessLetFireAndForgetsCatchUpInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0526,
        name: "XamInputGetFailedConnectionOrBind",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0527,
        name: "XuiSceneIsInTransition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0528,
        name: "XamIsOnPrivateNetwork",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0529,
        name: "XamInputSetMinMaxAuthDelay",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x052A,
        name: "XamInputNonControllerGetRawEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x052B,
        name: "XamInputNonControllerSetRawEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x052C,
        name: "XamMarketplaceAcquireFreeContent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x052D,
        name: "XamGetClosedCaptioningState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x052E,
        name: "XamGetClosedCaptioningSettings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x052F,
        name: "XamSetClosedCaptioningState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0530,
        name: "XamLoaderGetLogonTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0531,
        name: "XamBeginDemand",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0532,
        name: "XamGetErrorStringFromWebService",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0533,
        name: "XamGetModernPresenceWorkspaceSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0534,
        name: "XamGetModernPresence",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0535,
        name: "XamGetSingleModernPresence",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0536,
        name: "XamGetModernPresenceImageUrl",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0537,
        name: "XGetSSLCertBypassEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0538,
        name: "XamIsNetworkCaptivePortal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0539,
        name: "XamShowAndWaitForMessageBoxEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x053B,
        name: "XamGetCurrencyFormat",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x053C,
        name: "XamFormatCurrency",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x053D,
        name: "XamReportTLSConnect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x053E,
        name: "XamGetXSTSTokenExpiryPeriodMS",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x053F,
        name: "XamGetUserBalance",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0540,
        name: "XamIsGuideDisabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0541,
        name: "XampCallXAccountTransitionStoredValuePointsToCurrency",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0542,
        name: "XampSetMockCallXAccountTransitionStoredValuePointsToCurrency",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0543,
        name: "XamShowCsvTransitionUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0544,
        name: "XamAskUserForCSVDrainagePermission",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0545,
        name: "XamIsCSVDrainageSupported",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0546,
        name: "XamSetKerbTimeouts",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0547,
        name: "XamGetKerbTimeouts",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0548,
        name: "XamSetMacsTimeouts",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0549,
        name: "XamGetMacsTimeouts",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x054B,
        name: "XamProfileHasWindowsLiveCredentials",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x056C,
        name: "XamGetTLSConfig",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0577,
        name: "XamGetServiceEndpoint",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0578,
        name: "XamReminderGetItems",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0579,
        name: "XamReminderClearItems",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x057A,
        name: "XamReminderItemAdd",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x057B,
        name: "XamReminderItemRemove",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x057C,
        name: "XamReminderGetNextItem",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x057D,
        name: "XamReminderGetModifiedTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x057E,
        name: "XamReminderClearCache",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x057F,
        name: "XamLrcKeyboardGetInput",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0580,
        name: "XamLrcKeyboardGetRequiredBufferSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0581,
        name: "XamLrcKeyboardRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0582,
        name: "XamLrcKeyboardUnregister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0583,
        name: "XamLrcKeyboardUpdateText",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0584,
        name: "XamValidateCountry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0585,
        name: "XamGetOnlineCountryString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0586,
        name: "XamGetCountryString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0587,
        name: "XamGetLanguageString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0588,
        name: "XamGetLanguageLocaleString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0589,
        name: "XamGetOnlineLanguageAndCountryString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x058A,
        name: "XamGetLanguageLocaleFallbackString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x058B,
        name: "XamGetOnlineLanguageAndCountry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x058C,
        name: "XamGetLanguageTypeface",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x058D,
        name: "XamGetLanguageTypefacePatch",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x058E,
        name: "XamGetLocaleString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x058F,
        name: "XamGetLocaleFromOnlineCountry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0590,
        name: "XamOfflineTimerSetData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0591,
        name: "XamOfflineTimerResume",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0592,
        name: "XamOfflineTimerSuspend",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0593,
        name: "XamOfflineTimerIsRunning",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0594,
        name: "XamOfflineTimerIsEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0595,
        name: "XamOfflineTimerGetTimeRemaining",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0596,
        name: "XamOfflineTimerGetContractData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0597,
        name: "XamOfflineTimerInitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0598,
        name: "XamOfflineTimerGetData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0599,
        name: "XamPlayToRegister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x059A,
        name: "XamPlayToReportPlaybackState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x059B,
        name: "XamPlayToUnregister",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x059C,
        name: "XamShowTFAUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x059D,
        name: "OnReconnect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x059E,
        name: "XamGetOnlineCountryFeatures",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x059F,
        name: "XamLogLocalizationEtx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05A0,
        name: "XampXAuthIsLocalSocketAllowed",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05A1,
        name: "XamPlayToGetRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05A2,
        name: "XamPlayToCancelGetRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05A3,
        name: "XamPlayToCompleteRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05A4,
        name: "XamFitnessGetTitleSummaries",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05A5,
        name: "XamFitnessGetTitleSummary",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05A6,
        name: "XamOfflineTimerShutdown",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05A7,
        name: "XamFitnessContainsFitnessData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05A8,
        name: "XamGetLanguageFromOnlineLanguage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05A9,
        name: "XamGetOnlineLanguageString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05AA,
        name: "XamGetCountryFromOnlineCountry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05D7,
        name: "XamGetLocaleEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05D8,
        name: "XamOfflineTimerForceQuery",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05D9,
        name: "XamShowCreateProfileUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05DA,
        name: "XTLGetLanguageV2",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05DB,
        name: "XTLGetLocaleV1",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05DC,
        name: "XamAvatarInitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05DD,
        name: "XamAvatarShutdown",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05DE,
        name: "XamAvatarGetManifestLocalUser",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05DF,
        name: "XamAvatarGetManifestsByXuid",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05E0,
        name: "XamAvatarGetAssetsResultSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05E1,
        name: "XamAvatarGetAssets",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05E2,
        name: "XamAvatarGenerateMipMaps",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05E3,
        name: "XamAvatarSetCustomAsset",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05E4,
        name: "XamAvatarSetManifest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05E5,
        name: "EnumerateMediaObjects",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05E6,
        name: "EnumerateMediaObjects_",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05E7,
        name: "XamAvatarLoadAnimation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05E8,
        name: "XamAvatarBeginEnumAssets",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05E9,
        name: "XamAvatarEndEnumAssets",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05EA,
        name: "XamAvatarEnumAssets",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05EB,
        name: "XamAvatarGetMetadataRandom",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05EC,
        name: "EnumerateMediaObjects_0",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05ED,
        name: "EnumerateMediaObjects_1",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05EE,
        name: "XamAvatarGetMetadataSignedOutProfileCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05EF,
        name: "XamAvatarGetMetadataSignedOutProfile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05F0,
        name: "EnumerateMediaObjects_2",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05F1,
        name: "XamAvatarManifestGetBodyType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05F2,
        name: "XamAvatarGetInstrumentation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05F3,
        name: "XamAvatarGetAssetIcon",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05F4,
        name: "XamAvatarWearNow",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05F5,
        name: "XamAvatarGetAssetBinary",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05F6,
        name: "XamAvatarReinstallAwardedAsset",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05F7,
        name: "XamAvatarGetInstalledAssetPackageDescription",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05F8,
        name: "XamAvatarSetMocks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05F9,
        name: "XamLrcKeyboardValidateTextChange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05FA,
        name: "XamLrcKeyboardApplyTextChange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05FB,
        name: "XamLrcLogSessionSummary",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x05FC,
        name: "XamLrcLogError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x060E,
        name: "XamContentMountInstalledGame",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x060F,
        name: "XamContentIsGameInstalledToHDD",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0610,
        name: "XamContentQueryLicenseInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0611,
        name: "XamContentGetDeviceVolumePath",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0612,
        name: "XamContentDeviceCheckUpdates",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0613,
        name: "XamContentGetHeaderInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0614,
        name: "XamNetworkStorageGetNetworkDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0615,
        name: "XamNetworkStorageDeviceHasCacheFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0616,
        name: "XamNetworkStorageCreateCacheOnDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0617,
        name: "XamNetworkStorageDeleteCacheOnDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0618,
        name: "XamNetworkStorageGetStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0619,
        name: "XamNetworkStorageIsSupportedContentType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x061A,
        name: "XamNetworkStorageSetTestMock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x061B,
        name: "XamNetworkStorageGetLastSyncTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x061C,
        name: "XamShowNetworkStorageSyncUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x061D,
        name: "XamUserIsLogonPreviewModeEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x061E,
        name: "XamUserLockLogonPreviewMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x061F,
        name: "XamUserUnlockLogonPreviewMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0620,
        name: "XamNetworkStorageIsUserInSync",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0621,
        name: "XamNetworkStorageSetUserInSync",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0622,
        name: "XamNetworkStorageOnSigninChanged",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0623,
        name: "XamNetworkStorageSignInTestMock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0624,
        name: "XamShowFofUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0625,
        name: "CompareFileTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0626,
        name: "SetFileTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0627,
        name: "XamNetworkStorageGetTitleProperties",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0628,
        name: "XamNetworkStorageLockFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0629,
        name: "XamNetworkStorageUserHasPrivilege",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x062A,
        name: "XamNetworkStorageIsTitleExempt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x062B,
        name: "XamContentExistsOnDeviceInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x062C,
        name: "XamNetworkStorageGetBackingDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x062D,
        name: "XamNetworkStorageIsEnabledInLiveHive",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x062E,
        name: "XamNetworkStorageIsCheckingSyncStates",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x062F,
        name: "XamNetworkStorageUserNeedsToSync",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0630,
        name: "XamNetworkStorageGetUserNetworkSyncTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0631,
        name: "XamNetworkStorageGetUserProperties",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0632,
        name: "XamNetworkStorageAppLauncherLaunchIfRunning",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0633,
        name: "XamNetworkStorageSetTitleProperties",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0634,
        name: "XamNetworkStorageGetUserLastError",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0635,
        name: "XamNetworkStorageCheckOutTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0636,
        name: "XamNetworkStorageShouldHideFromTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0637,
        name: "XamNetworkStorageOnUserSyncChange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0638,
        name: "XamNetworkStorageHasUserEnabledStorage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0639,
        name: "XamContentGetLocalizedDeviceData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0640,
        name: "XamPackageManagerFindPackageContainingIndexedXEX",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0641,
        name: "XamPackageManagerReinitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0642,
        name: "XamPackageManagerGetAuthoritativeManifestVersion",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0643,
        name: "XamGetCurrentSystemOnlineManifestRevision",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0644,
        name: "XamPackageManagerDeleteExtendedPartition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0645,
        name: "XamPackageManagerHasExtendedPartition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0646,
        name: "XamPackageManagerGetExperienceMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0647,
        name: "XamPackageManagerGetFeatureRequiresUpdateStrings",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0648,
        name: "XamPackageManagerGetFileSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0649,
        name: "XampDemandUpdateGetAttributes",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x064A,
        name: "XampDemandUpdateGetExtendedAttributes",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x064B,
        name: "XampDemandUpdateGetInstance",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x064C,
        name: "XampDemandUpdateSetRefreshTestFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x064D,
        name: "XampDemandUpdateIsRefreshTestFlagSet",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x064E,
        name: "XampDemandUpdateGetManifestLocalPath",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x064F,
        name: "XampDemandUpdateRefreshManifest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0650,
        name: "XdfInitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0651,
        name: "XdfShutdown",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0652,
        name: "XdfGetExpectedDownloadSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0653,
        name: "XdfGetItem",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0654,
        name: "XdfCacheItem",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0655,
        name: "XdfLoadXexFromCache",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0656,
        name: "XdfLoadXex",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0657,
        name: "XdfCancelRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0658,
        name: "XdfResumeDelayedItem",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0659,
        name: "XdfLaunchNewImageFromCache",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x065A,
        name: "XampDemandUpdateRefreshManifestDuringLogon",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x065B,
        name: "XampDemandUpdateCheckOnlineManifestChanged",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x065C,
        name: "XampDemandUpdateRunCacheCleaner",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0685,
        name: "XamUpdateGetTitleUpdateSizeThreshold",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0686,
        name: "XamXStudioRequest",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0687,
        name: "XamNotifyDelayUIInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x06A4,
        name: "XamShowAvatarMiniCreatorUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x06A5,
        name: "XamShowGoldUpgradeUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x06A6,
        name: "XamResumeUpdaterUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x06A7,
        name: "XamShowDirectAcquireUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x06A8,
        name: "XamShowPaymentOptionsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x06A9,
        name: "XamShowMultiplayerUpgradeUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0708,
        name: "XamGetLiveHiveValueA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0709,
        name: "XamGetLiveHiveValueW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x070A,
        name: "XamGetLiveHiveValueDuringLogonAttemptA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x070B,
        name: "XamSetUserPresetWindowsLiveCreds",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x070C,
        name: "XamQueryLiveHiveA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x070D,
        name: "XamQueryLiveHiveW",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x070E,
        name: "XamGetLiveHiveValueDuringLogonAttemptExA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x070F,
        name: "XamGetUserPresetWindowsLiveCreds",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0710,
        name: "XamGetUserNeedTFA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0711,
        name: "XamSetUserNeedTFA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0712,
        name: "XamGetUserInMemoryWindowsLiveCreds",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x076C,
        name: "XamDownloadMarketplaceStoresList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x076D,
        name: "XamGetStoreFront",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x076E,
        name: "XamSetStagingMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x076F,
        name: "XamGetStagingMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0770,
        name: "XamAppGetSessionId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0771,
        name: "XamAccountRecoveryRecoverAllProfileData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0772,
        name: "XamAccountRecoveryGetProgress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07D0,
        name: "XamDoesOmniNeedConfiguration",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07D1,
        name: "XamFirstRunExperienceShouldRun",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07D2,
        name: "GetProcessHeap",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07D3,
        name: "UnhandledExceptionFilter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07D4,
        name: "SetUnhandledExceptionFilter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07D5,
        name: "XamIsOptionalMediaUpdateInstalled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07D6,
        name: "XamShowOptionalMediaUpdateRequiredUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07D7,
        name: "XamShowOptionalMediaUpdateRequiredUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07D8,
        name: "XamShowFirstRunWelcomeUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07D9,
        name: "XamTaskCreateQueueEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07DA,
        name: "XamSetDashBackstackData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07DB,
        name: "XamLaunchAvatarEditor",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07DC,
        name: "XamGetDashBackstackData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07DD,
        name: "XamGetDashBackstackNodesCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07DE,
        name: "XamSetLastActiveUserData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07DF,
        name: "XamGetLastActiveUserData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07E0,
        name: "XamSetActiveDashAppInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07E1,
        name: "XamGetActiveDashAppInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07E2,
        name: "XamLoaderRegisterLaunchRequestCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07E3,
        name: "XamLoadExtraAVCodecs2",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x07E4,
        name: "XamUnloadExtraAVCodecs2",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0802,
        name: "XamUserCreateAvatarAssetEnumerator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0803,
        name: "XamInitializeGameTileCache",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0804,
        name: "XamDestroyGameTileCache",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0805,
        name: "XamReadGameTileImage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0806,
        name: "XamShouldThrottleAccountInfoCall",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0807,
        name: "XuiClassDerivesFrom",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0808,
        name: "XuiFreeVisuals",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0809,
        name: "XuiGetBaseClass",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x080A,
        name: "XuiLoadVisualFromBinary",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x080B,
        name: "XuiResourceGetBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x080C,
        name: "XuiResourceGetTotalSize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x080D,
        name: "XuiElementGetUserData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x080E,
        name: "XuiElementSetUserData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x080F,
        name: "XuiTabSceneGetCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0810,
        name: "XuiSliderGetStep",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0811,
        name: "XuiSliderSetStep",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0812,
        name: "XuiProgressBarGetRange",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0813,
        name: "XuiElementSetHittable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0814,
        name: "XuiElementPlayNamedFrames",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0815,
        name: "XuiElementGetPivot",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0816,
        name: "XuiElementGetPrev",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0817,
        name: "XuiElementGetScale",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0818,
        name: "XuiElementSetPivot",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0819,
        name: "XuiElementSetRotation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x081A,
        name: "XuiElementSetScale",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x081B,
        name: "XuiControlWantsUnfocusedInput",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x081C,
        name: "XuiResourceOpenNoLoc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x081D,
        name: "XuiResourceReleasePackage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x081E,
        name: "XuiResourceGetPackageEntryInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x081F,
        name: "XuiResourceGetPackageEntryCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0820,
        name: "XuiResourceOpenPackage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0821,
        name: "XamCodeCoverageFileOpen",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0822,
        name: "XamCodeCoverageFileClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0823,
        name: "XamCodeCoverageFileLseek",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0824,
        name: "XamCodeCoverageFileRead",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0825,
        name: "XamCodeCoverageFileWrite",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0826,
        name: "Refresh_1",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0827,
        name: "XampHeapGetInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0828,
        name: "XampHeapGetCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0829,
        name: "XamShowPamUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x082A,
        name: "XuiElementLayoutTree",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x082B,
        name: "XamRegisterScreenSaverCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x082C,
        name: "XUIElementPropVal_SetInt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x082D,
        name: "XUIElementPropVal_SetFloat",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x082E,
        name: "XuiObjectGetPropertyDef",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x082F,
        name: "XuiRenderGetDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0830,
        name: "XuiRenderRestoreState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0831,
        name: "XuiElementGetFullXForm",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0832,
        name: "XuiRenderGetViewTransform",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0833,
        name: "XuiRenderGetColorSpace",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0834,
        name: "XamPngEncode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0835,
        name: "XamPngDecode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0836,
        name: "XamPngEncodeEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0837,
        name: "XuiTextElementMeasureText",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0838,
        name: "XamLoaderShouldConfirmReboot",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0839,
        name: "XamLoaderRebootToDash",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x083A,
        name: "XamNuiHudGetEngagedTrackingID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x083B,
        name: "XamLoaderLaunchTitleForReason",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x083C,
        name: "XamNuiHudSetEngagedTrackingID",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x083D,
        name: "XuiBrushGetTexture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x083E,
        name: "XamSetupTexture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x083F,
        name: "XuiElementGetDescendantById",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0840,
        name: "XamLoaderIsKinectUIPreferredForLogonTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0841,
        name: "XamSetupCameraPreviewStuff",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0842,
        name: "XamReleaseCameraPreviewStuff",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0843,
        name: "XamRenderCameraPreviewStuff",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0848,
        name: "XamAccountRecoveryGetSetTitleSyncTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0849,
        name: "XamReadBiometricData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x084A,
        name: "XamWriteBiometricData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x084B,
        name: "XamD3DResourceDescriptorCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x084C,
        name: "XamD3DResourceDescriptorAddRef",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x084D,
        name: "XamD3DResourceDescriptorRelease",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x084E,
        name: "XamD3DResourceAddRef",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x084F,
        name: "XamD3DResourceSet",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0850,
        name: "XamD3DResourceIsBusy",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0851,
        name: "XamD3DResourceRelease",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0852,
        name: "ControlPackGetCursorPosition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0853,
        name: "ControlPackShouldShowCursor",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0858,
        name: "XamFlushAgraTemperatureReport",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0859,
        name: "XamNatalDeviceAudioCalibrate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x085A,
        name: "XamNuiIdentityGetEnrollmentInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x085B,
        name: "XamNuiIdentityUnenroll",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x085C,
        name: "XamNuiIdentityGetColorTexture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x085D,
        name: "XamReportKinectSettingsChangedEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x085E,
        name: "XamNuiEnableChatMic",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x085F,
        name: "XamNuiIsChatMicEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0860,
        name: "XamNuiGetDepthCalibration",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0861,
        name: "XamNuiStoreDepthCalibration",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0862,
        name: "XamUserNuiIsBiometricEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0863,
        name: "XamUserNuiEnableBiometric",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0864,
        name: "XamNuiCameraSetFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0865,
        name: "XamNuiCameraRememberFloor",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0866,
        name: "XamUserNuiGetUserIndexForBind",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0867,
        name: "XamUserNuiGetUserIndexForSignin",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0868,
        name: "XamUserNuiBind",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0869,
        name: "XamUserNuiGetUserIndex",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x086A,
        name: "XamUserNuiGetEnrollmentIndex",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x086B,
        name: "XamUserNuiUnbind",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x086C,
        name: "XamNuiIdentityGetQualityFlagsMessage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x086D,
        name: "XamNuiCameraTiltSetCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x086E,
        name: "XamNuiHudIsEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x086F,
        name: "XamNuiCameraGetTiltControllerType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0870,
        name: "XamNuiCameraTiltGetStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0871,
        name: "XamNuiIdentityGetQualityFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0872,
        name: "XamNuiIdentityEnrollForSignIn",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0873,
        name: "XamNuiIdentityGetSessionId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0874,
        name: "XamNuiIdentityIdentifyWithBiometric",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0875,
        name: "ControlPackGetHandleManager",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0876,
        name: "XamEnableNuiAutomation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0877,
        name: "XamNuiGetSystemGestureControl",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0878,
        name: "XamGetPasscodeKeyFromVirtualKey",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0879,
        name: "XamEnableNatalPlayback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x087A,
        name: "XamIsNuiAutomationEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x087B,
        name: "XamIsNatalPlaybackEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x087C,
        name: "XamNuiHudInterpretFrame",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x087D,
        name: "XamNuiHudEnableInputFilter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x087E,
        name: "ControlpackNuiCursorSetTrackingId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x087F,
        name: "XamNuiHudGetInitializeFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0880,
        name: "XamNuiCameraElevationSetAngle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0881,
        name: "XamNuiCameraElevationGetAngle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0882,
        name: "XamNuiCameraElevationAutoTilt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0883,
        name: "XamNuiCameraElevationStopMovement",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0884,
        name: "XamNuiCameraElevationSetCallback",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0885,
        name: "XamNuiGetDeviceStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0886,
        name: "XamNuiNatalCameraUpdateStarting",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0887,
        name: "XamNuiNatalCameraUpdateComplete",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0888,
        name: "XamNuiHudGetVersions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0889,
        name: "XamGetHUDElementByPath",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x088A,
        name: "XamGetHUDElementByAutoId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x088B,
        name: "XuiElementGetScreenPositionCenter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x088C,
        name: "XamNuiCameraElevationReverseAutoTilt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x088D,
        name: "ControlPackSimpleCursorGetRayFromScreenPosition",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x088E,
        name: "ControlPackSideNavControlGetNuiHandle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x088F,
        name: "XamFindHUDElementByXuiId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0890,
        name: "XamNuiIsDeviceReady",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0891,
        name: "XamNuiSetForceDeviceOff",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0892,
        name: "XamNuiPlayerEngagementUpdate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0893,
        name: "XamNuiSkeletonGetBestSkeletonIndex",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0894,
        name: "XamNuiSkeletonScoreUpdate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0895,
        name: "XamNuiCameraTiltReportStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0896,
        name: "XamNuiCameraAdjustTilt",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0897,
        name: "XamNuiIdentityAbort",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0898,
        name: "D3DDevice_CreateVertexShader",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0899,
        name: "D3DDevice_CreatePixelShader",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x089A,
        name: "D3DDevice_CreateTexture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x089B,
        name: "D3DDevice_CreateVertexBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x089C,
        name: "D3DDevice_CreateIndexBuffer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x089D,
        name: "D3DDevice_CreateVertexDeclaration",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x089E,
        name: "D3DVertexBuffer_Unlock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x089F,
        name: "D3DVertexBuffer_Lock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08A0,
        name: "D3DIndexBuffer_Unlock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08A1,
        name: "D3DIndexBuffer_Lock",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08A2,
        name: "D3DTexture_UnlockRect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08A3,
        name: "D3DTexture_LockRect",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08A4,
        name: "D3DDevice_Clear",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08A5,
        name: "D3DDevice_SetViewport",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08A6,
        name: "D3DDevice_GetViewport",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08A7,
        name: "D3DVertexShader_Release",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08A8,
        name: "D3DPixelShader_Release",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08A9,
        name: "D3DVertexDeclaration_Release",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08AA,
        name: "D3DResource_Release",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08AB,
        name: "D3DDevice_Release",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08AC,
        name: "D3DDevice_SetVertexShader",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08AD,
        name: "D3DDevice_SetPixelShader",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08AE,
        name: "D3DDevice_SetTexture",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08AF,
        name: "D3DDevice_SetVertexDeclaration",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08B0,
        name: "D3DDevice_SetIndices",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08B1,
        name: "D3DDevice_SetStreamSource",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08B2,
        name: "D3DDevice_DrawVertices",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08B3,
        name: "D3DDevice_DrawVerticesUP",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08B4,
        name: "D3DDevice_DrawIndexedVertices",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08B5,
        name: "D3DDevice_DrawIndexedVerticesUP",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08B6,
        name: "D3DDevice_SetVertexShaderConstantF_ParameterCheck",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08B7,
        name: "D3DDevice_SetPixelShaderConstantF_ParameterCheck",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08B8,
        name: "D3DDevice_SetSamplerState_ParameterCheck",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08B9,
        name: "D3DDevice_SetRenderState_ParameterCheck",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08BA,
        name: "D3DDevice_GetRenderState_ParameterCheck",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08BB,
        name: "D3DDevice_SetVertexShaderConstantFN",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08BC,
        name: "D3DDevice_SetPixelShaderConstantFN",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08BD,
        name: "D3DDevice_GetRenderState_ZEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08BE,
        name: "D3DDevice_GetRenderState_CullMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08BF,
        name: "D3DDevice_GetRenderState_AlphaBlendEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08C0,
        name: "D3DDevice_GetRenderState_SrcBlendAlpha",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08C1,
        name: "D3DDevice_GetRenderState_DestBlendAlpha",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08C2,
        name: "D3DDevice_GetRenderState_BlendOp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08C3,
        name: "D3DDevice_GetRenderState_ViewportEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08C4,
        name: "D3DDevice_SetRenderState_ZEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08C5,
        name: "D3DDevice_SetRenderState_CullMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08C6,
        name: "D3DDevice_SetRenderState_AlphaBlendEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08C7,
        name: "D3DDevice_SetRenderState_SrcBlendAlpha",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08C8,
        name: "D3DDevice_SetRenderState_DestBlendAlpha",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08C9,
        name: "D3DDevice_SetRenderState_BlendOp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08CA,
        name: "D3DDevice_SetRenderState_ViewportEnable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08CB,
        name: "D3DDevice_SetSamplerState_MagFilter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08CC,
        name: "D3DDevice_SetSamplerState_MinFilter",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08CD,
        name: "D3DDevice_SetSamplerState_AddressU",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08CE,
        name: "D3DDevice_SetSamplerState_AddressV",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08CF,
        name: "XGSetTextureHeader",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08D0,
        name: "XGGetTextureDesc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08D1,
        name: "XGOffsetResourceAddress",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08D2,
        name: "D3DResource_AddRef",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08D3,
        name: "D3DVertexShader_AddRef",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08D4,
        name: "D3DPixelShader_AddRef",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08D5,
        name: "D3DVertexDeclaration_AddRef",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08D6,
        name: "XGSetTextureHeaderEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08D7,
        name: "D3DDevice_GetRenderTarget",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08D8,
        name: "D3DDevice_SetRenderTarget",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08D9,
        name: "D3DDevice_GetDepthStencilSurface",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08DA,
        name: "D3DDevice_SetDepthStencilSurface",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08DB,
        name: "D3DDevice_Resolve",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08DC,
        name: "D3DDevice_SetPixelShaderConstantB",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08DD,
        name: "XamNuiGetDeviceSerialNumber",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08DE,
        name: "XamNuiGetLoadedDepthCalibration",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08DF,
        name: "XamNuiGetTrueColorInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08E0,
        name: "XamNuiGetCameraIntrinsics",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08E1,
        name: "XamNuiGetFanRate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08E2,
        name: "XamNuiGetSupportString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08E3,
        name: "XamKinectGetHardwareType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08FC,
        name: "XamXtwManagerGetVariableCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08FD,
        name: "XamXtwManagerGetId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08FE,
        name: "XamXtwManagerGetValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x08FF,
        name: "XamXtwManagerSetValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0900,
        name: "XamXtwManagerIncrement",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0901,
        name: "XamXtwManagerDecrement",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0902,
        name: "XamXtwManagerResetValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0903,
        name: "XamXtwManagerResetAll",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0904,
        name: "XamXtwManagerGetDataFilePath",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0905,
        name: "XamXtwManagerDeleteDataFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0906,
        name: "XamXtwManagerSave",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0907,
        name: "XamXtwManagerLoad",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0908,
        name: "XamGetXTweakManager",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09BB,
        name: "XamMediaVerificationCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09BC,
        name: "XamMediaVerificationClose",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09BD,
        name: "XamMediaVerificationVerify",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09BE,
        name: "XamMediaVerificationFailedBlocks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09BF,
        name: "XamMediaVerificationInject",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09C0,
        name: "XamShowBadDiscErrorUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09C4,
        name: "XamBackgroundDownloadSetMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09C5,
        name: "XamBackgroundDownloadIsEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09C6,
        name: "XamBackgroundDownloadGetActiveItem",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09C7,
        name: "XamBackgroundDownloadGetItems",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09C8,
        name: "XamBackgroundDownloadClearItems",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09C9,
        name: "XamBackgroundDownloadItemAdd",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09CA,
        name: "XamBackgroundDownloadItemRemove",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09CB,
        name: "XamBackgroundDownloadItemMakeFirst",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09CC,
        name: "XamBackgroundDownloadSetForegroundPriority",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09CD,
        name: "XamBackgroundDownloadGetForegroundPriority",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09CE,
        name: "XamBackgroundDownloadItemToContentData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09CF,
        name: "XamBackgroundDownloadItemGetStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09D0,
        name: "XamBackgroundDownloadHistoryGetItem",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09D1,
        name: "XamBackgroundDownloadItemGetHistoryStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09D2,
        name: "XamBackgroundDownloadItemSetHistoryStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09D3,
        name: "XamBackgroundDownloadItemGetStatusAsync",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09D4,
        name: "XamBackgroundDownloadItemGetStatusEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09D5,
        name: "XamBackgroundDownloadItemGetHistoryStatusEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09D6,
        name: "XamBackgroundDownloadBindItems",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09D7,
        name: "XamBackgroundDownloadSetPollingActive",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09D8,
        name: "XamBackgroundDownloadGetPollingActive",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09D9,
        name: "XamBackgroundDownloadGetMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09DA,
        name: "XamBackgroundDownloadGetUnexpectedChangeCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09DB,
        name: "XamBackgroundDownloadIsItemForThisConsole",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09DC,
        name: "XamBackgroundDownloadSelectDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09DD,
        name: "XamBackgroundDownloadItemModify",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09DE,
        name: "XamBackgroundDownloadCacheLegacyMappingInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09DF,
        name: "XamBackgroundDownloadGetLegacyMappingInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09E0,
        name: "XamBackgroundDownloadGetLegacyId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09E1,
        name: "XamBackgroundDownloadDoFail",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09E2,
        name: "XamDownloadSingleItem",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x09E3,
        name: "XamDownloadInSingleItemMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A28,
        name: "XamSwapDisc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A29,
        name: "XamSwapDiscPatchAddress",
        kind: KernelExportKind::Variable,
    },
    KernelExportInfo {
        ordinal: 0x0A2A,
        name: "XamSwapCancel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A2B,
        name: "XamContentSetAttributes",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A32,
        name: "XamRamDriveCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A33,
        name: "XamRamDriveDestroy",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A5A,
        name: "XamPlayTimerGetData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A5B,
        name: "XamPlayTimerSetData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A5C,
        name: "XamPlayTimerResume",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A5D,
        name: "XamPlayTimerSuspend",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A5E,
        name: "XamPlayTimerIsRunning",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A5F,
        name: "XamPlayTimerIsEnabled",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A60,
        name: "XamPlayTimerGetNextResetDate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A61,
        name: "XamPlayTimerFormatDurationString",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A62,
        name: "XamPlayTimerGetTimeRemaining",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A63,
        name: "XamPlayTimerUpdateTimeRemaining",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A64,
        name: "XamPlayTimerForceNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A65,
        name: "XamPlayTimerRefreshResetDate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A66,
        name: "XuiResourceOpenAndVerifyNoLoc",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A6E,
        name: "UpnpAVServerSearchInitialize",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A6F,
        name: "UpnpAVServerSearchDestroy",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A70,
        name: "UpnpAVServerSearchStart",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A71,
        name: "Destroy",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A72,
        name: "UpnpAVServerSearchDoWork",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A73,
        name: "UpnpAVServerSearchGetNextServer",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A8C,
        name: "XCustomBroadcastGamercardEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0A8D,
        name: "XamCustomGetCurrentActions",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AA0,
        name: "XamInstrumentationLogEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AA1,
        name: "XamRegisterSMCNotification",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AA8,
        name: "XamIsScreenSaverActive",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AAA,
        name: "XamInstrumentationLogEventEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AAB,
        name: "XamInstrumentationGetSourceConfig",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AAC,
        name: "XamInstrumentationDebugConfig",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0ADC,
        name: "CurlCreateCacheEntry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0ADD,
        name: "CurlOpenCacheEntry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0ADE,
        name: "CurlSetCacheEntryExpireTime",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0ADF,
        name: "CurlReadCacheEntryHeaders",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AE0,
        name: "CurlReadCacheEntryContent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AE1,
        name: "CurlWriteCacheEntryContent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AE2,
        name: "CurlCloseCacheEntry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AE3,
        name: "CurlEnumerateCacheEntry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AE5,
        name: "CurlWipeBackingFiles",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AE6,
        name: "CurlBindFunctionTable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AE7,
        name: "CurlOpenTitleBackingFile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AEA,
        name: "XamUserIsPartialProfile",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AEB,
        name: "XamLocateTitle",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AEC,
        name: "XamProfileGetLocalTitleCount",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AED,
        name: "XamContentRemoveCacheDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AEE,
        name: "XamContentAddCacheDevice",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AF0,
        name: "XamSetSecurityViolationDetected",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AF1,
        name: "XamIsSecurityViolationDetected",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AF2,
        name: "XamIsAnySecurityViolationDetected",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AF3,
        name: "XamGetSecurityViolationsDetected",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AF4,
        name: "XamActivateCounterMeasure",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AF5,
        name: "XamDeactivateCounterMeasure",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AF6,
        name: "XamIsCounterMeasureActivated",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AF7,
        name: "XamGetActiveCounterMeasures",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AF8,
        name: "XamPmdIdentify",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AF9,
        name: "XamPmdSendCommand",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AFA,
        name: "XamPmdReadReport",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AFC,
        name: "XamPartyCreate",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AFD,
        name: "XamPartyLeave",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AFE,
        name: "XamPartySendInviteDeprecated",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0AFF,
        name: "XamPartyGetUserList",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B00,
        name: "XamPartySendGameInvites",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B01,
        name: "XamPartyJoin",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B02,
        name: "XamPartyKickUser",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B03,
        name: "XamPartyAddLocalUsers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B04,
        name: "XamConvertEmoticons",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B05,
        name: "XamGetLocaleTimeFormat",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B06,
        name: "XamPartyRemoveLocalUsers",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B07,
        name: "XamPartyGetUserListInternal",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B08,
        name: "XamPartySetJoinable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B09,
        name: "XamPartyGetJoinable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B0A,
        name: "XamPartyGetInfo",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B0B,
        name: "XamPartySetCustomData",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B0C,
        name: "XamPartySetConnectivityGraph",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B0D,
        name: "XamPartyGetRoutingTable",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B0E,
        name: "XamPartyAutomationInprocCall",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B0F,
        name: "XamPartyGetState",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B10,
        name: "XamPartyGetBandwidth",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B11,
        name: "XamPartyGetNetworkCounters",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B12,
        name: "XamShowQuickLaunchUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B13,
        name: "XamPartyIsCoordinator",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B14,
        name: "XamPartyGetFormation",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B15,
        name: "XamPartySendInvite",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B16,
        name: "XamPartySetTestDelay",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B17,
        name: "XamPartyOverrideNatType",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B18,
        name: "XamPartyGetAccessLevel",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B19,
        name: "XamPartySetTestFlags",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B1A,
        name: "XamIsSystemExperienceTitleId",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B1B,
        name: "XamPartyJoinEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B1C,
        name: "XamPartyGetInfoEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B20,
        name: "XamIsCurrentTitleDatacenterClient",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B22,
        name: "XamTaskSetCancelSubTasks",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B23,
        name: "XamTaskGetCompletionStatus",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B24,
        name: "XamTaskCancelWaitAndCloseWaitTask",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B27,
        name: "XamDataCenterLog",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B28,
        name: "XamDataCenterGetDhcpOptionResponseHostnameAndPort",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B29,
        name: "XamDataCenterLogEvent",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B2A,
        name: "XamDataCenterShowForceSignInMessage",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B2C,
        name: "XamWebInstrumentationCreateReport",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B2D,
        name: "XamWebInstrumentationSetUserVar",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B2E,
        name: "XamWebInstrumentationSetUserVarNoEscape",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B2F,
        name: "XamWebInstrumentationGetURL",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B30,
        name: "XamWebInstrumentationSendReport",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B31,
        name: "XamWebInstrumentationDestroyReport",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B32,
        name: "XamWebInstrumentationCreateSampledReport",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B33,
        name: "XampSetSamplingRandomValue",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B34,
        name: "XampWebInstrumentationSetProfileCounts",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B35,
        name: "XamWebInstrumentationGetURLEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B36,
        name: "XampSetOmnitureCallbackFunction",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B37,
        name: "XamShowQuickChatUIp",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B38,
        name: "XamShowSocialPostUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B39,
        name: "XamShowBeaconsUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B3A,
        name: "XamShowMarketplacePurchaseOrderUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B3B,
        name: "XamShowMarketplaceGetOrderReceipts",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B3C,
        name: "XamShowGenericOnlineAppUI",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B3D,
        name: "XamUserAllowedToPostToSocialNetwork",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B3E,
        name: "XamShowMarketplacePurchaseOrderUIEx",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B3F,
        name: "DebugXamShowMessageBoxUI_Wait",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B43,
        name: "XamSetCountry",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B44,
        name: "XamIsCurrentTitleDatacenterDash",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B45,
        name: "XamLoaderRebootToServerDash",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B46,
        name: "XamIsDataCenterMode",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B48,
        name: "XamUserGetXUIDForTFA",
        kind: KernelExportKind::Function,
    },
    KernelExportInfo {
        ordinal: 0x0B4A,
        name: "XamVerifyXSignerSignature",
        kind: KernelExportKind::Function,
    },
];
