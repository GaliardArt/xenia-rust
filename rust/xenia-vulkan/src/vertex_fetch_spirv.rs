//! Strict Xenos fetch -> temporary ADDv -> position export lowering to SPIR-V.
//! Fetch resource lookup, endian conversion and bounds checking occur on the
//! CPU, but the two Xenos ALU additions execute in the generated vertex shader.
//! Only exact, unpredicated, straight-line RGBA32_FLOAT, RGBA32_FLOAT16,
//! signed RGBA32 integer, and signed packed 10/11/11 fetches are accepted.

use crate::shader::{
    CfOpcode, ClauseInstructionKind, ShaderDecodeError, ShaderStage, decode_shader_inspection_ir,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexFetchSpirvError {
    Decode(ShaderDecodeError),
    UnsupportedControlFlow,
    UnsupportedFetch,
    UnsupportedAlu,
}

fn emit(words: &mut Vec<u32>, opcode: u16, operands: &[u32]) {
    words.push(((operands.len() as u32 + 1) << 16) | u32::from(opcode));
    words.extend_from_slice(operands);
}

/// The input at Vulkan location 0 is the CPU-validated, resolved Xenos vertex
/// fetch r2. SPIR-V calculates r3=r2+r2 and position=r3+r3 on the GPU.
/// No precomputed position may be used as the vertex input in this path.
pub fn translate_fetch_temp_add_export(
    microcode: &[u32],
) -> Result<Vec<u32>, VertexFetchSpirvError> {
    let ir = decode_shader_inspection_ir(ShaderStage::Vertex, microcode)
        .map_err(VertexFetchSpirvError::Decode)?;
    if ir.control_flow.instructions.len() != 1
        || ir.control_flow.instructions[0].opcode != CfOpcode::ExecEnd
        || ir.control_flow.instructions[0].clause_count() != Some(3)
        || ir.clauses.len() != 3
    {
        return Err(VertexFetchSpirvError::UnsupportedControlFlow);
    }
    let clauses = &ir.clauses;
    // An exact raw-word match rejects relative registers, predication,
    // non-identity swizzles, non-float fetches, scalar co-issue, alternate
    // CF serialization and unknown instruction flags.
    let fetch_word = clauses[0].words[1];
    let fetch_format = ((fetch_word >> 16) & 0x3F) as u8;
    let conversion_flags = fetch_word & ((1 << 12) | (1 << 13) | (1 << 14));
    let signed_integer_flags = (1 << 12) | (1 << 13);
    let supported_conversion = (fetch_format == 38 && conversion_flags == 0)
        || (fetch_format == 35 && conversion_flags == signed_integer_flags)
        || (fetch_format == 32 && conversion_flags == 0)
        || (matches!(fetch_format, 16 | 17) && conversion_flags == signed_integer_flags);
    let fetch_swizzle = fetch_word & !((0x3F << 16) | (7 << 12));
    let expected_swizzle = if matches!(fetch_format, 16 | 17) {
        0b100_010_001_000 // XYZ, with W supplied as the Xenos zero constant.
    } else {
        0b011_010_001_000 // XYZW.
    };
    if clauses[0].kind != ClauseInstructionKind::VertexFetch
        || clauses[0].words[0] != ((2 << 12) | (1 << 20) | (1 << 25))
        || !supported_conversion
        || fetch_swizzle != expected_swizzle
        || clauses[0].words[2] != 4
        || clauses[0].serialize
    {
        return Err(VertexFetchSpirvError::UnsupportedFetch);
    }
    if clauses[1].kind != ClauseInstructionKind::Alu
        || clauses[1].words
            != [
                3 | (15 << 16),
                0,
                (2 << 16) | (2 << 8) | (1 << 31) | (1 << 30),
            ]
        || clauses[2].kind != ClauseInstructionKind::Alu
        || clauses[2].words
            != [
                62 | (1 << 15) | (15 << 16),
                0,
                (3 << 16) | (3 << 8) | (1 << 31) | (1 << 30),
            ]
        || clauses[1].serialize
        || clauses[2].serialize
    {
        return Err(VertexFetchSpirvError::UnsupportedAlu);
    }
    // 1 void, 2 function type, 3 float, 4 vec4, 5 gl_PerVertex,
    // 6 Input vec4 ptr, 7 Output block ptr, 8 Output vec4 ptr,
    // 9 input, 10 output, 11 uint, 12 zero, 13 main, 14 label,
    // 15 fetched r2, 16 temp r3, 17 export position, 18 access chain.
    let mut w = vec![0x0723_0203, 0x0001_0000, 0, 19, 0];
    emit(&mut w, 17, &[1]);
    emit(&mut w, 14, &[0, 1]);
    emit(&mut w, 15, &[0, 13, 0x6e69_616d, 0, 9, 10]);
    emit(&mut w, 71, &[9, 30, 0]); // Location 0
    emit(&mut w, 71, &[5, 2]); // Block
    emit(&mut w, 72, &[5, 0, 11, 0]); // BuiltIn Position
    emit(&mut w, 19, &[1]);
    emit(&mut w, 33, &[2, 1]);
    emit(&mut w, 22, &[3, 32]);
    emit(&mut w, 23, &[4, 3, 4]);
    emit(&mut w, 30, &[5, 4]);
    emit(&mut w, 32, &[6, 1, 4]);
    emit(&mut w, 32, &[7, 3, 5]);
    emit(&mut w, 32, &[8, 3, 4]);
    emit(&mut w, 59, &[6, 9, 1]);
    emit(&mut w, 59, &[7, 10, 3]);
    emit(&mut w, 21, &[11, 32, 0]);
    emit(&mut w, 43, &[11, 12, 0]);
    emit(&mut w, 54, &[1, 13, 0, 2]);
    emit(&mut w, 248, &[14]);
    emit(&mut w, 61, &[4, 15, 9]); // fetched r2
    emit(&mut w, 129, &[4, 16, 15, 15]); // temporary r3 = r2+r2
    emit(&mut w, 129, &[4, 17, 16, 16]); // export62 = r3+r3
    emit(&mut w, 65, &[8, 18, 10, 12]);
    emit(&mut w, 62, &[18, 17]);
    emit(&mut w, 253, &[]);
    emit(&mut w, 56, &[]);
    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shader() -> Vec<u32> {
        let cf = (2_u64 << 44) | 1 | (3 << 12) | (1 << 16);
        let mut code = vec![cf as u32, (cf >> 32) as u32, 0];
        code.extend_from_slice(&[
            (2 << 12) | (1 << 20) | (1 << 25),
            (38 << 16) | 0b011_010_001_000,
            4,
        ]);
        code.extend_from_slice(&[
            3 | (15 << 16),
            0,
            (2 << 16) | (2 << 8) | (1 << 31) | (1 << 30),
        ]);
        code.extend_from_slice(&[
            62 | (1 << 15) | (15 << 16),
            0,
            (3 << 16) | (3 << 8) | (1 << 31) | (1 << 30),
        ]);
        code
    }

    #[test]
    fn emits_two_real_gpu_adds_and_gl_position() {
        let words = translate_fetch_temp_add_export(&shader()).unwrap();
        assert_eq!(words[3], 19);
        assert!(words.windows(5).any(|x| x == [0x0005_0081, 4, 16, 15, 15]));
        assert!(words.windows(5).any(|x| x == [0x0005_0081, 4, 17, 16, 16]));
        assert_eq!(
            crate::spirv_validation::validate_spirv_structure(&words),
            Ok(())
        );
    }

    #[test]
    fn accepts_signed_rgba32_integer_after_cpu_fetch_conversion() {
        let mut code = shader();
        // The CPU resolves the guest RGBA32_SINT fetch to float32 input values;
        // the Vulkan shader still executes the guest ALU and position export.
        code[4] = (35 << 16) | (1 << 12) | (1 << 13) | 0b011_010_001_000;
        let words = translate_fetch_temp_add_export(&code).unwrap();
        assert_eq!(
            crate::spirv_validation::validate_spirv_structure(&words),
            Ok(())
        );
    }

    #[test]
    fn accepts_signed_packed_10_11_11_after_cpu_fetch_conversion() {
        let mut code = shader();
        code[4] = (16 << 16) | (1 << 12) | (1 << 13) | 0b100_010_001_000;
        let words = translate_fetch_temp_add_export(&code).unwrap();
        assert_eq!(
            crate::spirv_validation::validate_spirv_structure(&words),
            Ok(())
        );
    }

    #[test]
    fn accepts_rgba32_float16_after_cpu_fetch_conversion() {
        let mut code = shader();
        // Binary16 components are expanded to float32 before Vulkan input staging.
        code[4] = (32 << 16) | 0b011_010_001_000;
        let words = translate_fetch_temp_add_export(&code).unwrap();
        assert_eq!(
            crate::spirv_validation::validate_spirv_structure(&words),
            Ok(())
        );
    }

    #[test]
    fn rejects_fetch_format_swizzle_temp_and_export_mutations() {
        let source = shader();
        for (index, mask) in [(4, 1 << 16), (4, 1), (7, 1 << 31), (9, 1 << 20)] {
            let mut changed = source.clone();
            changed[index] ^= mask;
            assert!(translate_fetch_temp_add_export(&changed).is_err());
        }
        let mut invalid_cf = source;
        invalid_cf[1] ^= 1 << 12;
        assert!(translate_fetch_temp_add_export(&invalid_cf).is_err());
    }

    #[test]
    fn validates_spirv_1_0_with_spirv_val_when_ci_requires() {
        if std::env::var_os("XENIA_REQUIRE_SPIRV_VAL").is_none() {
            return;
        }
        let words = translate_fetch_temp_add_export(&shader()).unwrap();
        let file = std::env::temp_dir().join(format!("xenia-p24-fetch-{}.spv", std::process::id()));
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        std::fs::write(&file, bytes).unwrap();
        let output = std::process::Command::new("spirv-val")
            .args(["--target-env", "vulkan1.0"])
            .arg(&file)
            .output()
            .expect("CI requires spirv-val");
        let _ = std::fs::remove_file(&file);
        assert!(
            output.status.success(),
            "spirv-val: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
