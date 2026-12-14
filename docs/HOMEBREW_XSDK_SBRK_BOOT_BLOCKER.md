# Homebrew guest boot diagnostics: resolved PPC TLS recursion (2026-12-14)

## Reproduction

- Public, freely released fixture: `xenosworks/homebrew-app-store` release `v0.1.0.0`.
- Run `xenia-rust probe-title upstream-homebrew.xex` on Windows or Linux.
- The guest requests `NtAllocateVirtualMemory(MEM_RESERVE)` for `0x1F000000` (496 MiB). This follows from `MmQueryStatistics.title.available_pages = 0x1F000` multiplied by 4096.
- **Historical pre-fix behavior:** the unmodified executable recursively requested the same 496 MiB, typically 1,364 allocations, until a Data Storage exception at `0x300` with DAR `0x0000FFC0` around instruction 412,170. This was before the PPC X-form logical operand bug was fixed. A green inspection workflow is **not** boot evidence.

## Verified upstream XSDK ordering problem

The fixture uses XSDK's `src/sbrk.c` `reserve_heap()`:

1. Queries available pages.
2. Reserves the title heap with `NtAllocateVirtualMemory(..., MEM_RESERVE, ...)`.
3. Calls `xsdk_log_write("sbrk: the heap may grow ...")`.
4. **Only after the logging call**, initializes `heap_base`, `heap_end`, `heap_break` and `heap_committed`.

XSDK's `src/log.c` uses `vsnprintf` in `xsdk_log_write`. In the observed guest execution this path reenters heap initialization before `heap_base` has been set, causing repeated reservations and stack exhaustion. The exact format string was recovered from the released XEX's guest memory.

This XSDK initialization order is a potential reentry hazard and should be independently hardened upstream by initializing the four heap-state fields before logging. **It was not the sole proven cause of the observed repeated allocations.** Once Rust's PPC logical X-form operand bug was corrected, the *unmodified* guest made only **one** virtual allocation attempt before reaching a different exception. The prior attribution of the 1,364-allocation recursion solely to upstream XSDK was therefore too strong.

## Emulator-side correction

The Rust memory manager now represents `MEM_RESERVE` without immediately allocating large host buffers. It supports page-aligned partial `MEM_COMMIT` within a larger reserved range by splitting the guest range into committed and uncommitted subregions. `MEM_RELEASE` releases the fragments of the original reservation together. Regression tests reserve 496 MiB, commit two 64 KiB segments and release the whole allocation.

This matters because XSDK's `commit_heap()` commits its reserved range in **64 KiB increments**, not all 496 MiB at once. Commit and reservation must remain semantically separate.

## Controlled diagnostic (not a compatibility fix)

For this exact released fixture, `probe-title upstream-homebrew.xex --diagnostic-skip-xsdk-sbrk-log` replaces the known PPC `bl` instruction at `0x8238D600` (original opcode `0x4BFB2571`) with a `nop` **only in the diagnostic's decoded image**.

The probe's unmodified mode does not patch anything. **Before** the interpreter fix, this experimental bypass reduced allocation attempts from 1,364 to one, but a second TLS-driven recursive stack overflow remained after 238,324 instructions. **After** the interpreter fix, baseline makes one allocation before a *Program* exception (PC `0x800`, SRR0 `0x82373C9C`, at instruction 800), while bypass mode makes two allocations and continues to a separate guest execution error at PC `0x82343F48` after 2,352 instructions. Neither is boot success; never enable this bypass implicitly in the normal title loader.

The workflow keeps separate baseline and experiment logs on **Windows and Linux**, and uploads both. Inspect `homebrew-guest-probe.log` and `homebrew-xsdk-bypass.log`.

## Remaining prerequisites

- Fix/rebuild the upstream XSDK homebrew guest binary (or test a second independent, known-good homebrew) rather than hiding the defect inside the emulator.
- **Resolved:** the post-bypass TLS recursion was eliminated by correcting PPC logical X-form operands (`RS` and `RB`, not stale `RA`) in `rust/xenia-core/src/cpu.rs`.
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

### Proven root cause and fix

The guest used `mr r9,r3` (encoded as `or r9,r3,r3`, opcode
`0x7C691B78`) while creating a newlib pthread TLS key. The Xenon
logical X-form instruction uses **RS and RB as sources** and **RA as
destination**. The Rust interpreter incorrectly used the *previous RA*
as its first source. As a result, with `r3=1` and stale
`r9=0x82390000`, it computed `r9=0x82390001` rather than `1`.

The bad value was stored at guest address `0x8239CF08` and passed
back to `KeTlsSetValue(0x82390001, _impure_ptr)`; the kernel correctly
rejected the invalid slot. Newlib's per-thread reentrancy pointer
was never set, and the guest repeatedly entered the allocation and
locking code until its stack overflowed. This was **a CPU interpreter
defect**, not a justification to mask invalid TLS slots in the kernel.

The fix switches all eight logical X-form opcodes (and, andc, nor, eqv,
xor, orc, or, nand) to source from `RS` and `RB`, preserving only
`RA` as the destination. Tests cover all eight operations with stale
destination values, plus the exact `mr` opcode from the XEX. The
authentic homebrew diagnostics now show `r9=1`, a stored TLS key of
`1`, `KeTlsSetValue` returning `1`, no recursive stack growth,
and no second `0x300` stack-fault loop. Windows and Linux reproduce
the corrected behavior in Actions run `49333574041`.

These are bounded diagnostics, **not** a complete title boot. Current
remaining blockers are the separate program exception in unmodified
mode and guest execution error reached by bypass mode. The XSDK
`sbrk` initialization-order risk should still be independently
addressed upstream. Do not silently patch the guest or count green
inspection workflows as playable game evidence.

