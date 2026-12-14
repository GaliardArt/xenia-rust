//! Bounded diagnostic execution of straight-line Xenos vertex shader clauses.
//!
//! This is an intentionally strict CPU reference path. It is NOT Vulkan
//! rasterization, SPIR-V translation or general Xenos shader emulation.
//! Conditional flow, exports, scalar co-issue, texture fetch and unsupported
//! ALU instructions are rejected, never silently skipped.

use crate::draw_guest_memory::{PhysicalGuestReader, PhysicalReadError};
use crate::draw_resources::{BoundVertexFetch, DrawResourcePlan};
use crate::guest_vertex_fetch::{GuestVertexFetchError, fetch_float_vertex_from_guest};
use crate::scalar_alu::{
    PreviousScalar, ScalarAluError, ScalarPredicate, evaluate_scalar_with_predicate_in_registers,
};
use crate::shader::{
    CfOpcode, ClauseInstructionKind, RegisterAluError, ShaderDecodeError, ShaderRegisterFile,
    ShaderStage, decode_alu_operands, decode_shader_inspection_ir,
    evaluate_vector_alu_in_registers,
};
use crate::shader_exports::{
    VertexExportError, VertexExportFile, evaluate_vector_export_with_previous,
};

#[derive(Clone, Debug, PartialEq)]
pub struct VertexReferenceResult {
    pub vertex_index: u32,
    /// Temporary register snapshot after executing all supported clauses.
    /// Only the vector-only export subset is evaluated.
    pub registers: ShaderRegisterFile,
    pub exports: VertexExportFile,
    /// State of p0 after the supported straight-line reference clauses.
    pub predicate: ScalarPredicate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VertexReferenceError {
    Decode(ShaderDecodeError),
    UnsupportedControlFlow(CfOpcode),
    UnsupportedClause(ClauseInstructionKind),
    MissingBoundFetch(usize),
    Fetch(GuestVertexFetchError<PhysicalReadError>),
    Alu(RegisterAluError),
    Scalar(ScalarAluError),
    Export(VertexExportError),
    PredicateUninitialized,
}

/// Execute straight-line vertex fetch and vector ALU instructions in CF order.
/// The input vertex index is supplied by the PM4 draw and exposed in r0.x
/// for the reference register file. Real guest input-register setup, control
/// flow, shader exports, constants and SPIR-V lowering remain unfinished.
///
/// Each vertex owns a fresh register bank. Any failure returns no partial
/// output. This reference result must never be used as proof of a guest draw.
pub fn evaluate_vertex_shader_reference(
    microcode: &[u32],
    plan: &DrawResourcePlan,
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<Vec<VertexReferenceResult>, VertexReferenceError> {
    let ir = decode_shader_inspection_ir(ShaderStage::Vertex, microcode)
        .map_err(VertexReferenceError::Decode)?;
    for cf in &ir.control_flow.instructions {
        if !matches!(
            cf.opcode,
            CfOpcode::Nop | CfOpcode::Alloc | CfOpcode::Exec | CfOpcode::ExecEnd
        ) {
            return Err(VertexReferenceError::UnsupportedControlFlow(cf.opcode));
        }
    }
    let reader = PhysicalGuestReader::new(read_physical);
    let mut output = Vec::with_capacity(plan.vertex_indices.len());
    for &index in &plan.vertex_indices {
        let mut registers = ShaderRegisterFile::default();
        let mut exports = VertexExportFile::default();
        let mut previous = PreviousScalar::default();
        let mut predicate = ScalarPredicate::default();
        registers.temporary[0][0] = index as f32;
        for clause in &ir.clauses {
            match clause.kind {
                ClauseInstructionKind::Alu => {
                    let mut alu = decode_alu_operands(clause.words);
                    // ALU predication is a gating condition, not a request to
                    // execute predicated arithmetic in the pure evaluators.
                    // No destination, export, ps or p0 may change on a skip.
                    if alu.predicated {
                        let active = predicate
                            .value
                            .ok_or(VertexReferenceError::PredicateUninitialized)?;
                        if active != alu.predicate_condition {
                            continue;
                        }
                        alu.predicated = false;
                    }
                    if alu.export {
                        evaluate_vector_export_with_previous(
                            &registers,
                            &mut exports,
                            &alu,
                            &mut previous,
                        )
                        .map_err(VertexReferenceError::Export)?;
                    } else if alu.vector_mask == 0
                        && (alu.scalar_mask != 0 || (27..=34).contains(&alu.scalar_opcode))
                    {
                        evaluate_scalar_with_predicate_in_registers(
                            &mut registers,
                            &alu,
                            &mut previous,
                            &mut predicate,
                        )
                        .map_err(VertexReferenceError::Scalar)?;
                    } else {
                        evaluate_vector_alu_in_registers(&mut registers, &alu)
                            .map_err(VertexReferenceError::Alu)?;
                    }
                }
                ClauseInstructionKind::VertexFetch => {
                    let fetch: &BoundVertexFetch = plan
                        .vertex_fetches
                        .iter()
                        .find(|fetch| fetch.instruction_address == clause.address)
                        .ok_or(VertexReferenceError::MissingBoundFetch(clause.address))?;
                    fetch_float_vertex_from_guest(
                        &reader,
                        &mut registers,
                        fetch.constant,
                        &fetch.header,
                        fetch.instruction,
                        index,
                    )
                    .map_err(VertexReferenceError::Fetch)?;
                }
                unsupported => return Err(VertexReferenceError::UnsupportedClause(unsupported)),
            }
        }
        output.push(VertexReferenceResult {
            vertex_index: index,
            registers,
            exports,
            predicate,
        });
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw_resources::prepare_draw_resources;
    use xenia_core::gpu::{GpuDrawCommand, GpuDrawIndexSource, XENON_GPU_REGISTER_COUNT};

    fn pack(a: u64, b: u64) -> [u32; 3] {
        [
            a as u32,
            ((a >> 32) as u32 & 0xFFFF) | (((b as u32) & 0xFFFF) << 16),
            (b >> 16) as u32,
        ]
    }

    fn vertex_code() -> Vec<u32> {
        // EXEC_END: address=1, count=2. Fetch slot then ALU slot.
        let exec = (2_u64 << 44) | 1 | (2 << 12) | (1 << 16);
        let mut code = pack(exec, 0).to_vec();
        // Vertex fetch from constant 4, writing r2, RGBA32 float.
        code.extend_from_slice(&[
            (2 << 12) | (1 << 20) | (1 << 25),
            (38 << 16) | 0b011_010_001_000,
            4,
        ]);
        // ADDv: r3 = r2 + r2, with all four components written.
        code.extend_from_slice(&[
            3 | (15 << 16),
            0,
            (2 << 16) | (2 << 8) | (1 << 31) | (1 << 30),
        ]);
        code
    }

    fn pixel_code() -> [u32; 3] {
        pack(2_u64 << 44, 0)
    }

    fn draw() -> GpuDrawCommand {
        GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 2,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: GpuDrawIndexSource::AutoIndex,
        }
    }

    fn plan() -> DrawResourcePlan {
        let mut gpu_registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let reg = 0x4800 + 4 * 2;
        gpu_registers[reg] = 0x1003;
        gpu_registers[reg + 1] = (8 << 2) | 2;
        prepare_draw_resources(
            &draw(),
            &vertex_code(),
            &pixel_code(),
            &[1, 0],
            &gpu_registers,
        )
        .unwrap()
    }

    #[test]
    fn ordered_fetch_then_alu_reads_real_guest_words_per_vertex() {
        let words: [u32; 8] = [
            1.0_f32.to_bits(),
            2.0_f32.to_bits(),
            3.0_f32.to_bits(),
            4.0_f32.to_bits(),
            5.0_f32.to_bits(),
            6.0_f32.to_bits(),
            7.0_f32.to_bits(),
            8.0_f32.to_bits(),
        ];
        let mut callback = |address: u32| {
            let offset = address.checked_sub(0x1000)?;
            words.get((offset / 4) as usize).copied()
        };
        let result =
            evaluate_vertex_shader_reference(&vertex_code(), &plan(), &mut callback).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].vertex_index, 1);
        assert_eq!(result[0].registers.temporary[2], [5.0, 6.0, 7.0, 8.0]);
        assert_eq!(result[0].registers.temporary[3], [10.0, 12.0, 14.0, 16.0]);
        assert_eq!(result[1].registers.temporary[3], [2.0, 4.0, 6.0, 8.0]);
    }

