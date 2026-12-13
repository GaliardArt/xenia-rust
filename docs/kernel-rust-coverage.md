# Rust Kernel Runtime Coverage

This document tracks the Rust kernel/runtime milestone against the guest-facing
responsibilities in Xenia Canary's `src/xenia/kernel` implementation.

## Implemented foundations

- Generation-tagged 32-bit handles with stale-handle rejection and close semantics.
- Named object lookup and name removal when the owning handle is closed.
- Dispatcher events: notification/manual-reset and synchronization/auto-reset.
- Counting semaphores with initial/maximum validation and release-count reporting.
- Recursive mutant ownership and owner-checked release.
- One-shot and periodic timer state, integrated into timed waits.
- Wait-one, wait-any, and wait-all behavior; wait-all does not consume a partial
  set of signals when the complete set is not ready.
- Guest-thread metadata and validated lifecycle transitions.
- Cooperative six-hardware-thread Xenon scheduler state machine with priority
  selection, affinity, preemption/yield, suspend/resume and termination.
- Guest wait/wake transitions integrated with dispatcher waits: blocked
  scheduler threads leave their hardware-thread slot, update X_KTHREAD to
  Waiting, and return to Ready on signal or timeout after guest-memory preflight.
- Guest-backed wait-any/wait-all over up to 64 dispatcher objects, including
  per-object signal-state writeback and wait-all's all-or-nothing signal consumption.
- Per-title process table with private guest address spaces, a shared kernel
  address space visible to every process, process lifecycle, and exclusive
  thread-to-process ownership. Process-owned virtual regions can be allocated at
  a requested base or through an aligned first-fit allocator, queried by guest
  address, protected and unmapped by exact region base; execute permission is
  enforced on instruction fetch. The shared kernel range is reserved from process
  mappings and provides the common backing for processor KPCR/KPRCB structures.
- Big-endian, fixed-size X_DISPATCH_HEADER and X_OBJECT_HEADER codecs with
  exact 0x10-byte layouts and unknown object-type preservation.
- Exact 0x18-byte X_KWAIT_BLOCK and 0x08-byte LIST_ENTRY codecs, including
  big-endian pointer fields, wait result/type, and unknown wait-type preservation.
- Exact 0xAB0-byte X_KTHREAD guest ABI image with Canary field offsets,
  explicit Xenon thread-state values, big-endian lifecycle accessors, APC-disable count,
  base-priority/base-priority-copy, priority-decrement/boost-disabled/
  max-dynamic-priority fields, suspend count, current CPU and both PRCB pointers,
  and lossless preservation of opaque APC/VMX/FPU context bytes. Guest thread creation
  now initializes this image; ready/running/waiting/suspended transitions and thread
  termination update its guest-visible state, priority, active CPU, suspend count,
  and exit status. KPCR attachment writes the KTHREAD's PRCB pointers, and PPC
  context restoration synchronizes the selected hardware CPU into the guest KTHREAD.
- Guest APC, DPC, KPCR and embedded KPRCB ABI codecs now match the Xenia Canary
  reference layouts:
  X_KAPC is 0x28 bytes with a big-endian 16-bit type, XDPC is 0x1C bytes, and
  X_KPCR is 0x2D8 bytes with the 64-bit PCR pointer and verified IRQL, PRCB,
  current-thread/current-CPU and DPC-active offsets. Its embedded X_KPRCB is
  modeled as an exact 0x1A8-byte big-endian structure, including current/next/idle
  thread pointers, processor number/mask, DPC and interrupt clocks, IPI arguments,
  DPC-active state and ready-thread mask. Unknown KPCR/KPRCB bytes survive
  decode/encode updates.
- Guest X_KSEMAPHORE (0x14), X_KMUTANT (0x20) and X_KTIMER (0x28) codecs now
  preserve their dispatcher headers and model the semaphore limit, mutant owner/
  abandoned/list state, and timer due-time/list/DPC/period fields. Initialization
  writes complete guest structures with self-linked list entries; timer set/cancel
  updates due-time, DPC and period data; mutant release and successful waits
  synchronize the guest owner KTHREAD pointer.
- One shared KPCR/KPRCB block is allocated per Xenon hardware thread in
  the shared kernel address space. All process contexts use the same per-CPU
  virtual address; scheduling updates the current-thread/processor-mask/DPC fields,
  clears the previous CPU's current-thread pointer on migration, and rebinds PPC
  r13 plus guest KTHREAD PRCB pointers. DPC-active transitions are mirrored into
  the embedded KPRCB. Process switches therefore observe the same canonical
  processor structures rather than process-local copies.
