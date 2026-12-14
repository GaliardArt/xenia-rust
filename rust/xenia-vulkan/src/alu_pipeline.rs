//! Transactional reference execution of one Xenos ALU instruction.
//!
//! Sources are read from a single register snapshot before vector and
//! scalar writes, and p0 / ps / a0 are committed with the destinations.
//! Unsupported graphics operations explicitly fail, never retire a draw.

use crate::scalar_alu::{
    PreviousScalar, ScalarAluError, ScalarPredicate, evaluate_scalar_with_address,
};
use crate::shader::{
    AluOperand, AluOperands, RegisterAluError, ShaderRegisterFile, evaluate_vector_alu_in_registers,
};
use crate::shader_addressing::{
    ShaderAddressError, ShaderAddressRegisters, resolve_alu_addressing,
};
use crate::shader_exports::{
    VertexExportError, VertexExportFile, evaluate_vector_export_with_state,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShaderAluState {
    pub previous: PreviousScalar,
    pub predicate: ScalarPredicate,
    pub address: ShaderAddressRegisters,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AluPipelineError {
    PredicateUninitialized,
    RelativeAddress(ShaderAddressError),
    Vector(RegisterAluError),
    Scalar(ScalarAluError),
    Export(VertexExportError),
    OverlappingRegisterDestinations,
    UnsupportedVertexSideEffect(u8),
}

pub(crate) fn read_component(
    registers: &ShaderRegisterFile,
    operand: AluOperand,
    component: usize,
    abs_constants: bool,
) -> f32 {
    let values = if operand.is_temporary {
        registers.temporary[usize::from(operand.register)]
    } else {
        registers.constant[usize::from(operand.register)]
    };
    let offset = (usize::from(operand.swizzle) >> (2 * component)) & 3;
    let mut value = values[(component + offset) & 3];
    if (operand.is_temporary && operand.temporary_absolute)
        || (!operand.is_temporary && abs_constants)
    {
        value = value.abs();
    }
    if operand.negate {
        value = -value;
    }
    value
}

/// Returns whether an ALU instruction was actually executed. A mismatched
/// predication check leaves every register and ALU state bit unchanged.
pub fn execute_alu_reference(
    registers: &mut ShaderRegisterFile,
    exports: &mut VertexExportFile,
    alu: &AluOperands,
    state: &mut ShaderAluState,
) -> Result<bool, AluPipelineError> {
    if alu.predicated {
        let p0 = state
            .predicate
            .value
            .ok_or(AluPipelineError::PredicateUninitialized)?;
        if p0 != alu.predicate_condition {
            return Ok(false);
        }
    }
    let mut operation =
        resolve_alu_addressing(alu, state.address).map_err(AluPipelineError::RelativeAddress)?;
    operation.predicated = false;
    let mut new_registers = registers.clone();
    let mut new_exports = exports.clone();
    let mut new_state = *state;
    if operation.export {
        evaluate_vector_export_with_state(
            registers,
            &mut new_exports,
            &operation,
            &mut new_state.previous,
            &mut new_state.predicate,
            &mut new_state.address,
        )
        .map_err(AluPipelineError::Export)?;
    } else {
        if (24..=27).contains(&operation.vector_opcode) {
            return Err(AluPipelineError::UnsupportedVertexSideEffect(
                operation.vector_opcode,
            ));
        }
        if operation.vector_mask != 0
            && operation.scalar_mask != 0
            && operation.vector_destination == operation.scalar_destination
            && (operation.vector_mask & operation.scalar_mask) != 0
        {
            return Err(AluPipelineError::OverlappingRegisterDestinations);
        }
        if (20..=23).contains(&operation.vector_opcode) {
            let a_w = read_component(registers, operation.sources[0], 3, operation.abs_constants);
            let b_w = read_component(registers, operation.sources[1], 3, operation.abs_constants);
            let a_x = read_component(registers, operation.sources[0], 0, operation.abs_constants);
            let b_x = read_component(registers, operation.sources[1], 0, operation.abs_constants);
            let check = |a: f32, b: f32| match operation.vector_opcode {
                20 => a == 0.0 && b == 0.0,
                21 => a == 0.0 && b != 0.0,
                22 => a == 0.0 && b > 0.0,
                23 => a == 0.0 && b >= 0.0,
                _ => unreachable!("push opcode checked"),
            };
            new_state.predicate.value = Some(check(a_w, b_w));
            let value = if check(a_x, b_x) { 0.0 } else { a_x + 1.0 };
            let value = if operation.vector_clamp {
                value.clamp(0.0, 1.0)
            } else {
                value
            };
            for (i, lane) in new_registers.temporary[usize::from(operation.vector_destination)]
                .iter_mut()
                .enumerate()
            {
                if (operation.vector_mask & (1 << i)) != 0 {
                    *lane = value;
                }
            }
        } else if operation.vector_mask != 0 || operation.vector_opcode == 29 {
            let mut vector = operation;
            vector.scalar_mask = 0;
            if vector.vector_opcode == 29 {
                let w = read_component(registers, vector.sources[0], 3, vector.abs_constants);
                let rounded = (w + 0.5).floor();
                new_state.address.a0 = Some(if rounded.is_nan() {
                    -256
                } else {
                    rounded.clamp(-256.0, 255.0) as i32
                });
                vector.vector_opcode = 2;
            }
            if vector.vector_mask != 0 {
                evaluate_vector_alu_in_registers(&mut new_registers, &vector)
                    .map_err(AluPipelineError::Vector)?;
            }
        }
        // Even without destination writes, scalar opcodes update ps.
        if operation.scalar_mask != 0 || operation.scalar_opcode != 50 {
            // The scalar result must observe the *pre-instruction* registers.
            let result = evaluate_scalar_with_address(
                registers,
                &operation,
                &mut new_state.previous,
                &mut new_state.predicate,
                &mut new_state.address,
            )
            .map_err(AluPipelineError::Scalar)?;
            for (i, lane) in new_registers.temporary[usize::from(operation.scalar_destination)]
                .iter_mut()
                .enumerate()
            {
                if (operation.scalar_mask & (1 << i)) != 0 {
                    *lane = result;
                }
            }
        }
    }
    *registers = new_registers;
    *exports = new_exports;
    *state = new_state;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader::decode_alu_operands;

    #[test]
    fn coissues_vector_and_scalar_from_same_source_snapshot() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1] = [2.0, 3.0, 4.0, 5.0];
        let mut exports = VertexExportFile::default();
        let mut state = ShaderAluState::default();
        let operation = decode_alu_operands([
            3 | (4 << 8) | (0b0101 << 16) | (0b1010 << 20),
            0,
            (1 << 16) | (1 << 8) | 1 | (1 << 31) | (1 << 30) | (1 << 29),
        ]);
        assert_eq!(
            execute_alu_reference(&mut registers, &mut exports, &operation, &mut state),
            Ok(true)
        );
        assert_eq!(registers.temporary[3], [4.0, 0.0, 8.0, 0.0]);
        assert_eq!(registers.temporary[4], [0.0, 7.0, 0.0, 7.0]);
        assert_eq!(state.previous.value, Some(7.0));
    }

    #[test]
    fn scalar_a0_updates_and_resolves_relative_constant_for_next_alu() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1] = [2.0, 0.0, 0.0, 2.6];
        let mut exports = VertexExportFile::default();
        let mut state = ShaderAluState::default();
        let mut mova = decode_alu_operands([(4 << 8) | (15 << 20) | (23 << 26), 0, 1 | (1 << 29)]);
        mova.vector_mask = 0;
        execute_alu_reference(&mut registers, &mut exports, &mova, &mut state).unwrap();
        assert_eq!(state.address.a0, Some(3));
        assert_eq!(registers.temporary[4], [2.6; 4]);

        registers.constant[8] = [6.0; 4];
        let mut relative =
            decode_alu_operands([5 | (15 << 16), 1 << 29, (5 << 16) | (1 << 8) | (1 << 30)]);
        relative.sources[0].is_temporary = false;
        relative.sources[0].register = 5;
        relative.sources[0].constant_relative = true;
        execute_alu_reference(&mut registers, &mut exports, &relative, &mut state).unwrap();
        assert_eq!(registers.temporary[5], [8.0, 6.0, 6.0, 8.6]);
    }

    #[test]
    fn failed_coissue_does_not_commit_vector_result_or_ps() {
        let mut registers = ShaderRegisterFile::default();
        let previous_registers = registers.clone();
        let mut exports = VertexExportFile::default();
        let mut state = ShaderAluState::default();
        let mut op = decode_alu_operands([3 | (15 << 16) | (15 << 20), 0, 0]);
        op.scalar_opcode = 41;
        assert!(matches!(
            execute_alu_reference(&mut registers, &mut exports, &op, &mut state),
            Err(AluPipelineError::Scalar(ScalarAluError::UnsupportedOpcode(
                41
            )))
        ));
        assert_eq!(registers, previous_registers);
        assert_eq!(state, ShaderAluState::default());
    }
}