    #[test]
    fn vertex_reference_exports_vector_result_without_mutating_temps() {
        let mut code = vertex_code();
        // Increase straight-line EXEC_END clause count from two to three.
        code[0] = (code[0] & !(7 << 12)) | (3 << 12);
        code.extend_from_slice(&[
            62 | (1 << 15) | (15 << 16),
            0,
            (3 << 16) | (3 << 8) | (1 << 31) | (1 << 30),
        ]);
        let words = [
            1.0_f32.to_bits(),
            2.0_f32.to_bits(),
            3.0_f32.to_bits(),
            4.0_f32.to_bits(),
            5.0_f32.to_bits(),
            6.0_f32.to_bits(),
            7.0_f32.to_bits(),
            8.0_f32.to_bits(),
        ];
        let mut gpu_registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let constant_reg = 0x4800 + 4 * 2;
        gpu_registers[constant_reg] = 0x1003;
        gpu_registers[constant_reg + 1] = (8 << 2) | 2;
        let plan =
            prepare_draw_resources(&draw(), &code, &pixel_code(), &[1, 0], &gpu_registers).unwrap();
        let mut callback = |address: u32| {
            let offset = address.checked_sub(0x1000)?;
            words.get((offset / 4) as usize).copied()
        };
        let result = evaluate_vertex_shader_reference(&code, &plan, &mut callback).unwrap();
        assert_eq!(result[0].exports.slots[62], Some([20.0, 24.0, 28.0, 32.0]));
        assert_eq!(result[1].exports.slots[62], Some([4.0, 8.0, 12.0, 16.0]));
        assert_eq!(result[0].registers.temporary[3], [10.0, 12.0, 14.0, 16.0]);
    }

