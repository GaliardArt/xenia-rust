# Xbox 360 Kernel Export Inventory

Reference source: Xenia Canary's ordinal catalogs on the `canary_experimental`
branch, under `src/xenia/kernel/xboxkrnl/xboxkrnl_table.inc` and
`src/xenia/kernel/xam/xam_table.inc`.

## Catalog totals

| Module | Exports | Functions | Variables | Export groups |
|---|---:|---:|---:|---:|
| `xboxkrnl.exe` | 922 | 887 | 35 | 19 |
| `xam.xex` | 1,741 | 1,739 | 2 | 20 |
| **Total** | **2,663** | **2,626** | **37** | **39** |

These are export-table entries, not a count of fully implemented services.
The Rust catalog in `kernel_exports.rs` preserves each reference ordinal,
symbol name, and function/variable classification.

## xboxkrnl export groups

Audio, AudioXma, Crypt, Debug, Error, Hal, Hid, Io, IoInfo, Memory, Misc,
Module, Ob, Rtl, String, Threading, Usbcam, Video, XConfig.

## xam export groups

Avatar, Content, ContentAggregate, ContentDevice, Enum, Info, Input, Locale,
Media, Msg, Net, Notify, NUI, Party, Profile, Task, UI, User, Video, Voice.

## Rust resolver status

- Case-insensitive module and symbol lookup is implemented.
- Name-based and ordinal-based resolution is implemented.
- The full 2,663-entry reference catalog is loaded into the Rust module registry.
- Catalog descriptors are explicitly marked `implemented = false`; registration
  does not imply that an API has a working shim.
- Function exports can now be bound to Rust shims by catalog symbol and resolved
  syscall ID; successful binding updates the descriptor's implementation state.
- The PPC interpreter surfaces LEV=0 system calls and LEV=2 import traps, and the
  Rust runtime provides a register-window dispatch bridge plus thread-aware syscall
  dispatch. Automatic live CPU-loop trap routing and guest import-table patching
  remain pending.
- 55 native Rust shims are bound for dispatcher objects, timing, TLS, thread priority/
  affinity, event wake boosts with KTHREAD boost-disable/decay gating, critical-region
  APC disable/enable, cooperative scheduler yield, APC initialization/queue/removal,
  and DPC initialization/queue/removal, handle-based NtSuspendThread/NtResumeThread,
  shared classic kernel-pool allocate/free/query, ExCreateThread and ExTerminateThread,
  plus the supported reserve+commit/release/
  whole-region-protect/query subset of Nt virtual memory. Catalog entries outside
  the bound set remain explicitly unimplemented.

## Compatibility boundary

The catalog is a verified symbol inventory and resolver foundation. It is not
proof that all xboxkrnl/xam APIs are implemented, and it does not enable title
boot by itself. Each service still needs ABI-specific parameter marshalling,
guest-memory validation, status behavior, side-effect tests, and integration
with the PPC execution and process/thread runtime.
