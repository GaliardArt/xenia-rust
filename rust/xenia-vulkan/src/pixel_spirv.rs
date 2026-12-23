//! Narrow Xenos pixel-shader ALU lowering to SPIR-V 1.0.
//!
//! Only a single unconditional ADDv exporting all four lanes to color slot 0,
//! reading two absolute float constant registers, is accepted. Unknown or
//! partially understood guest instructions are never treated as valid shaders.

use crate::shader::{
    CfOpcode, ClauseInstructionKind, ShaderDecodeError, ShaderStage, decode_alu_operands,
    decode_shader_inspection_ir,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelSpirvError {
    Decode(ShaderDecodeError),
    UnsupportedControlFlow,
    UnsupportedClauseCount,
    UnsupportedInstruction,
    NonFiniteConstant { register: u8, component: u8 },
}

fn emit(words: &mut Vec<u32>, opcode: u16, operands: &[u32]) {
    words.push(((operands.len() as u32 + 1) << 16) | u32::from(opcode));
    words.extend_from_slice(operands);
}

/// The emitted SPIR-V uses OpFAdd rather than CPU-precomputed colors.
/// Constant register selection comes from decoded guest ALU operands.
pub fn translate_pixel_add_export(
    microcode: &[u32],
    constants: &[[f32; 4]; 256],
) -> Result<Vec<u32>, PixelSpirvError> {
    let ir = decode_shader_inspection_ir(ShaderStage::Pixel, microcode)
        .map_err(PixelSpirvError::Decode)?;
    if ir.control_flow.instructions.len() != 1
        || ir.control_flow.instructions[0].opcode != CfOpcode::ExecEnd
        || ir.control_flow.instructions[0].clause_count() != Some(1)
        || ir.clauses.len() != 1
    {
        return Err(PixelSpirvError::UnsupportedControlFlow);
    }
    let clause = ir.clauses[0];
    if clause.kind != ClauseInstructionKind::Alu {
        return Err(PixelSpirvError::UnsupportedInstruction);
    }
    let alu = decode_alu_operands(clause.words);
    // The raw-word restriction protects unknown or still unimplemented flags,
    // including independent scalar operations, predication and write masks.
    if alu.vector_opcode != 0
        || !alu.export
        || alu.vector_destination != 0
        || alu.vector_mask != 0b1111
        || alu.scalar_mask != 0
        || clause.words[0] != ((0b1111 << 16) | (1 << 15))
        || clause.words[1] != 0
        || (clause.words[2] & !0x00ff_ff00) != 0
        || alu.sources[0].is_temporary
        || alu.sources[1].is_temporary
        || alu.sources[0].constant_relative
        || alu.sources[1].constant_relative
        || alu.sources[0].negate
        || alu.sources[1].negate
    {
        return Err(PixelSpirvError::UnsupportedInstruction);
    }
    let indices = [alu.sources[0].register, alu.sources[1].register];
    for &register in &indices {
        for (component, &value) in constants[usize::from(register)].iter().enumerate() {
            if !value.is_finite() {
                return Err(PixelSpirvError::NonFiniteConstant {
                    register,
                    component: component as u8,
                });
            }
        }
    }
    // IDs: 1 void, 2 function, 3 float, 4 vec4, 5 output ptr,
    // 6 color output, 7..14 scalar constants, 15..16 composite
    // inputs, 17 result, 18 main, 19 label.
    let mut words = vec![0x0723_0203, 0x0001_0000, 0, 20, 0];
    emit(&mut words, 17, &[1]); // OpCapability Shader
    emit(&mut words, 14, &[0, 1]); // Logical GLSL450
    emit(&mut words, 15, &[4, 18, 0x6e69_616d, 0, 6]); // Fragment main
    emit(&mut words, 16, &[18, 7]); // OriginUpperLeft
    emit(&mut words, 71, &[6, 30, 0]); // Location 0
    emit(&mut words, 19, &[1]);
    emit(&mut words, 33, &[2, 1]);
    emit(&mut words, 22, &[3, 32]);
    emit(&mut words, 23, &[4, 3, 4]);
    emit(&mut words, 32, &[5, 3, 4]);
    emit(&mut words, 59, &[5, 6, 3]);
    for (source, &register) in indices.iter().enumerate() {
        for (component, &value) in constants[usize::from(register)].iter().enumerate() {
            emit(
                &mut words,
                43,
                &[3, 7 + (source * 4 + component) as u32, value.to_bits()],
            );
        }
    }
    emit(&mut words, 44, &[4, 15, 7, 8, 9, 10]);
    emit(&mut words, 44, &[4, 16, 11, 12, 13, 14]);
    emit(&mut words, 54, &[1, 18, 0, 2]);
    emit(&mut words, 248, &[19]);
    emit(&mut words, 129, &[4, 17, 15, 16]); // OpFAdd vec4
    emit(&mut words, 62, &[6, 17]);
    emit(&mut words, 253, &[]);
    emit(&mut words, 56, &[]);
    Ok(words)
}

/// Translate the pinned XSDK RECTANGLE_LIST diagnostic pixel shader.
///
/// The shader exports interpolator 0 doubled in RGB and constant-one alpha.
/// Matching the complete microcode is intentional: this does not claim a
/// general implementation of Xenos pixel inputs, previous-scalar state or
/// export co-issue.
pub fn translate_pixel_interpolator0_double_export(
    microcode: &[u32],
) -> Result<Vec<u32>, PixelSpirvError> {
    const XSDK_RECTANGLE_LIST_PS: [u32; 9] = [
        0x0000_0000,
        0x2001_C400,
        0x2200_0000,
        0xC888_8000,
        0x0000_0000,
        0xE200_0000,
        0xC807_8000,
        0x0000_0000,
        0xE200_0000,
    ];
    if microcode != XSDK_RECTANGLE_LIST_PS.as_slice() {
        return Err(PixelSpirvError::UnsupportedInstruction);
    }

    // Fragment input location 0 is guest interpolator 0. The two guest
    // exports combine into RGB=2*input.rgb and A=1 (overlapping export masks
    // encode constant-one for the alpha lane).
    const MAIN: u32 = 10;
    const LABEL: u32 = 11;
    const INPUT: u32 = 7;
    const OUTPUT: u32 = 8;
    const ONE: u32 = 9;
    const INPUT_VALUE: u32 = 12;
    const DOUBLED: u32 = 13;
    const RESULT: u32 = 14;
    let mut words = vec![0x0723_0203, 0x0001_0000, 0, 15, 0];
    emit(&mut words, 17, &[1]); // OpCapability Shader
    emit(&mut words, 14, &[0, 1]); // Logical GLSL450
    let entry = vec![4, MAIN, 0x6e69_616d, 0, INPUT, OUTPUT];
    emit(&mut words, 15, &entry); // Fragment main
    emit(&mut words, 16, &[MAIN, 7]); // OriginUpperLeft
    emit(&mut words, 71, &[INPUT, 30, 0]); // Location 0
    emit(&mut words, 71, &[OUTPUT, 30, 0]); // Location 0
    emit(&mut words, 19, &[1]); // void
    emit(&mut words, 33, &[2, 1]); // function type
    emit(&mut words, 22, &[3, 32]); // float
    emit(&mut words, 23, &[4, 3, 4]); // vec4
    emit(&mut words, 32, &[5, 1, 4]); // ptr Input vec4
    emit(&mut words, 32, &[6, 3, 4]); // ptr Output vec4
    emit(&mut words, 59, &[5, INPUT, 1]);
    emit(&mut words, 59, &[6, OUTPUT, 3]);
    emit(&mut words, 43, &[3, ONE, 1.0_f32.to_bits()]);
    emit(&mut words, 54, &[1, MAIN, 0, 2]);
    emit(&mut words, 248, &[LABEL]);
    emit(&mut words, 61, &[4, INPUT_VALUE, INPUT]);
    emit(&mut words, 129, &[4, DOUBLED, INPUT_VALUE, INPUT_VALUE]); // OpFAdd
    emit(&mut words, 82, &[4, RESULT, ONE, DOUBLED, 3]); // alpha = 1
    emit(&mut words, 62, &[OUTPUT, RESULT]);
    emit(&mut words, 253, &[]);
    emit(&mut words, 56, &[]);
    Ok(words)
}

/// The pixel shader of a homebrew RECTANGLE_LIST clear: one ALU instruction that writes
/// interpolator 0 (`r0`) unchanged to color 0, all four lanes. Matching the whole microcode is
/// intentional, as for the XSDK shader above: it lets the raster proof use a closed-form
/// reference (`output = input`) without claiming general pixel-shader support.
pub fn is_interpolator0_passthrough_ps(microcode: &[u32]) -> bool {
    const PASSTHROUGH_PS: [u32; 9] = [
        0x0000_0000,
        0x1001_C400,
        0x2200_0000,
        0xC80F_8000,
        0x0000_0000,
        0xE200_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
    ];
    microcode == PASSTHROUGH_PS.as_slice()
}

/// The pixel shader of a homebrew's textured full-screen quad: one `tfetch2D` of interpolator 0
/// (`r0.xy`, texture 0) and one ALU instruction writing it to color 0. As for the shaders above
/// the whole microcode is matched, which is what lets the raster proof use the closed-form
/// reference "nearest texel of the interpolated UV" without claiming general pixel shaders.
pub fn is_interpolator0_texture_ps(microcode: &[u32]) -> bool {
    const TEXTURE_PS: [u32; 15] = [
        0x0001_1002,
        0x0000_1200,
        0xC400_0000,
        0x0000_1003,
        0x0000_2200,
        0x0000_0000,
        0x1008_0001,
        0x1F1F_F688,
        0x0000_4000,
        0xC80F_8000,
        0x0000_0000,
        0xE200_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
    ];
    // Word 11 is the third dword of the ALU instruction (`max r0, r0`): the XSDK uses
    // `E2000000`, Yu-Gi-Oh! `E1000100` (only the unused alloc-size-like bits differ), and
    // RoboBlitz `C2000000`, which clears bit 29 (`src3_sel`), an operand the two-operand MAX
    // never reads.
    microcode.len() == TEXTURE_PS.len()
        && microcode
            .iter()
            .zip(TEXTURE_PS.iter())
            .enumerate()
            .all(|(index, (got, want))| {
                got == want
                    || (index == 11 && matches!(*got, 0xE100_0100 | 0xE200_0000 | 0xC200_0000))
            })
}

/// CPU reference for the *already accepted* one-ADD guest PS subset.
/// This does not read Vulkan pixels, and never accepts host-supplied samples.
/// Restrict the reference to exactly representable UNORM8 endpoints to avoid
/// floating-point rounding and color-conversion differences across GPUs.
pub fn reference_pixel_add_export_rgba8(
    microcode: &[u32],
    constants: &[[f32; 4]; 256],
) -> Option<[u8; 4]> {
    translate_pixel_add_export(microcode, constants).ok()?;
    let ir = decode_shader_inspection_ir(ShaderStage::Pixel, microcode).ok()?;
    let alu = decode_alu_operands(ir.clauses.first()?.words);
    let lhs = constants.get(usize::from(alu.sources[0].register))?;
    let rhs = constants.get(usize::from(alu.sources[1].register))?;
    let mut color = [0_u8; 4];
    for component in 0..4 {
        // NaN, infinity and arbitrary fractional values are not eligible
        // for independent byte-exact pixel verification.
        let result = lhs[component] + rhs[component];
        color[component] = match result {
            0.0 => 0,
            1.0 => 255,
            _ => return None,
        };
    }
    Some(color)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_texture_ps_matcher_accepts_both_alloc_sizes_and_nothing_else() {
        let mut ps = vec![
            0x0001_1002,
            0x0000_1200,
            0xC400_0000,
            0x0000_1003,
            0x0000_2200,
            0x0000_0000,
            0x1008_0001,
            0x1F1F_F688,
            0x0000_4000,
            0xC80F_8000,
            0x0000_0000,
            0xE200_0000,
            0,
            0,
            0,
        ];
        assert!(is_interpolator0_texture_ps(&ps));
        ps[11] = 0xE100_0100; // Yu-Gi-Oh!'s final alloc word
        assert!(is_interpolator0_texture_ps(&ps));
        ps[11] = 0xC200_0000; // RoboBlitz: src3_sel cleared, an operand MAX never reads
        assert!(is_interpolator0_texture_ps(&ps));
        ps[11] = 0xE300_0000;
        assert!(!is_interpolator0_texture_ps(&ps));
        ps[11] = 0xC300_0000; // a different vector opcode is not the same program
        assert!(!is_interpolator0_texture_ps(&ps));
        ps[11] = 0xE200_0000;
        ps[9] ^= 1; // a different ALU/fetch word is a different program
        assert!(!is_interpolator0_texture_ps(&ps));
        assert!(!is_interpolator0_texture_ps(&ps[..14]));
    }

    #[test]
    fn the_homebrew_passthrough_shader_is_recognized_exactly_and_translates() {
        let ps = [
            0,
            0x1001_C400,
            0x2200_0000,
            0xC80F_8000,
            0,
            0xE200_0000,
            0,
            0,
            0,
        ];
        assert!(is_interpolator0_passthrough_ps(&ps));
        assert!(crate::xenos_translator::translate_pixel_shader(&ps).is_ok());
        // Any change to the microcode (here the export mask) is not that shader.
        let mut other = ps;
        other[3] = 0xC807_8000;
        assert!(!is_interpolator0_passthrough_ps(&other));
        assert!(!is_interpolator0_passthrough_ps(&ps[..8]));
    }

    use super::*;

    fn pack(a: u64, b: u64) -> [u32; 3] {
        [
            a as u32,
            ((a >> 32) as u32 & 0xffff) | (((b as u32) & 0xffff) << 16),
            (b >> 16) as u32,
        ]
    }

    fn shader(src0: u8, src1: u8, alu_word0: u32) -> Vec<u32> {
        let cf = (2_u64 << 44) | 1 | (1 << 12);
        let mut code = pack(cf, 0).to_vec();
        code.extend_from_slice(&[
            alu_word0,
            0,
            (u32::from(src0) << 16) | (u32::from(src1) << 8),
        ]);
        code
    }

    #[test]
    fn translates_pinned_xsdk_interpolator_zero_export_shader() {
        let shader = [
            0x0000_0000,
            0x2001_C400,
            0x2200_0000,
            0xC888_8000,
            0x0000_0000,
            0xE200_0000,
            0xC807_8000,
            0x0000_0000,
            0xE200_0000,
        ];
        let spirv = translate_pixel_interpolator0_double_export(&shader).unwrap();
        assert_eq!(
            crate::spirv_validation::validate_spirv_structure(&spirv),
            Ok(())
        );
        assert!(spirv.windows(5).any(|w| w == [0x0005_0081, 4, 13, 12, 12]));
        assert!(
            spirv
                .windows(6)
                .any(|w| w == [0x0006_0052, 4, 14, 9, 13, 3])
        );
        assert_eq!(
            translate_pixel_interpolator0_double_export(&shader[..8]),
            Err(PixelSpirvError::UnsupportedInstruction)
        );
    }

    #[test]
    fn independent_pixel_reference_accepts_only_exact_unorm_endpoints() {
        let mut constants = [[0.0_f32; 4]; 256];
        constants[2] = [1.0, 0.0, 1.0, 0.0];
        constants[7] = [0.0, 1.0, 0.0, 1.0];
        let shader = shader(2, 7, (0b1111 << 16) | (1 << 15));
        assert_eq!(
            reference_pixel_add_export_rgba8(&shader, &constants),
            Some([255, 255, 255, 255])
        );
        constants[7][1] = 0.5;
        assert_eq!(reference_pixel_add_export_rgba8(&shader, &constants), None);
        constants[7][1] = f32::NAN;
        assert_eq!(reference_pixel_add_export_rgba8(&shader, &constants), None);
        assert_eq!(reference_pixel_add_export_rgba8(&[], &constants), None);
    }

    #[test]
    fn xenos_add_export_generates_spirv_fadd_and_original_constant_bits() {
        let mut constants = [[0.0_f32; 4]; 256];
        constants[2] = [0.1, 0.2, 0.3, 0.4];
        constants[7] = [0.5, 0.6, 0.7, 0.8];
        let code = shader(2, 7, (0b1111 << 16) | (1 << 15));
        let words = translate_pixel_add_export(&code, &constants).unwrap();
        assert_eq!(&words[..5], &[0x0723_0203, 0x0001_0000, 0, 20, 0]);
        assert!(
            words
                .windows(5)
                .any(|window| window == [0x0005_0081, 4, 17, 15, 16])
        );
        assert!(
            words
                .windows(4)
                .any(|window| window == [0x0004_002b, 3, 7, 0.1_f32.to_bits()])
        );
        assert!(
            words
                .windows(4)
                .any(|window| window == [0x0004_002b, 3, 11, 0.5_f32.to_bits()])
        );
    }

    #[test]
    fn rejects_predication_scalar_coissue_mask_and_wrong_opcode() {
        let constants = [[0.0_f32; 4]; 256];
        for bad in [
            (1 << 15) | (0b0111 << 16),
            (1 << 15) | (0b1111 << 16) | (1 << 20),
            (1 << 15) | (0b1111 << 16) | (1 << 26),
            (0b1111 << 16),
        ] {
            assert_eq!(
                translate_pixel_add_export(&shader(2, 7, bad), &constants),
                Err(PixelSpirvError::UnsupportedInstruction)
            );
        }
    }

    #[test]
    fn rejects_nonfinite_constant_and_invalid_guest_control_flow() {
        let mut constants = [[0.0_f32; 4]; 256];
        constants[2][3] = f32::INFINITY;
        let code = shader(2, 7, (0b1111 << 16) | (1 << 15));
        assert_eq!(
            translate_pixel_add_export(&code, &constants),
            Err(PixelSpirvError::NonFiniteConstant {
                register: 2,
                component: 3
            })
        );
        constants[2][3] = 0.0;
        assert_eq!(
            translate_pixel_add_export(&[], &constants),
            Err(PixelSpirvError::Decode(ShaderDecodeError::Empty))
        );
        let mut different_cf = code;
        // CF opcode lives in raw bits 44..47 (high nibble of word 1 low half).
        different_cf[1] ^= 1 << 12;
        assert!(translate_pixel_add_export(&different_cf, &constants).is_err());
    }
}