    #[test]
    fn straight_line_previous_scalar_flows_between_two_alu_slots() {
        // Two straight-line scalar clauses share a prior-scalar register.
        let cf = (2_u64 << 44) | 1 | (2 << 12);
        let mut scalar_code = pack(cf, 0).to_vec();
        scalar_code.extend_from_slice(&[(4 << 8) | (15 << 20), 0, (1 << 16) | (1 << 31)]);
        scalar_code.extend_from_slice(&[
            (5 << 8) | (15 << 20) | (1 << 26),
            0,
            (1 << 16) | (1 << 31),
        ]);
        let mut plan = plan();
        plan.vertex_indices = vec![0];
        let mut callback = |_address: u32| None;
        // r1 is not initialized by this fixture, so ADDs yields 0;
        // ADD_PREVs consumes the defined 0 and writes r5.
        let result = evaluate_vertex_shader_reference(&scalar_code, &plan, &mut callback).unwrap();
        assert_eq!(result[0].registers.temporary[4], [0.0; 4]);
        assert_eq!(result[0].registers.temporary[5], [0.0; 4]);
    }

    #[test]
    fn vertex_reference_retains_predicate_across_two_scalar_clauses() {
        let cf = (2_u64 << 44) | 1 | (2 << 12);
        let mut code = pack(cf, 0).to_vec();
        // Scalar SETP_EQ writes p0=true for r1.w=0 and r4.
        code.extend_from_slice(&[(4 << 8) | (15 << 20) | (27 << 26), 0, (1 << 16) | (1 << 31)]);
        // SETP_CLR clears p0 even without a scalar destination mask.
        code.extend_from_slice(&[(33_u32 << 26), 0, 0]);
        let mut p = plan();
        p.vertex_indices = vec![0];
        let mut callback = |_address: u32| None;
        let results = evaluate_vertex_shader_reference(&code, &p, &mut callback).unwrap();
        assert_eq!(results[0].registers.temporary[4], [0.0; 4]);
        assert_eq!(results[0].predicate.value, Some(false));
    }

    fn two_scalar_clauses(first: [u32; 3], second: [u32; 3]) -> Vec<u32> {
        let cf = (2_u64 << 44) | 1 | (2 << 12);
        let mut code = pack(cf, 0).to_vec();
        code.extend_from_slice(&first);
        code.extend_from_slice(&second);
        code
    }

