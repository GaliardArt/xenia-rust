# VMX / VMX128 implementation coverage

This document records the instruction-surface audit for project stage 4.

## Reference inventory

The opcode inventory is cross-checked against the preserved Xenia C++ reference:

- `src/xenia/cpu/ppc/ppc_opcode_table_gen.cc`
- `src/xenia/cpu/ppc/ppc_opcode_lookup_gen.cc`
- `src/xenia/cpu/ppc/ppc_emit_altivec.cc`
- `src/xenia/cpu/ppc/ppc_instr.h`

The Rust implementation is in `rust/xenia-core/src/cpu.rs`.

## Registered vector opcode forms

| Encoding form | Count | Rust dispatch |
|---|---:|---|
| VX | 115 | Primary opcode 4, XO decoder |
| VC | 13 | Primary opcode 4, compare decoder |
| VA | 14 | Primary opcode 4, VA operation decoder |
| X | 2 | VSCR move operations |
| VX128 | 34 | Primary opcode 5, VMX128 operation decoder |
| VX128_1 | 2 | Primary opcode 4, VMX128 register/memory selector |
| VX128_2 | 1 | VMX128 byte permutation |
| VX128_3 | 15 | Primary opcode 6, unary/conversion decoder |
| VX128_4 | 2 | Primary opcode 6, D3D pack/rotate-insert selectors |
| VX128_5 | 1 | Primary opcode 4, dedicated `vsldoi128` selector |
| VX128_P | 1 | Primary opcode 6, word permutation immediate |
| VX128_R | 5 | Primary opcode 6, vector compare decoder |
| **Total vector opcode entries** | **205** | **All inventoried** |

The vector memory inventory adds 32 registered classic and VMX128 indexed load/store forms. The exhaustive CPU test exercises all 205 vector entries and all 32 vector memory entries, for 237 instruction encodings.

## Semantic and architectural checks

The CPU regression suite covers:

- 128-register VMX128 register-field reconstruction.
- Integer lane arithmetic, carry, saturation, average, min/max and multiply/sum families.
- Logical, merge, permute, rotate, shift, splat, pack and unpack operations.
- Floating-point vector arithmetic, conversions, rounding, estimates and comparisons.
- NaN quieting/precedence, signed-zero behavior and VSCR.NJ handling.
- VSCR SAT sticky behavior and MFVSCR/MTVSCR.
- D3D packed-format encode/decode reference vectors.
- Full, partial and element vector memory operations, alignment and fault atomicity.
- All 16 `vsldoi128` immediate values using extended register indices.

The exhaustive inventory test is named
`all_vmx_and_vmx128_opcode_decoders_execute_without_unsupported_fallback`.
The dedicated `vsldoi128` regression is named
`vmx128_vsldoi_covers_all_immediates_and_extended_registers`.

## Scope of the 100% stage-4 claim

Stage 4 is complete when the registered VMX/VMX128 instruction inventory is implemented, the exhaustive decoder smoke test and semantic regression suite pass, and the Windows/Linux CI matrix passes. This is instruction-subsystem completion; whole-game compatibility and end-to-end GPU/kernel integration remain goals of later project stages.