- APC queues are maintained per guest thread with duplicate rejection, FIFO
  ordering, explicit removal and cleanup on thread termination. DPC queues are
  maintained per Xenon hardware thread, reject duplicate guest DPC addresses,
  preserve FIFO order among equal importance values and dequeue higher
  importance entries first.
- Guest KeInitializeApc/KeInsertQueueApc/KeRemoveQueueApc and
  KeInitializeDpc/KeInsertQueueDpc/KeRemoveQueueDpc shims marshal their exact
  guest structures, update enqueued/argument/CPU fields and roll back host queue
  insertion if guest-memory writeback fails. DPC callbacks can now be dispatched as
  guest PPC calls with r3-r5 arguments, DISPATCH_LEVEL elevation, KPCR DpcActive
  assertion during callback execution, and interrupted context/IRQL/DpcActive
  restoration through a return trampoline. APC kernel routines are
  dispatched with KAPC and pointer-to-local arguments on the guest stack; modified
  normal-routine/context/argument locals are honored by a chained callback.
  User APC normal routines are also dispatched with r3-r5 arguments. KeEnterCriticalRegion
  and KeLeaveCriticalRegion update the guest KTHREAD APC-disable counter; queued kernel
  APCs are deferred while that counter is negative, while user APC delivery remains
  independent. Guest instruction stepping checks callback queues at every instruction
  boundary, delivers APCs before DPCs when IRQL permits, and resumes interrupted PPC
  execution through the callback trampoline. APC rundown callbacks and interrupt-time
  timer fidelity remain outstanding.
- Full PPC register snapshots and deferred FP exception state are stored per guest
  thread. Thread creation seeds PC from the entry point, r1 from the 16-byte-aligned
  stack top, and r3 from the start context; scheduler APIs save/restore GPR, FPR, VMX,
  LR/CTR/XER/CR, machine state and pending exceptions across handoffs.
- KernelRuntime::run_next_guest_quantum selects a ready thread for a Xenon
  hardware thread, restores its complete PPC context, executes a bounded instruction
  budget through step_guest_thread, saves the context and yields the thread.
  KernelRuntime::run_guest_quantum now supplies a permission-checked memory view
  from the owning process address space, including execute-permission enforcement
  for instruction fetch; callers supply only the syscall/import resolver. The outer
  CPU loop still owns invoking quanta and handling hardware exception entry/return.
- Process-backed read/write access to those headers, routed through guest
  address-space permission checks rather than host pointers.
- A composed KernelRuntime that coordinates module exports, syscall dispatch,
  processes, thread ownership and the Xenon scheduler; thread/process termination
  is propagated across those subsystems.
- PPC syscall register-window bridge that forwards guest r3-r10 to a bound
  syscall and writes the 64-bit result or zero-extended NTSTATUS to r3; A separate
  ABI-accurate argument reader now decodes typed 32/64-bit parameters from r3-r10
  and the Xenon stack slots at r1 + 0x54 + (index - 8) * 8, with checked address
  arithmetic and big-endian memory reads. A typed trap-completion entry point feeds
  decoded arguments into contextual syscall dispatch. The export registry still
  needs per-symbol signature metadata and automatic import-resolution integration.
- PPC interpreter trap reporting for `sc` LEV=0 system calls and LEV=2 import
  thunks, preserving the faulting PC so the host can resolve and dispatch them.
- Kernel trap completion for LEV=0 and LEV=2: the host supplies the resolved
  syscall ID, the bridge marshals r3-r10, writes the return/status to r3, then
  resumes after the syscall or returns through LR for an import thunk.
- Process termination prevalidates scheduler membership and guest KTHREAD write
  access before mutating thread states, preventing partial termination when the
  process table contains a stale thread entry.
- Guest-backed event, semaphore, mutant, timer and thread objects, with wait
  consumption, termination signaling and close keeping X_DISPATCH_HEADER state
  synchronized with dispatcher state.
- Named kernel-export registry and syscall-ID dispatch table with argument
  forwarding, duplicate-key rejection and explicit unsupported status.
