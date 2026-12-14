# Homebrew boot blocker: XSDK `sbrk` bootstrap recursion (2026-12-14)

## Reproduction

- Public, freely released fixture: `xenosworks/homebrew-app-store` release `v0.1.0.0`.
- Run `xenia-rust probe-title upstream-homebrew.xex` on Windows or Linux.
- The guest requests `NtAllocateVirtualMemory(MEM_RESERVE)` for `0x1F000000` (496 MiB). This follows from `MmQueryStatistics.title.available_pages = 0x1F000` multiplied by 4096.
- The unmodified executable recursively requests the same 496 MiB, typically 1,364 allocations, until a Data Storage exception at `0x300` with DAR `0x0000FFC0` around instruction 412,170. A green inspection workflow is **not** boot evidence.

## Verified upstream XSDK ordering problem

The fixture uses XSDK's `src/sbrk.c` `reserve_heap()`:

1. Queries available pages.
2. Reserves the title heap with `NtAllocateVirtualMemory(..., MEM_RESERVE, ...)`.
3. Calls `xsdk_log_write("sbrk: the heap may grow ...")`.
4. **Only after the logging call**, initializes `heap_base`, `heap_end`, `heap_break` and `heap_committed`.

XSDK's `src/log.c` uses `vsnprintf` in `xsdk_log_write`. In the observed guest execution this path reenters heap initialization before `heap_base` has been set, causing repeated reservations and stack exhaustion. The exact format string was recovered from the released XEX's guest memory.

This is an **upstream guest SDK initialization defect**, not an instruction-limit problem. A proposed upstream correction is to initialize all four heap-state fields immediately after a successful reservation and **before** issuing the log, so logging cannot reenter an uninitialized heap. A regression test should exercise logging with newlib's allocator active.

## Emulator-side correction

The Rust memory manager now represents `MEM_RESERVE` without immediately allocating large host buffers. It supports page-aligned partial `MEM_COMMIT` within a larger reserved range by splitting the guest range into committed and uncommitted subregions. `MEM_RELEASE` releases the fragments of the original reservation together. Regression tests reserve 496 MiB, commit two 64 KiB segments and release the whole allocation.

This matters because XSDK's `commit_heap()` commits its reserved range in **64 KiB increments**, not all 496 MiB at once. Commit and reservation must remain semantically separate.

## Controlled diagnostic (not a compatibility fix)

For this exact released fixture, `probe-title upstream-homebrew.xex --diagnostic-skip-xsdk-sbrk-log` replaces the known PPC `bl` instruction at `0x8238D600` (original opcode `0x4BFB2571`) with a `nop` **only in the diagnostic's decoded image**.

The probe's unmodified mode does not patch anything. The experimental bypass reduced allocation attempts from **1,364 to 1**, confirming the initialization logging recursion. However, a later stack exception still occurs (observed after roughly 238,324 instructions). This is **not boot success** and requires independent debugging; do not enable this patch implicitly in the normal title loader.

The workflow keeps separate baseline and experiment logs on **Windows and Linux**, and uploads both. Inspect `homebrew-guest-probe.log` and `homebrew-xsdk-bypass.log`.

## Remaining prerequisites

- Fix/rebuild the upstream XSDK homebrew guest binary (or test a second independent, known-good homebrew) rather than hiding the defect inside the emulator.
- Investigate the separate post-bypass recursion, especially the guest TLS/newlib logging path and guest ABI.
- Implement `MEM_DECOMMIT` and generalized per-page protect/commit semantics as actual titles require them.
- Require functional initialization evidence (guest main loop, renderer or menu), not a successful bounded diagnostic or green CI workflow, before claiming a complete boot.

## Independent post-bypass guest recursion (instrumented 2026-12-14)

The opt-in `--diagnostic-trace-xsdk-reentry` option samples repeated
guest PCs, hit counts, SP, LR, r3/r4 and r13 (first three and powers of two).
It does not modify guest instructions. Use alongside the existing
`--diagnostic-skip-xsdk-sbrk-log` experiment. Both Windows and Linux
reproduced the same pattern in Actions run 49329859021.

- Guest call-chain checkpoints: `0x82345370` -> `0x8235CB48` ->
  `0x8235D4A0` -> `0x82345104`, cycling while SP decreases.
- The first visits are at instructions 212, 219, 232 and 241, before the
  diagnostic encounters the XSDK `sbrk` log call at instruction 462.
- Each checkpoint has 1,024 observed hits by instruction ~152,800.
  Between hits 512 and 1,024 at `0x82345370` the sequence consumes
  149 instructions per visit and 0x290 (656) bytes of stack per visit.
- After the `sbrk` log bypass there is only **one** virtual reservation,
  and the second failure remains `srr0=0x8235D4A4`, `dar=0xFFC0`,
  `pc=0x300`, after 238,324 instructions. This is a guest recursion and
  stack exhaustion, **not evidence of a second reservation loop**.
- The constant at `0x8239CEB4` begins with byte `0x01`; it is **not**
  a readable diagnostic string. The exact guest function identity at
  `0x82345100` remains unproven without symbols/disassembly.

XSDK's public source initializes newlib, TLS and logging in
`src/start.c`, `src/reent.c`, `src/pthread.c` and `src/lock.c`. The
`__getreent` / allocator / newlib locking path is a focused hypothesis,
**not yet a proven causal attribution**. Next isolate the guest function
responsible for the repeated calls using a symbolized XSDK build or a
second independently built homebrew XEX, and compare it against native
behavior. Do not patch `0x8235D4A0` in the standard loader, return
success on an exception, or claim that a green inspection job means boot.
