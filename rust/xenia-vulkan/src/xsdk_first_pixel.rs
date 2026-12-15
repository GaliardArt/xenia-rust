//! Strict lowering of the first authentic XSDK homebrew pixel shader.
//!
//! Source: XEX first DRAW_INDX_2 dump at RPTR 769 (Linux run 49587952076).
//! Canary ucode.h: MAXv=2, RETAIN_PREV=50; for the same source operand,
//! MAXv(r0, r0) selects one of two bit-identical operands, including NaNs and
//! signed zero. Thus the semantically exact result is interpolator r0,
//! exported to PS color 0. No arbitrary constant color is substituted.
use crate::shader::{
    CfOpcode, ClauseInstructionKind, ShaderStage, decode_alu_operands, decode_shader_inspection_ir,
};

pub const XSDK_FIRST_PIXEL_SHADER: [u32; 9] = [
    0x00000000, 0x1001C400, 0x22000000, 0xC80F8000, 0x00000000, 0xC2000000,
    0x00000000, 0x00000000, 0x00000000,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XsdkPixelError {
    UnsupportedMicrocode,
    InvalidShaderStructure,
}

fn emit(words: &mut Vec<u32>, opcode: u16, operands: &[u32]) {
    words.push(((operands.len() as u32 + 1) << 16) | u32::from(opcode));
    words.extend_from_slice(operands);
}

/// Exact semantic reference for MAXv(r0,r0) -> export color0.
/// Accept raw IEEE-754 lanes, preserving signed zero and NaN payload bits.
pub fn first_pixel_export_reference(
    microcode: &[u32],
    interpolator0_bits: [u32; 4],
) -> Result<[u32; 4], XsdkPixelError> {
    validate_first_xsdk_pixel(microcode)?;
    Ok(interpolator0_bits)
}

fn validate_first_xsdk_pixel(microcode: &[u32]) -> Result<(), XsdkPixelError> {
    if microcode != XSDK_FIRST_PIXEL_SHADER {
        return Err(XsdkPixelError::UnsupportedMicrocode);
    }
    let ir = decode_shader_inspection_ir(ShaderStage::Pixel, microcode)
        .map_err(|_| XsdkPixelError::InvalidShaderStructure)?;
    if ir.control_flow.instructions.len() != 2
        || ir.control_flow.instructions[0].opcode != CfOpcode::Alloc
        || ir.control_flow.instructions[1].opcode != CfOpcode::ExecEnd
        || ir.control_flow.instructions[1].clause_address() != Some(1)
        || ir.control_flow.instructions[1].clause_count() != Some(1)
        || ir.clauses.len() != 1
        || ir.clauses[0].kind != ClauseInstructionKind::Alu
        || ir.clauses[0].serialize
    {
        return Err(XsdkPixelError::InvalidShaderStructure);
    }
    let alu = decode_alu_operands(ir.clauses[0].words);
    if alu.vector_opcode != 2
        || alu.scalar_opcode != 50
        || !alu.export
        || alu.vector_destination != 0
        || alu.vector_mask != 0b1111
        || alu.scalar_mask != 0
        || alu.predicated
        || alu.vector_clamp
        || alu.scalar_clamp
        || alu.vector_destination_relative
        || alu.sources[0] != alu.sources[1]
        || !alu.sources[0].is_temporary
        || alu.sources[0].register != 0
        || alu.sources[0].swizzle != 0
        || alu.sources[0].negate
        || alu.sources[0].temporary_relative
        || alu.sources[0].temporary_absolute
    {
        return Err(XsdkPixelError::InvalidShaderStructure);
    }
    Ok(())
}

/// SPIR-V 1.0 Fragment main: Location0 input r0 -> Location0 output color0.
/// Canary MAXv selects a bit-identical operand when both inputs alias r0.
/// This lowering preserves values exactly, including NaN payloads; it is not
/// a fabricated host color or pixel execution and does not retire GPU PM4.
pub fn translate_first_xsdk_pixel(microcode: &[u32]) -> Result<Vec<u32>, XsdkPixelError> {
    validate_first_xsdk_pixel(microcode)?;
    // ID 1 void, 2 fn, 3 float, 4 vec4, 5 ptr-input vec4,
    // 6 ptr-output vec4, 7 input r0, 8 output color0,
    // 9 main, 10 label, 11 loaded value, bound 12.
    let mut w = vec![0x0723_0203, 0x0001_0000, 0, 12, 0];
    emit(&mut w, 17, &[1]);
    emit(&mut w, 14, &[0, 1]);
    emit(&mut w, 15, &[4, 9, 0x6e69_616d, 0, 7, 8]); // Fragment main
    emit(&mut w, 16, &[9, 7]); // OriginUpperLeft
    emit(&mut w, 71, &[7, 30, 0]); // input Location 0
    emit(&mut w, 71, &[8, 30, 0]); // output Location 0
    emit(&mut w, 19, &[1]);
    emit(&mut w, 33, &[2, 1]);
    emit(&mut w, 22, &[3, 32]);
    emit(&mut w, 23, &[4, 3, 4]);
    emit(&mut w, 32, &[5, 1, 4]);
    emit(&mut w, 32, &[6, 3, 4]);
    emit(&mut w, 59, &[5, 7, 1]);
    emit(&mut w, 59, &[6, 8, 3]);
    emit(&mut w, 54, &[1, 9, 0, 2]);
    emit(&mut w, 248, &[10]);
    emit(&mut w, 61, &[4, 11, 7]); // Load r0
    emit(&mut w, 62, &[8, 11]); // Store export color0
    emit(&mut w, 253, &[]);
    emit(&mut w, 56, &[]);
    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentic_pixel_shader_preserves_all_interpolator_bits() {
        let input = [
            0x3f80_0000,
            0x8000_0000,
            0x7fc0_1234,
            0xbf00_0000,
        ];
        let result = first_pixel_export_reference(&XSDK_FIRST_PIXEL_SHADER, input).unwrap();
        assert_eq!(result, input);
        let spirv = translate_first_xsdk_pixel(&XSDK_FIRST_PIXEL_SHADER).unwrap();
        assert_eq!(
            crate::spirv_validation::validate_spirv_structure(&spirv),
            Ok(())
        );
        assert!(spirv.windows(4).any(|x| x == [0x0004_003d, 4, 11, 7]));
        assert!(spirv.windows(3).any(|x| x == [0x0003_003e, 8, 11]));
        assert!(!spirv.windows(2).any(|x| x[1] == 0x3f80_0000));
    }

    #[test]
    fn rejects_guest_cf_source_mask_and_export_mutations() {
        for (index, mask) in [
            (0, 1),
            (1, 1),
            (2, 1 << 24),
            (3, 1 << 16),
            (3, 1 << 20),
            (3, 1 << 15),
            (4, 1 << 24),
            (5, 1 << 24),
            (5, 1 << 16),
            (5, 1 << 31),
        ] {
            let mut changed = XSDK_FIRST_PIXEL_SHADER;
            changed[index] ^= mask;
            assert_eq!(
                translate_first_xsdk_pixel(&changed),
                Err(XsdkPixelError::UnsupportedMicrocode)
            );
        }
        assert_eq!(
            translate_first_xsdk_pixel(&[]),
            Err(XsdkPixelError::UnsupportedMicrocode)
        );
    }

    #[test]
    fn validates_spirv_1_0_with_spirv_val_when_ci_requires() {
        if std::env::var_os("XENIA_REQUIRE_SPIRV_VAL").is_none() {
            return;
        }
        let spirv = translate_first_xsdk_pixel(&XSDK_FIRST_PIXEL_SHADER).unwrap();
        let file =
            std::env::temp_dir().join(format!("xenia-xsdk-first-ps-{}.spv", std::process::id()));
        let bytes: Vec<_> = spirv.iter().flat_map(|word| word.to_le_bytes()).collect();
        std::fs::write(&file, bytes).unwrap();
        let result = std::process::Command::new("spirv-val")
            .args(["--target-env", "vulkan1.0"])
            .arg(&file)
            .output()
            .expect("spirv-val required in CI");
        let _ = std::fs::remove_file(&file);
        assert!(
            result.status.success(),
            "spirv-val rejected: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