- Context-aware syscall dispatch with current process/thread ownership and
  57 native xboxkrnl shims covering event, semaphore, mutant, timer, wait, process-
  type, system-time, TLS, pool allocation and guest thread lifecycle services. They include KeInitializeEvent/KeSetEvent/
  KeSetEventBoostPriority/KeResetEvent, KeWaitForSingleObject/KeWaitForMultipleObjects/
  KeDelayExecutionThread, KeInitializeSemaphore/KeReleaseSemaphore,
  KeInitializeMutant/KeReleaseMutant, KeInitializeTimerEx/KeSetTimerEx/KeSetTimer/
  KeCancelTimer, KeQuerySystemTime/KeQueryInterruptTime/
  KeQueryPerformanceFrequency/KeStallExecutionProcessor/NtYieldExecution,
  KeGetCurrentProcessType/KeSetCurrentProcessType, KeTlsAlloc/KeTlsFree/
  KeTlsGetValue/KeTlsSetValue, KfRaiseIrql/KfLowerIrql/KeRaiseIrqlToDpcLevel and
  KeSuspendThread/KeResumeThread, handle-based NtSuspendThread/NtResumeThread,
  KeQueryBasePriorityThread/
  KeSetBasePriorityThread/KeSetPriorityThread/KeSetDisableBoostThread/
  KeSetAffinityThread/KeEnterCriticalRegion/
  KeLeaveCriticalRegion, ExCreateThread/ExTerminateThread, and shared classic-pool
  ExAllocatePool/ExAllocatePoolWithTag/ExAllocatePoolTypeWithTag/ExFreePool/
  ExQueryPoolBlockSize,
  KeInitializeApc/KeInsertQueueApc/KeRemoveQueueApc, and
  KeInitializeDpc/KeInsertQueueDpc/KeRemoveQueueDpc, plus basic
  NtAllocateVirtualMemory/NtFreeVirtualMemory support for zero-filled, process-
  private reserve+commit regions and whole-region release, plus whole-region
  NtProtectVirtualMemory and NtQueryVirtualMemory, and shared kernel-pool
  ExAllocatePool/ExAllocatePoolWithTag/ExAllocatePoolTypeWithTag/ExFreePool/
  ExQueryPoolBlockSize. Pool allocations are 16-byte aligned, zero-filled,
  visible in every process address space and released by exact base address;
  classic pool types 0-6 are accepted while session/special pool variants remain
  unsupported. These memory shims marshal
  guest pointers, page-round requests, preserve original allocation protection
  separately from current protection, and roll back failed allocation/protection
  writeback. Reserve-only, commit-only, decommit, partial-range protection and pool
  semantics remain unsupported.
  The shims write guest dispatcher state, enforce process and mutant ownership,
  support wait-any/wait-all over up to 64 objects, handle NT relative/absolute
  timeouts and report semaphore overflow as STATUS_TOO_MANY_POSTS.
  Multi-object waits materialize guest X_KWAIT_BLOCK arrays for the call duration
  and restore the caller's original bytes afterward; live per-object wait-list
  linking remains host-managed. Alertable waits/delays return STATUS_KERNEL_APC for
  pending kernel APCs; user APCs return STATUS_USER_APC only for user-mode waits.
  APC insertion wakes the host wait condition without a lost-notification race.
  Thread and process termination wake blocking guest waits and return
  STATUS_THREAD_IS_TERMINATING without attempting to re-ready terminated scheduler
  threads. The kernel APC trampoline test also verifies that guest kernel APC
  routines can rewrite normal-routine/context/argument locals before chaining to
  the normal routine.
  KeSetEvent/KeSetEventBoostPriority retain the guest increment and apply a bounded
  wake boost when the waiter has no pending priority decay and boost is enabled; the
  boost is capped by KTHREAD max_dynamic_priority. Priority-decay timing and quantum
  reset fidelity remain outstanding. Abandoned mutants are acquired with
  STATUS_ABANDONED_WAIT_0 plus the selected object index, and guest dispatcher state
  is synchronized after acquisition.
  STATUS_ALERTED interruption and APC rundown callbacks remain unsupported.
  Kernel APCs are dispatched at the next guest instruction boundary after the
  alertable wait returns. Guest timer expirations now enqueue their associated
  DPCs at PPC instruction boundaries, preserve the guest-requested target CPU and
  timer address as argument 1, and dispatch the callback through the guest DPC
  trampoline only on the selected Xenon processor.
- Kernel module registry with case-insensitive module/export lookup and both
  name- and ordinal-based symbol resolution for xboxkrnl/xam import binding.
- Generated reference catalog for all 922 xboxkrnl and 1,741 xam exports,
  retaining ordinals, names and function/variable classifications; all catalog
  entries remain explicitly unimplemented until a native Rust shim is bound.
- Thread-safe object/export tables that are independent of the host OS.
- PPC call-argument reader and trap-completion tests verify the Xenon stack
  offset, 32/64-bit big-endian argument widths, register truncation, contextual
  syscall dispatch and unmapped-stack rejection;
- integrated process-owned quantum tests verify execute-permission-aware fetch,
  PPC state restore/save, instruction-budget accounting and scheduler yield;
- six-processor quantum-round tests verify bounded execution on each Xenon CPU,
  independent interpreter contexts and PPC context migration between processors;
- DPC tests verify deferred delivery above DISPATCH_LEVEL and automatic callback
  dispatch at the first guest instruction boundary after IRQL is lowered;
