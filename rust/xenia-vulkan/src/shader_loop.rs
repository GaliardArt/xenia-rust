//! Bounded static control-flow scheduling for Xenos shader reference execution.
//!
//! Supports loop constants, boolean-conditional execution, jumps and calls.
//! ALU-produced predicate control flow remains unsupported because p0 changes
//! dynamically while ALU clauses execute.

use crate::shader::{CfOpcode, ShaderInspectionIr};

pub const SHADER_CONSTANT_LOOP_BASE: usize = 0x4908;
pub const SHADER_LOOP_COUNT: usize = 32;
const MAX_REFERENCE_CLAUSES: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShaderLoopConstant {
    pub count: u8,
    pub start: u8,
    pub step: i8,
}

pub fn decode_shader_loop_constant(word: u32) -> ShaderLoopConstant {
    ShaderLoopConstant {
        count: word as u8,
        start: (word >> 8) as u8,
        step: ((word >> 16) as u8) as i8,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderLoopError {
    UnsupportedControlFlow(CfOpcode),
    InvalidLoopTarget,
    MismatchedLoop,
    LoopDepthExceeded,
    CallDepthExceeded,
    UnmatchedReturn,
    UnmatchedCall,
    LoopAddressOutOfRange,
    ExecutionLimitExceeded,
}

#[derive(Clone, Copy, Debug)]
struct LoopFrame {
    id: usize,
    count: u8,
    iteration: u8,
    start: i32,
    step: i32,
}

/// Return clause index and effective aL for each actual execution. Supports
/// nested loops up to the Xenos four-level stack, with an explicit execution
/// budget to prevent malformed shaders from hanging the host.
pub fn schedule_shader_loop_clauses(
    ir: &ShaderInspectionIr,
    loop_registers: &[u32; SHADER_LOOP_COUNT],
) -> Result<Vec<(usize, Option<i32>)>, ShaderLoopError> {
    schedule_shader_loop_clauses_with_bools(ir, loop_registers, &[0; 8])
}

/// Expand clauses with PM4 shader boolean constants, supporting conditional
/// EXEC / EXEC_END in addition to bounded nonpredicated loops. Predicate-based
/// CF is intentionally not precomputed: p0 changes while ALU clauses execute.
pub fn schedule_shader_loop_clauses_with_bools(
    ir: &ShaderInspectionIr,
    loop_registers: &[u32; SHADER_LOOP_COUNT],
    bool_registers: &[u32; 8],
) -> Result<Vec<(usize, Option<i32>)>, ShaderLoopError> {
    let mut sequence = Vec::new();
    let mut frames: Vec<LoopFrame> = Vec::new();
    let mut calls: Vec<usize> = Vec::new();
    let mut pc = 0_usize;
    let mut iterations = 0_usize;
    while pc < ir.control_flow.instructions.len() {
        iterations += 1;
        if iterations > MAX_REFERENCE_CLAUSES {
            return Err(ShaderLoopError::ExecutionLimitExceeded);
        }
        let cf = ir.control_flow.instructions[pc];
        match cf.opcode {
            CfOpcode::Nop | CfOpcode::Alloc | CfOpcode::MarkVsFetchDone => {
                pc += 1;
            }
            CfOpcode::Exec | CfOpcode::ExecEnd | CfOpcode::CondExec | CfOpcode::CondExecEnd => {
                let conditional = matches!(cf.opcode, CfOpcode::CondExec | CfOpcode::CondExecEnd);
                let condition_met = if conditional {
                    let bit = ((cf.raw >> 34) & 0xFF) as usize;
                    let expected = ((cf.raw >> 42) & 1) != 0;
                    ((bool_registers[bit / 32] >> (bit % 32)) & 1 != 0) == expected
                } else {
                    true
                };
                if !condition_met {
                    pc += 1;
                    continue;
                }
                let address = frames
                    .last()
                    .map(|frame| frame.start + i32::from(frame.iteration) * frame.step);
                for (index, clause) in ir.clauses.iter().enumerate() {
                    if clause.cf_index == pc {
                        sequence.push((index, address));
                        if sequence.len() > MAX_REFERENCE_CLAUSES {
                            return Err(ShaderLoopError::ExecutionLimitExceeded);
                        }
                    }
                }
                if matches!(cf.opcode, CfOpcode::ExecEnd | CfOpcode::CondExecEnd) {
                    if !frames.is_empty() {
                        return Err(ShaderLoopError::MismatchedLoop);
                    }
                    if !calls.is_empty() {
                        return Err(ShaderLoopError::UnmatchedCall);
                    }
                    return Ok(sequence);
                }
                pc += 1;
            }
            CfOpcode::CondCall | CfOpcode::CondJump => {
                let unconditional = (cf.raw & (1 << 13)) != 0;
                let predicated = (cf.raw & (1 << 14)) != 0;
                if !unconditional && predicated {
                    // p0 is computed by executing ALU clauses, so it cannot
                    // be pre-scheduled from a static shader inspection IR.
                    return Err(ShaderLoopError::UnsupportedControlFlow(cf.opcode));
                }
                let taken = if unconditional {
                    true
                } else {
                    let bit = ((cf.raw >> 34) & 0xFF) as usize;
                    let expected = ((cf.raw >> 42) & 1) != 0;
                    ((bool_registers[bit / 32] >> (bit % 32)) & 1 != 0) == expected
                };
                if taken {
                    let target = (cf.raw & 0x1FFF) as usize;
                    if target >= ir.control_flow.instructions.len() {
                        return Err(ShaderLoopError::InvalidLoopTarget);
                    }
                    if cf.opcode == CfOpcode::CondCall {
                        if calls.len() >= 4 {
                            return Err(ShaderLoopError::CallDepthExceeded);
                        }
                        calls.push(pc + 1);
                    }
                    pc = target;
                } else {
                    pc += 1;
                }
            }
            CfOpcode::Return => {
                pc = calls.pop().ok_or(ShaderLoopError::UnmatchedReturn)?;
            }
            CfOpcode::LoopStart => {
                let id = ((cf.raw >> 16) & 0x1F) as usize;
                let value = decode_shader_loop_constant(loop_registers[id]);
                if value.count == 0 {
                    // Skip to the instruction after the matching LOOP_END.
                    let target = (cf.raw & 0x1FFF) as usize;
                    if target <= pc || target >= ir.control_flow.instructions.len() {
                        return Err(ShaderLoopError::InvalidLoopTarget);
                    }
                    pc = target;
                    continue;
                }
                if frames.len() >= 4 {
                    return Err(ShaderLoopError::LoopDepthExceeded);
                }
                if (cf.raw & (1 << 13)) != 0 || (cf.raw & (1 << 43)) != 0 {
                    return Err(ShaderLoopError::UnsupportedControlFlow(cf.opcode));
                }
                frames.push(LoopFrame {
                    id,
                    count: value.count,
                    iteration: 0,
                    start: i32::from(value.start),
                    step: i32::from(value.step),
                });
                pc += 1;
            }
            CfOpcode::LoopEnd => {
                let id = ((cf.raw >> 16) & 0x1F) as usize;
                if (cf.raw & (1 << 21)) != 0 || (cf.raw & (1 << 43)) != 0 {
                    return Err(ShaderLoopError::UnsupportedControlFlow(cf.opcode));
                }
                let Some(frame) = frames.last_mut() else {
                    return Err(ShaderLoopError::MismatchedLoop);
                };
                if frame.id != id {
                    return Err(ShaderLoopError::MismatchedLoop);
                }
                frame.iteration += 1;
                if frame.iteration < frame.count {
                    let address = frame.start + i32::from(frame.iteration) * frame.step;
                    if !(-256..=256).contains(&address) {
                        return Err(ShaderLoopError::LoopAddressOutOfRange);
                    }
                    let target = (cf.raw & 0x1FFF) as usize;
                    if target >= pc {
                        return Err(ShaderLoopError::InvalidLoopTarget);
                    }
                    pc = target;
                } else {
                    frames.pop();
                    pc += 1;
                }
            }
            unsupported => return Err(ShaderLoopError::UnsupportedControlFlow(unsupported)),
        }
    }
    Err(ShaderLoopError::MismatchedLoop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader::{ShaderStage, decode_shader_inspection_ir};

    fn pack(a: u64, b: u64) -> [u32; 3] {
        [
            a as u32,
            ((a >> 32) as u32 & 0xFFFF) | ((b as u32 & 0xFFFF) << 16),
            (b >> 16) as u32,
        ]
    }

    #[test]
    fn loop_constant_decodes_signed_step() {
        assert_eq!(
            decode_shader_loop_constant(3 | (4 << 8) | (0xFE << 16)),
            ShaderLoopConstant {
                count: 3,
                start: 4,
                step: -2
            }
        );
    }

    #[test]
    fn conditional_exec_uses_pm4_bool_bank_and_true_end_only() {
        let first = (3_u64 << 44) | 2 | (1 << 12) | (37_u64 << 34) | (1_u64 << 42);
        let second = (2_u64 << 44) | 3 | (1 << 12);
        let mut shader = pack(first, second).to_vec();
        shader.extend_from_slice(&[0, 0, 0]);
        shader.extend_from_slice(&[0, 0, 0]);
        shader.extend_from_slice(&[0, 0, 0]);
        let ir = decode_shader_inspection_ir(ShaderStage::Vertex, &shader).unwrap();
        let mut bools = [0; 8];
        assert_eq!(
            schedule_shader_loop_clauses_with_bools(&ir, &[0; 32], &bools).unwrap(),
            vec![(1, None)]
        );
        bools[1] = 1 << 5;
        assert_eq!(
            schedule_shader_loop_clauses_with_bools(&ir, &[0; 32], &bools).unwrap(),
            vec![(0, None), (1, None)]
        );

        let early_end = (4_u64 << 44) | 2 | (1 << 12) | (37_u64 << 34) | (1_u64 << 42);
        let shader = [
            pack(early_end, second).as_slice(),
            &[0, 0, 0],
            &[0, 0, 0],
            &[0, 0, 0],
        ]
        .concat();
        let ir = decode_shader_inspection_ir(ShaderStage::Vertex, &shader).unwrap();
        assert_eq!(
            schedule_shader_loop_clauses_with_bools(&ir, &[0; 32], &bools).unwrap(),
            vec![(0, None)]
        );
        bools[1] = 0;
        assert_eq!(
            schedule_shader_loop_clauses_with_bools(&ir, &[0; 32], &bools).unwrap(),
            vec![(1, None)]
        );
    }

    #[test]
    fn boolean_conditional_jump_and_call_return_are_bounded() {
        // CF0 conditional jump skips CF1 if bool 33 is true.
        // CF1 would execute one clause, CF2 unconditionally ends.
        let jump = (11_u64 << 44) | 2 | (33_u64 << 34) | (1_u64 << 42);
        let exec = (1_u64 << 44) | 2 | (1 << 12);
        let end = (2_u64 << 44) | 3 | (1 << 12);
        let mut code = pack(jump, exec).to_vec();
        code.extend_from_slice(&pack(end, 0));
        code.extend_from_slice(&[0; 6]);
        let ir = decode_shader_inspection_ir(ShaderStage::Vertex, &code).unwrap();
        let mut bools = [0; 8];
        assert_eq!(
            schedule_shader_loop_clauses_with_bools(&ir, &[0; 32], &bools).unwrap(),
            vec![(0, None), (1, None)]
        );
        bools[1] = 1 << 1;
        assert_eq!(
            schedule_shader_loop_clauses_with_bools(&ir, &[0; 32], &bools).unwrap(),
            vec![(1, None)]
        );

        // CF0 jumps to CF2, CF2 calls CF1, CF1 returns to CF3.
        // CF3 executes the final clause and ends the shader.
        let jump = (11_u64 << 44) | 2 | (1 << 13);
        let ret = 10_u64 << 44;
        let call = (9_u64 << 44) | 1 | (1 << 13);
        let end = (2_u64 << 44) | 4 | (1 << 12);
        let mut code = pack(jump, ret).to_vec();
        code.extend_from_slice(&pack(call, end));
        code.extend_from_slice(&[0; 9]);
        let ir = decode_shader_inspection_ir(ShaderStage::Vertex, &code).unwrap();
        assert_eq!(
            schedule_shader_loop_clauses_with_bools(&ir, &[0; 32], &[0; 8]).unwrap(),
            vec![(0, None)]
        );
    }

    #[test]
    fn unmatched_return_is_rejected_instead_of_falling_through_to_exec_end() {
        // A top-level RETURN is not a no-op: there is no return address.
        // The old scheduler silently advanced to EXEC_END and accepted it.
        let ret = 10_u64 << 44;
        let end = 2_u64 << 44;
        let code = pack(ret, end);
        let ir = decode_shader_inspection_ir(ShaderStage::Vertex, &code).unwrap();
        assert_eq!(
            schedule_shader_loop_clauses_with_bools(&ir, &[0; 32], &[0; 8]),
            Err(ShaderLoopError::UnmatchedReturn)
        );
    }

    #[test]
    fn nested_calls_restore_return_addresses_in_last_in_first_out_order() {
        // CF0 CALL CF3; CF1 JUMP CF6; CF3 CALL CF5;
        // CF4 RETURN (outer); CF5 RETURN (inner); CF6 EXEC_END.
        // EXEC_END must appear last in the decoded CF stream.
        let call_inner = (9_u64 << 44) | 5 | (1 << 13);
        let call_outer = (9_u64 << 44) | 3 | (1 << 13);
        let jump_to_end = (11_u64 << 44) | 6 | (1 << 13);
        let end = 2_u64 << 44;
        let ret = 10_u64 << 44;
        let mut code = pack(call_outer, jump_to_end).to_vec();
        code.extend_from_slice(&pack(0, call_inner));
        code.extend_from_slice(&pack(ret, ret));
        code.extend_from_slice(&pack(end, 0));
        let ir = decode_shader_inspection_ir(ShaderStage::Vertex, &code).unwrap();
        assert_eq!(
            schedule_shader_loop_clauses_with_bools(&ir, &[0; 32], &[0; 8]),
            Ok(vec![])
        );
    }

    #[test]
    fn shader_cannot_terminate_with_unreturned_call_frame() {
        // CF0 CALL CF2; CF2 EXEC_END without RETURN.
        // Put EXEC_END after the call target so the decoder sees CF2.
        let call = (9_u64 << 44) | 2 | (1 << 13);
        let end = 2_u64 << 44;
        let mut code = pack(call, 0).to_vec();
        code.extend_from_slice(&pack(end, 0));
        let ir = decode_shader_inspection_ir(ShaderStage::Vertex, &code).unwrap();
        assert_eq!(
            schedule_shader_loop_clauses_with_bools(&ir, &[0; 32], &[0; 8]),
            Err(ShaderLoopError::UnmatchedCall)
        );
    }

    #[test]
    fn simple_loop_repeats_clause_with_a_l_increment() {
        let start = (7_u64 << 44) | 3;
        let exec = (1_u64 << 44) | 2 | (1 << 12);
        let end = (8_u64 << 44) | 1;
        let terminate = (2_u64 << 44) | 3;
        let mut shader = pack(start, exec).to_vec();
        shader.extend_from_slice(&pack(end, terminate));
        shader.extend_from_slice(&[0, 0, 0]);
        shader.extend_from_slice(&[0, 0, 0]);
        let ir = decode_shader_inspection_ir(ShaderStage::Vertex, &shader).unwrap();
        let mut constants = [0_u32; 32];
        constants[0] = 3 | (1 << 8) | (1 << 16);
        let clauses = schedule_shader_loop_clauses(&ir, &constants).unwrap();
        assert_eq!(clauses, vec![(0, Some(1)), (0, Some(2)), (0, Some(3))]);
    }
}