    #[test]
    fn predicated_scalar_is_skipped_without_changing_registers_or_p0() {
        // SETP_EQ on an initialized zero r1.w sets p0=true.
        let setp_eq = [(4 << 8) | (15 << 20) | (27 << 26), 0, (1 << 16) | (1 << 31)];
        // An ADD_PREV with p0=false requirement must not run or consume ps.
        // This is also a regression for the evaluator rejecting instructions
        // that reach it with the raw predicated flag still set.
        let conditional = [
            (5 << 8) | (15 << 20) | (1 << 26),
            1 << 28,
            (1 << 16) | (1 << 31),
        ];
        let code = two_scalar_clauses(setp_eq, conditional);
        let mut resource_plan = plan();
        resource_plan.vertex_indices = vec![0];
        let mut callback = |_address: u32| None;
        let output = evaluate_vertex_shader_reference(&code, &resource_plan, &mut callback)
            .unwrap();
        assert_eq!(output[0].predicate.value, Some(true));
        assert_eq!(output[0].registers.temporary[5], [0.0; 4]);
    }

    #[test]
    fn matching_predicated_scalar_executes_and_updates_registers() {
        let setp_eq = [(4 << 8) | (15 << 20) | (27 << 26), 0, (1 << 16) | (1 << 31)];
        // Since SETP_EQ sets ps=0 and p0=true, ADD_PREV=0 must execute.
        let conditional = [
            (5 << 8) | (15 << 20) | (1 << 26),
            (1 << 28) | (1 << 27),
            (1 << 16) | (1 << 31),
        ];
        let code = two_scalar_clauses(setp_eq, conditional);
        let mut resource_plan = plan();
        resource_plan.vertex_indices = vec![0];
        let mut callback = |_address: u32| None;
        let output = evaluate_vertex_shader_reference(&code, &resource_plan, &mut callback)
            .unwrap();
        assert_eq!(output[0].predicate.value, Some(true));
        assert_eq!(output[0].registers.temporary[5], [0.0; 4]);
    }

    #[test]
    fn predicated_alu_without_initialized_p0_fails_closed() {
        // A scalar ADDs is predicated but no preceding SETP defined p0.
        let cf = (2_u64 << 44) | 1 | (1 << 12);
        let mut code = pack(cf, 0).to_vec();
        code.extend_from_slice(&[
            (5 << 8) | (15 << 20),
            (1 << 28) | (1 << 27),
            (1 << 16) | (1 << 31),
        ]);
        let mut resource_plan = plan();
        resource_plan.vertex_indices = vec![0];
        let mut callback = |_address: u32| None;
        assert_eq!(
            evaluate_vertex_shader_reference(&code, &resource_plan, &mut callback),
            Err(VertexReferenceError::PredicateUninitialized)
        );
    }

    #[test]
    fn missing_guest_memory_is_not_silently_zero_filled() {
        let mut callback = |_address: u32| None;
        assert_eq!(
            evaluate_vertex_shader_reference(&vertex_code(), &plan(), &mut callback),
            Err(VertexReferenceError::Fetch(
                GuestVertexFetchError::GuestMemory(PhysicalReadError::Unmapped(0x1010))
            ))
        );
    }

    #[test]
    fn rejects_conditional_execution_and_unsupported_alu() {
        let mut conditional = vertex_code();
        // First packed CF opcode occupies bits 12..15 of dword 1.
        conditional[1] = (conditional[1] & !(0xF << 12)) | (3 << 12);
        let mut callback = |_address: u32| None;
        assert!(matches!(
            evaluate_vertex_shader_reference(&conditional, &plan(), &mut callback),
            Err(VertexReferenceError::UnsupportedControlFlow(
                CfOpcode::CondExec
            )) | Err(VertexReferenceError::Decode(_))
        ));
        let mut unsupported = vertex_code();
        // ALU vector opcode 31, retain source temporary register selection.
        unsupported[8] |= 31 << 24;
        let mut callback = |_address: u32| Some(1.0_f32.to_bits());
        assert_eq!(
            evaluate_vertex_shader_reference(&unsupported, &plan(), &mut callback),
            Err(VertexReferenceError::Alu(RegisterAluError::Vector(
                crate::shader::VectorAluError::UnsupportedOpcode(31)
            )))
        );
    }
}