- APC/DPC guest export lifecycle tests cover initialization, enqueue, duplicate
  rejection, dequeue/removal and guest-memory field writeback. Additional tests
  cover automatic callback delivery, IRQL/nesting behavior, callback cleanup on
  thread teardown, timer-DPC processor affinity, alertable wait/delay interruption,
  and lossless APC wake notification around condition-variable waits.

## Current automated tests

The kernel module contains focused tests for:
- X_KWAIT_BLOCK/LIST_ENTRY endian and size checks, unknown wait-type preservation, and truncated-buffer rejection;
- X_KTHREAD size/offset/state validation, current-CPU/PRCB pointer big-endian layout, truncated-buffer rejection, opaque VMX/FPU byte preservation, and scheduler-to-guest state synchronization;
- X_KPCR/X_KPRCB size, embedded offset, big-endian scheduler/IPI field codecs and opaque-byte preservation, plus shared per-CPU blocks, cross-process visibility and migration across all six Xenon processors;
- X_KSEMAPHORE/X_KMUTANT/X_KTIMER size, field offsets, list initialization and guest-memory lifecycle writeback;
- manual and auto-reset event semantics;
- semaphore count and maximum handling plus guest X_KSEMAPHORE limit writeback;
- recursive mutant ownership, guest owner-pointer synchronization, abandonment on thread termination and abandoned-wait acquisition;
- handle generation and stale handles;
- named object lookup/close;
- wait-all atomic consumption;
- waking a blocked waiter from another host thread, including cancellation by guest thread or process termination;
- timer expiration and auto-reset plus guest X_KTIMER due-time/DPC/period writeback, six-CPU DPC queue isolation, and timer-DPC execution on a selected nonzero Xenon processor;
- guest-thread lifecycle validation, handle-based NtSuspendThread/NtResumeThread
  previous-count writeback and rollback on invalid guest output pointers, and
  process-owned virtual-region allocate/query/protect/unmap behavior;
- kernel export registration and dispatch, including handle-based NtSuspendThread/
  NtResumeThread with previous-count writeback and rollback on invalid output pointers;

## Not yet implemented

This is the dispatcher/object foundation, not a complete Xbox 360 kernel.
Remaining work includes:
- automatic integration of the quantum API into the emulator's main CPU loop,
  hardware exception entry/return, fully preemptive scheduling, APC rundown callbacks
  and processor-control/IPI semantics; shared per-CPU KPCR/KPRCB ownership,
  cross-process backing, scheduler r13 rebinding and KTHREAD current-CPU/PRCB
  synchronization are implemented. Process creation still needs loader, kernel
  heap and process ABI structures;
- full NT/Xbox dispatcher semantics and live guest wait-list linking; STATUS_ALERTED
  interruption, kernel-APC continuation inside waits, wait-reason fidelity, IRQL
  semantics beyond basic per-thread raise/lower/DPC-level handling, and spin-lock
  behavior;
- live guest wait-list manipulation, full wait-block linking/rundown, remaining dispatcher
  object lifecycle edge cases, and ABI layouts beyond the currently modeled
  X_KTHREAD/X_KWAIT_BLOCK/X_KPCR/X_KPRCB/X_KSEMAPHORE/X_KMUTANT/X_KTIMER structures;
- kernel module lifecycle and the remaining xboxkrnl/xam API implementations
  beyond the currently bound dispatcher, APC and DPC shims; guest import-table
  patching and automatic routing of surfaced PPC traps from the live CPU loop;
  complete call marshalling still needs per-export signature metadata and automatic
  integration of typed stack arguments;
- complete NT virtual-memory syscall semantics (reserve-only/commit-only/decommit,
  the full allocation-flag set, arbitrary-range protection/query and pool behavior),
  kernel pool allocators beyond the current shared classic-pool subset, MMIO and
  page-granular protection;
- file/device objects, VFS integration, notifications, symbolic links and
  title-specific services;
- differential tests against Xenia Canary and real-title boot validation.

## Compatibility boundary

The wait dispatcher is a deterministic host-side model. Guest PPC register snapshots,
one-instruction syscall stepping, bounded schedule/restore/step/yield quanta and
APC/DPC callback delivery at guest instruction boundaries are connected. The
emulator's outer CPU loop must still invoke the quantum API with the correct
process-memory provider and syscall resolver; hardware exception entry/return
remains outside this kernel runtime. Timer precision is bounded by the host
condition-variable scheduler. No claim of Xbox 360 game compatibility is made by
these primitives alone.

## Acceptance gate for the full kernel stage

The stage is not complete until guest ABI layouts and call marshalling are
validated, required xboxkrnl/xam exports are inventoried and implemented or
explicitly classified, guest thread execution is connected to the PPC runtime,
and Linux plus Windows CI and integration tests pass.
