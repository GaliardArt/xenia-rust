//! Translation of the first authentic XSDK homebrew vertex shader.
//!
//! Canary ucode.h GetVectorOpResultWriteMask, GetScalarOpResultWriteMask,
//! GetConstant0WriteMask and GetConstant1WriteMask establish the actual
//! export data. Every ALU MAXv has zero effective result mask, scalar opcode
//! RETAIN_PREV=50. Export 0 is constant zero; position export 62 is
//! (0,0,0,1). This is intentionally a closed single-shader subset, not a
//! general Xenos vertex translator.
use crate::shader::{
    CfOpcode, ClauseInstructionKind, ShaderStage, decode_alu_operands, decode_shader_inspection_ir,
};

/// Captured verbatim from the XEX's first DRAW_INDX_2, RPTR 769.
/// Source: public homebrew XEX Linux probe logs, run 49587952076.
pub const XSDK_FIRST_VERTEX_SHADER: [u32; 24] = [
    0x00001003, 0x00001200, 0xC4000000, 0x00001004, 0x00001200, 0xC2000000, 0x00001005, 0x10061200,
    0x22000000, 0xC8000000, 0x00000000, 0x02000000, 0xC800C000, 0x00000000, 0xC2000000, 0xC888C03E,
    0x00000000, 0xC2010100, 0xC8000000, 0x00000000, 0x02000000, 0x00000000, 0x00000000, 0x00000000,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XsdkVertexError {
    UnsupportedMicrocode,
    InvalidShaderStructure,
}

fn emit(words: &mut Vec<u32>, opcode: u16, operands: &[u32]) {
    words.push(((operands.len() as u32 + 1) << 16) | u32::from(opcode));
    words.extend_from_slice(operands);
}

/// Canary-compatible reference result for the accepted first shader.
/// Export 0 is interpolator zero; export 62 is the vertex position.
pub fn first_vertex_export_reference(
    microcode: &[u32],
) -> Result<([f32; 4], [f32; 4]), XsdkVertexError> {
    if microcode != XSDK_FIRST_VERTEX_SHADER {
        return Err(XsdkVertexError::UnsupportedMicrocode);
    }
    let ir = decode_shader_inspection_ir(ShaderStage::Vertex, microcode)
        .map_err(|_| XsdkVertexError::InvalidShaderStructure)?;
    let cf: Vec<_> = ir
        .control_flow
        .instructions
        .iter()
        .map(|x| x.opcode)
        .collect();
    if cf
        != [
            CfOpcode::Exec,
            CfOpcode::Alloc,
            CfOpcode::Exec,
            CfOpcode::Alloc,
            CfOpcode::Exec,
            CfOpcode::ExecEnd,
        ]
        || ir.clauses.len() != 4
    {
        return Err(XsdkVertexError::InvalidShaderStructure);
    }
    for (index, clause) in ir.clauses.iter().enumerate() {
        if clause.kind != ClauseInstructionKind::Alu || clause.serialize {
            return Err(XsdkVertexError::InvalidShaderStructure);
        }
        let alu = decode_alu_operands(clause.words);
        // Canary MAXv=2 / RETAIN_PREV=50. The first and last ALUs
        // have no destination masks. The two export ALUs write only
        // constant-zero/constant-one lanes.
        if alu.vector_opcode != 2 || alu.scalar_opcode != 50 || alu.predicated {
            return Err(XsdkVertexError::InvalidShaderStructure);
        }
        match index {
            0 | 3 if !alu.export && alu.vector_mask == 0 && alu.scalar_mask == 0 => {}
            1 if alu.export
                && alu.vector_destination == 0
                && alu.vector_mask == 0
                && alu.scalar_mask == 0
                && alu.scalar_destination_relative => {}
            2 if alu.export
                && alu.vector_destination == 62
                && alu.vector_mask == 8
                && alu.scalar_mask == 8
                && alu.scalar_destination_relative => {}
            _ => return Err(XsdkVertexError::InvalidShaderStructure),
        }
    }
    // Canary AluInstruction masks: independent vector/scalar lanes require
    // executing their operands, but all four ALUs here have no independent
    // result lanes. Export overlap writes constant 1; the zero-fill flag
    // writes constant 0 to every remaining lane.
    let mut outputs = [[0.0_f32; 4]; 2];
    for (index, output) in outputs.iter_mut().enumerate() {
        let alu = decode_alu_operands(ir.clauses[index + 1].words);
        if alu.vector_mask & !alu.scalar_mask != 0
            || alu.scalar_mask & !alu.vector_mask != 0
            || !alu.scalar_destination_relative
        {
            return Err(XsdkVertexError::InvalidShaderStructure);
        }
        let constant_one_mask = alu.vector_mask & alu.scalar_mask;
        let constant_zero_mask = !(alu.vector_mask | alu.scalar_mask) & 0xF;
        if constant_one_mask | constant_zero_mask != 0xF {
            return Err(XsdkVertexError::InvalidShaderStructure);
        }
        for (lane, value) in output.iter_mut().enumerate() {
            *value = if constant_one_mask & (1 << lane) != 0 {
                1.0
            } else {
                0.0
            };
        }
    }
    Ok((outputs[0], outputs[1]))
}

/// A complete SPIR-V 1.0 vertex module; actually writes both Xenos exports
/// to Vulkan location 0 and the gl_Position BuiltIn. No draws are submitted.
pub fn translate_first_xsdk_vertex(microcode: &[u32]) -> Result<Vec<u32>, XsdkVertexError> {
    let _reference = first_vertex_export_reference(microcode)?;
    // ids: void 1, fn 2, float 3, vec4 4, gl_pervertex 5,
    // ptr block 6, ptr vec4 out 7, block var 8, location var 9,
    // uint 10, uint zero 11, float zero 12, float one 13,
    // vec4 zero 14, vec4 position 15, main 16, label 17,
    // position access 18. Bound 19.
    let mut words = vec![0x0723_0203, 0x0001_0000, 0, 19, 0];
    emit(&mut words, 17, &[1]); // OpCapability Shader
    emit(&mut words, 14, &[0, 1]); // Logical GLSL450
    emit(&mut words, 15, &[0, 16, 0x6e69_616d, 0, 8, 9]);
    emit(&mut words, 71, &[5, 2]); // Block decoration
    emit(&mut words, 72, &[5, 0, 11, 0]); // BuiltIn Position
    emit(&mut words, 71, &[9, 30, 0]); // Location 0
    emit(&mut words, 19, &[1]); // void
    emit(&mut words, 33, &[2, 1]); // function type
    emit(&mut words, 22, &[3, 32]); // float
    emit(&mut words, 23, &[4, 3, 4]); // vec4
    emit(&mut words, 30, &[5, 4]); // gl_PerVertex struct
    emit(&mut words, 32, &[6, 3, 5]); // output pointer to struct
    emit(&mut words, 32, &[7, 3, 4]); // output pointer to vec4
    emit(&mut words, 21, &[10, 32, 0]); // uint
    emit(&mut words, 43, &[10, 11, 0]); // uint zero
    emit(&mut words, 43, &[3, 12, 0_f32.to_bits()]); // float zero
    emit(&mut words, 43, &[3, 13, 1_f32.to_bits()]); // float one
    emit(&mut words, 44, &[4, 14, 12, 12, 12, 12]); // export 0
    emit(&mut words, 44, &[4, 15, 12, 12, 12, 13]); // export 62
    emit(&mut words, 59, &[6, 8, 3]); // Position block
    emit(&mut words, 59, &[7, 9, 3]); // o0
    emit(&mut words, 54, &[1, 16, 0, 2]);
    emit(&mut words, 248, &[17]);
    emit(&mut words, 65, &[7, 18, 8, 11]); // position access
    emit(&mut words, 62, &[18, 15]); // gl_Position
    emit(&mut words, 62, &[9, 14]); // interpolator 0
    emit(&mut words, 253, &[]);
    emit(&mut words, 56, &[]);
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_xsdk_vertex_shader_exports_canary_constant_masks() {
        let reference = first_vertex_export_reference(&XSDK_FIRST_VERTEX_SHADER).unwrap();
        assert_eq!(reference.0, [0.0; 4]);
        assert_eq!(reference.1, [0.0, 0.0, 0.0, 1.0]);
        let spirv = translate_first_xsdk_vertex(&XSDK_FIRST_VERTEX_SHADER).unwrap();
        assert_eq!(
            crate::spirv_validation::validate_spirv_structure(&spirv),
            Ok(())
        );
        assert!(
            spirv
                .windows(7)
                .any(|x| x == [0x0007_002c, 4, 15, 12, 12, 12, 13])
        );
    }

    #[test]
    fn changed_real_alu_mask_or_cf_never_translates() {
        for (index, mask) in [(15, 1 << 16), (15, 1 << 20), (17, 1), (2, 1 << 28), (4, 1)] {
            let mut changed = XSDK_FIRST_VERTEX_SHADER;
            changed[index] ^= mask;
            assert_eq!(
                translate_first_xsdk_vertex(&changed),
                Err(XsdkVertexError::UnsupportedMicrocode)
            );
        }
        assert_eq!(
            translate_first_xsdk_vertex(&[]),
            Err(XsdkVertexError::UnsupportedMicrocode)
        );
    }

    #[test]
    fn validates_spirv_1_0_with_spirv_val_when_ci_requires() {
        if std::env::var_os("XENIA_REQUIRE_SPIRV_VAL").is_none() {
            return;
        }
        let spirv = translate_first_xsdk_vertex(&XSDK_FIRST_VERTEX_SHADER).unwrap();
        let file =
            std::env::temp_dir().join(format!("xenia-xsdk-first-vs-{}.spv", std::process::id()));
        let bytes: Vec<_> = spirv.iter().flat_map(|word| word.to_le_bytes()).collect();
        std::fs::write(&file, bytes).unwrap();
        let result = std::process::Command::new("spirv-val")
            .args(["--target-env", "vulkan1.0"])
            .arg(&file)
            .output()
            .expect("SPIR-V tools required by CI");
        let _ = std::fs::remove_file(&file);
        assert!(
            result.status.success(),
            "spirv-val: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
