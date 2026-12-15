//! Fail-closed Xenos vertex ADDv/export-62 lowering to Vulkan SPIR-V 1.0.
//! This restricted shader reads two absolute Xenos float constant registers.
//! It cannot render arbitrary guest fetches and does not retire PM4 commands.

use crate::shader::{
    CfOpcode, ClauseInstructionKind, ShaderDecodeError, ShaderStage, decode_alu_operands,
    decode_shader_inspection_ir,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexSpirvError {
    Decode(ShaderDecodeError),
    UnsupportedControlFlow,
    UnsupportedInstruction,
    NonFiniteConstant { register: u8, component: u8 },
    NonFinitePosition,
}

fn emit(words: &mut Vec<u32>, opcode: u16, operands: &[u32]) {
    words.push(((operands.len() as u32 + 1) << 16) | u32::from(opcode));
    words.extend_from_slice(operands);
}

/// Translate an actual Xenos ADDv with full position export to slot 62.
/// Sources must be absolute cN registers with identity swizzles, and the
/// only control-flow instruction must be a single unconditional EXEC_END.
/// The generated shader executes the floating-point addition on the GPU.
pub fn translate_vertex_add_export(
    microcode: &[u32],
    constants: &[[f32; 4]; 256],
) -> Result<Vec<u32>, VertexSpirvError> {
    let ir = decode_shader_inspection_ir(ShaderStage::Vertex, microcode)
        .map_err(VertexSpirvError::Decode)?;
    if ir.control_flow.instructions.len() != 1
        || ir.control_flow.instructions[0].opcode != CfOpcode::ExecEnd
        || ir.control_flow.instructions[0].clause_count() != Some(1)
        || ir.clauses.len() != 1
    {
        return Err(VertexSpirvError::UnsupportedControlFlow);
    }
    let clause = ir.clauses[0];
    if clause.kind != ClauseInstructionKind::Alu {
        return Err(VertexSpirvError::UnsupportedInstruction);
    }
    let alu = decode_alu_operands(clause.words);
    if alu.vector_opcode != 0
        || !alu.export
        || alu.vector_destination != 62
        || alu.vector_mask != 15
        || alu.scalar_mask != 0
        || clause.words[0] != (62 | (1 << 15) | (15 << 16))
        || clause.words[1] != 0
        || (clause.words[2] & !0x00ff_ff00) != 0
        || alu.sources[0].is_temporary
        || alu.sources[1].is_temporary
        || alu.sources[0].constant_relative
        || alu.sources[1].constant_relative
    {
        return Err(VertexSpirvError::UnsupportedInstruction);
    }
    let indices = [alu.sources[0].register, alu.sources[1].register];
    for &index in &indices {
        for (component, &value) in constants[usize::from(index)].iter().enumerate() {
            if !value.is_finite() {
                return Err(VertexSpirvError::NonFiniteConstant {
                    register: index,
                    component: component as u8,
                });
            }
        }
    }
    for lane in 0..4 {
        if !(constants[usize::from(indices[0])][lane]
            + constants[usize::from(indices[1])][lane])
            .is_finite()
        {
            return Err(VertexSpirvError::NonFinitePosition);
        }
    }

    // IDs: void=1 fnType=2 float=3 vec4=4 gl_PerVertex=5
    // outputBlockPtr=6 outputVec4Ptr=7 outputVar=8 uint=9 zero=10
    // scalar constants 11..=18, vectors 19/20, addition 21,
    // main=22, label=23, accessChain=24. Bound=25.
    let mut words = vec![0x0723_0203, 0x0001_0000, 0, 25, 0];
    emit(&mut words, 17, &[1]); // Shader
    emit(&mut words, 14, &[0, 1]); // Logical / GLSL450
    emit(&mut words, 15, &[0, 22, 0x6e69_616d, 0, 8]); // Vertex main
    emit(&mut words, 71, &[5, 2]); // Block
    emit(&mut words, 72, &[5, 0, 11, 0]); // member gl_Position
    emit(&mut words, 19, &[1]); // void
    emit(&mut words, 33, &[2, 1]); // fnType
    emit(&mut words, 22, &[3, 32]); // float
    emit(&mut words, 23, &[4, 3, 4]); // vec4
    emit(&mut words, 30, &[5, 4]); // struct gl_PerVertex
    emit(&mut words, 32, &[6, 3, 5]); // Output pointer struct
    emit(&mut words, 32, &[7, 3, 4]); // Output pointer vec4
    emit(&mut words, 21, &[9, 32, 0]); // uint
    emit(&mut words, 43, &[9, 10, 0]); // uint zero
    emit(&mut words, 59, &[6, 8, 3]); // output variable
    for (source, &register) in indices.iter().enumerate() {
        for (lane, &value) in constants[usize::from(register)].iter().enumerate() {
            emit(
                &mut words,
                43,
                &[3, 11 + (source * 4 + lane) as u32, value.to_bits()],
            );
        }
    }
    emit(&mut words, 44, &[4, 19, 11, 12, 13, 14]);
    emit(&mut words, 44, &[4, 20, 15, 16, 17, 18]);
    emit(&mut words, 54, &[1, 22, 0, 2]);
    emit(&mut words, 248, &[23]);
    emit(&mut words, 65, &[7, 24, 8, 10]); // access gl_Position
    emit(&mut words, 129, &[4, 21, 19, 20]); // OpFAdd
    emit(&mut words, 62, &[24, 21]); // OpStore position
    emit(&mut words, 253, &[]);
    emit(&mut words, 56, &[]);
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shader(words: [u32; 3]) -> Vec<u32> {
        let cf = (2_u64 << 44) | 1 | (1 << 12);
        let mut code = vec![
            cf as u32,
            ((cf >> 32) & 0xffff) as u32,
            0,
        ];
        code.extend_from_slice(&words);
        code
    }

    #[test]
    fn xenos_position_export_generates_gpu_add_and_built_in_position() {
        let mut c = [[0.0_f32; 4]; 256];
        c[3] = [0.1, 0.2, 0.3, 0.4];
        c[7] = [0.5, 0.6, 0.7, 0.8];
        let code = shader([62 | (1 << 15) | (15 << 16), 0, (3 << 16) | (7 << 8)]);
        let output = translate_vertex_add_export(&code, &c).unwrap();
        assert_eq!(&output[..5], &[0x0723_0203, 0x0001_0000, 0, 25, 0]);
        assert!(output.windows(5).any(|w| w == [0x0005_0081, 4, 21, 19, 20]));
        assert!(output.windows(5).any(|w| w == [0x0005_0048, 5, 0, 11, 0]));
        assert!(output.windows(4).any(|w| w == [0x0004_002b, 3, 11, 0.1_f32.to_bits()]));
    }

    #[test]
    fn fails_closed_on_wrong_export_masks_predication_and_fetch() {
        let c = [[0.0_f32; 4]; 256];
        for w0 in [
            0 | (1 << 15) | (15 << 16),
            62 | (1 << 15) | (7 << 16),
            62 | (1 << 15) | (15 << 16) | (1 << 20),
            62 | (15 << 16),
        ] {
            assert_eq!(
                translate_vertex_add_export(&shader([w0, 0, (3 << 16) | (7 << 8)]), &c),
                Err(VertexSpirvError::UnsupportedInstruction)
            );
        }
        assert_eq!(
            translate_vertex_add_export(&shader([62 | (1 << 15) | (15 << 16), 1 << 28, 0]), &c),
            Err(VertexSpirvError::UnsupportedInstruction)
        );
        assert!(translate_vertex_add_export(&[], &c).is_err());
    }

    #[test]
    fn nonfinite_and_overflowing_constants_fail_before_spirv_output() {
        let mut c = [[0.0_f32; 4]; 256];
        let code = shader([62 | (1 << 15) | (15 << 16), 0, (3 << 16) | (7 << 8)]);
        c[3][0] = f32::NAN;
        assert_eq!(
            translate_vertex_add_export(&code, &c),
            Err(VertexSpirvError::NonFiniteConstant {
                register: 3,
                component: 0
            })
        );
        c[3][0] = f32::MAX;
        c[7][0] = f32::MAX;
        assert_eq!(
            translate_vertex_add_export(&code, &c),
            Err(VertexSpirvError::NonFinitePosition)
        );
    }
}
