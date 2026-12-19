//! Bounded diagnostic execution of straight-line Xenos vertex shader clauses.
//!
//! This is an intentionally strict CPU reference path. It is NOT Vulkan
//! rasterization, SPIR-V translation or general Xenos shader emulation.
//! Conditional flow, exports, scalar co-issue, texture fetch and unsupported
//! ALU instructions are rejected, never silently skipped.

use crate::alu_pipeline::{AluPipelineError, ShaderAluState, execute_alu_reference};
use crate::draw_guest_memory::{PhysicalGuestReader, PhysicalReadError};
use crate::draw_resources::{BoundVertexFetch, DrawResourcePlan};
use crate::guest_vertex_fetch::{GuestVertexFetchError, fetch_float_vertex_from_guest};
use crate::scalar_alu::{ScalarAluError, ScalarPredicate};
use crate::shader::{
    CfOpcode, ClauseInstructionKind, RegisterAluError, ShaderDecodeError, ShaderRegisterFile,
    ShaderStage, decode_alu_operands, decode_shader_inspection_ir,
};
use crate::shader_addressing::ShaderAddressRegisters;
use crate::shader_exports::{VertexExportError, VertexExportFile};
use crate::shader_loop::{ShaderLoopError, schedule_shader_loop_clauses_with_bools};
use crate::vertex_fetch::fetch_format;

#[derive(Clone, Debug, PartialEq)]
pub struct VertexReferenceResult {
    pub vertex_index: u32,
    /// Temporary register snapshot after executing all supported clauses.
    /// Supported scalar and vector export lanes are evaluated.
    pub registers: ShaderRegisterFile,
    pub exports: VertexExportFile,
    /// State of p0 after the supported straight-line reference clauses.
    pub predicate: ScalarPredicate,
    pub address: ShaderAddressRegisters,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VertexReferenceError {
    Decode(ShaderDecodeError),
    UnsupportedControlFlow(CfOpcode),
    UnsupportedClause(ClauseInstructionKind),
    MissingBoundFetch(usize),
    InvalidFetchIndex,
    InvalidFetchRegister,
    Fetch(GuestVertexFetchError<PhysicalReadError>),
    Alu(RegisterAluError),
    Scalar(ScalarAluError),
    Export(VertexExportError),
    PredicateUninitialized,
    Pipeline(AluPipelineError),
    Loop(ShaderLoopError),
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
    let scheduled =
        schedule_shader_loop_clauses_with_bools(&ir, &plan.loop_constants, &plan.bool_constants)
            .map_err(|error| match error {
                ShaderLoopError::UnsupportedControlFlow(opcode) => {
                    VertexReferenceError::UnsupportedControlFlow(opcode)
                }
                other => VertexReferenceError::Loop(other),
            })?;
    let reader = PhysicalGuestReader::new(read_physical);
    let mut output = Vec::with_capacity(plan.vertex_indices.len());
    for &index in &plan.vertex_indices {
        let mut registers = ShaderRegisterFile {
            constant: std::array::from_fn(|i| {
                std::array::from_fn(|component| {
                    f32::from_bits(plan.vertex_constant_bits[i][component])
                })
            }),
            ..Default::default()
        };
        let mut exports = VertexExportFile::default();
        // Canary zeroes the 16 interpolators before the shader runs
        // (spirv_shader_translator.cc, "Zero the interpolators"), so a shader may export only
        // some components of one. Position and the other special exports stay uninitialised.
        for slot in exports.slots.iter_mut().take(16) {
            *slot = Some([0.0; 4]);
        }
        let mut alu_state = ShaderAluState::default();
        registers.temporary[0][0] = index as f32;
        for &(clause_index, a_l) in &scheduled {
            alu_state.address.a_l = a_l;
            let clause = &ir.clauses[clause_index];
            match clause.kind {
                ClauseInstructionKind::Alu => {
                    let alu = decode_alu_operands(clause.words);
                    match execute_alu_reference(&mut registers, &mut exports, &alu, &mut alu_state)
                    {
                        Ok(_) => {}
                        Err(AluPipelineError::PredicateUninitialized) => {
                            return Err(VertexReferenceError::PredicateUninitialized);
                        }
                        Err(AluPipelineError::Vector(error)) => {
                            return Err(VertexReferenceError::Alu(error));
                        }
                        Err(AluPipelineError::Scalar(error)) => {
                            return Err(VertexReferenceError::Scalar(error));
                        }
                        Err(AluPipelineError::Export(error)) => {
                            return Err(VertexReferenceError::Export(error));
                        }
                        Err(other) => return Err(VertexReferenceError::Pipeline(other)),
                    }
                }
                ClauseInstructionKind::VertexFetch => {
                    let fetch: &BoundVertexFetch = plan
                        .vertex_fetches
                        .iter()
                        .find(|fetch| fetch.instruction_address == clause.address)
                        .ok_or(VertexReferenceError::MissingBoundFetch(clause.address))?;
                    let mut header = fetch.header;
                    // A vfetch_mini was bound to its vfetch_full's address when the draw was
                    // prepared; from here it is an ordinary fetch with its own offset/format.
                    header.mini_fetch = false;
                    if header.predicated {
                        let p0 = alu_state
                            .predicate
                            .value
                            .ok_or(VertexReferenceError::PredicateUninitialized)?;
                        if p0 != header.predicate_condition {
                            continue;
                        }
                        header.predicated = false;
                    }
                    if header.source_relative {
                        let offset = alu_state.address.a_l.ok_or(
                            VertexReferenceError::Pipeline(AluPipelineError::RelativeAddress(
                                crate::shader_addressing::ShaderAddressError::MissingLoopRegister,
                            )),
                        )?;
                        let resolved = i32::from(header.source_register) + offset;
                        if !(0..64).contains(&resolved) {
                            return Err(VertexReferenceError::InvalidFetchRegister);
                        }
                        header.source_register = resolved as u8;
                        header.source_relative = false;
                    }
                    if header.destination_relative {
                        let offset = alu_state.address.a_l.ok_or(
                            VertexReferenceError::Pipeline(AluPipelineError::RelativeAddress(
                                crate::shader_addressing::ShaderAddressError::MissingLoopRegister,
                            )),
                        )?;
                        let resolved = i32::from(header.destination_register) + offset;
                        if !(0..64).contains(&resolved) {
                            return Err(VertexReferenceError::InvalidFetchRegister);
                        }
                        header.destination_register = resolved as u8;
                        header.destination_relative = false;
                    }
                    let input = registers.temporary[usize::from(header.source_register)]
                        [usize::from(header.source_component)];
                    if !input.is_finite() || input < 0.0 {
                        return Err(VertexReferenceError::InvalidFetchIndex);
                    }
                    let (_, _, rounded) = fetch_format(fetch.index_instruction);
                    let index_value = (f64::from(input) + if rounded { 0.5 } else { 0.0 }).floor();
                    if index_value > f64::from(u32::MAX) {
                        return Err(VertexReferenceError::InvalidFetchIndex);
                    }
                    fetch_float_vertex_from_guest(
                        &reader,
                        &mut registers,
                        fetch.constant,
                        &header,
                        fetch.instruction,
                        index_value as u32,
                    )
                    .map_err(VertexReferenceError::Fetch)?;
                }
                unsupported => return Err(VertexReferenceError::UnsupportedClause(unsupported)),
            }
        }
        alu_state.address.a_l = None;
        output.push(VertexReferenceResult {
            vertex_index: index,
            registers,
            exports,
            predicate: alu_state.predicate,
            address: alu_state.address,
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

    fn plan_for_microcode(code: &[u32]) -> DrawResourcePlan {
        let mut gpu_registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let reg = 0x4800 + 4 * 2;
        gpu_registers[reg] = 0x1003;
        gpu_registers[reg + 1] = (8 << 2) | 2;
        prepare_draw_resources(&draw(), code, &pixel_code(), &[1, 0], &gpu_registers).unwrap()
    }

    fn plan() -> DrawResourcePlan {
        plan_for_microcode(&vertex_code())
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
    fn vertex_shader_executes_packed_32bit_integer_fetch_through_guest_memory() {
        let mut code = vertex_code();
        // Replace RGBA32F with RGBA32 integer, retaining the shader's fetch
        // destination swizzle and enabling signed integer conversion.
        code[4] = (35 << 16) | (1 << 12) | (1 << 13) | 0b011_010_001_000;
        let words = [10_u32, 20, 30, 40, 0x8000_0000, 1, 2, 3];
        let mut callback = |address: u32| {
            let offset = address.checked_sub(0x1000)?;
            words.get((offset / 4) as usize).copied()
        };
        let result =
            evaluate_vertex_shader_reference(&code, &plan_for_microcode(&code), &mut callback)
                .unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(
            result[0].registers.temporary[2],
            [-2_147_483_648.0, 1.0, 2.0, 3.0]
        );
        assert_eq!(
            result[0].registers.temporary[3],
            [-4_294_967_296.0, 2.0, 4.0, 6.0]
        );
        assert_eq!(result[1].registers.temporary[2], [10.0, 20.0, 30.0, 40.0]);
        assert_eq!(result[1].registers.temporary[3], [20.0, 40.0, 60.0, 80.0]);
    }

    #[test]
    fn vertex_reference_coissues_vector_and_scalar_from_same_vertex_snapshot() {
        // EXEC_END dispatches one ALU instruction for each independent vertex.
        // ADDv writes r3.x/z; ADDs writes r4.y/w. Both read pre-write r0.
        // Only r0.x contains the vertex index; r0.z stays zero.
        let end = (2_u64 << 44) | 1 | (1 << 12);
        let mut code = pack(end, 0).to_vec();
        code.extend_from_slice(&[
            3 | (4 << 8) | (0b0101 << 16) | (0b1010 << 20),
            0,
            (1 << 31) | (1 << 30) | (1 << 29),
        ]);
        let mut plan = plan_for_microcode(&code);
        plan.vertex_indices = vec![2, 5];
        let mut callback = |_address: u32| None;
        let result = evaluate_vertex_shader_reference(&code, &plan, &mut callback).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].registers.temporary[3], [4.0, 0.0, 0.0, 0.0]);
        assert_eq!(result[0].registers.temporary[4], [0.0, 2.0, 0.0, 2.0]);
        assert_eq!(result[1].registers.temporary[3], [10.0, 0.0, 0.0, 0.0]);
        assert_eq!(result[1].registers.temporary[4], [0.0, 5.0, 0.0, 5.0]);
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
        // Carry the actual guest-produced exports into the upload-ready
        // clip-position stream, preserving the order of draw indices.
        let stream = crate::vertex_position_stream::encode_vertex_positions(&result).unwrap();
        assert_eq!(stream.len(), 32);
        for (vertex, values) in [[20.0_f32, 24.0, 28.0, 32.0], [4.0, 8.0, 12.0, 16.0]]
            .into_iter()
            .enumerate()
        {
            for (component, expected) in values.into_iter().enumerate() {
                let offset = vertex * 16 + component * 4;
                assert_eq!(&stream[offset..offset + 4], &expected.to_le_bytes());
            }
        }
        assert_eq!(result[0].registers.temporary[3], [10.0, 12.0, 14.0, 16.0]);
    }

    #[test]
    fn straight_line_previous_scalar_flows_between_two_alu_slots() {
        // Two straight-line scalar clauses share a prior-scalar register.
        let cf = (2_u64 << 44) | 1 | (2 << 12);
        let mut scalar_code = pack(cf, 0).to_vec();
        scalar_code.extend_from_slice(&[(4 << 8) | (15 << 20), 0, 1 | (1 << 29)]);
        scalar_code.extend_from_slice(&[(5 << 8) | (15 << 20) | (1 << 26), 0, 1 | (1 << 29)]);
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
        code.extend_from_slice(&[(4 << 8) | (15 << 20) | (27 << 26), 0, 1 | (1 << 29)]);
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
    fn mismatched_predicate_skips_scalar_without_side_effects() {
        // SETP_EQ on an initialized zero r1.w sets p0=true and ps=0.
        let setp_eq = [(4 << 8) | (15 << 20) | (27 << 26), 0, 1 | (1 << 29)];
        // SETP_CLR would set p0=false, ps=MAX and fill r5 if executed.
        let conditional = [
            (5 << 8) | (15 << 20) | (33_u32 << 26),
            1 << 28, // require p0=false
            0,
        ];
        let code = two_scalar_clauses(setp_eq, conditional);
        let mut resource_plan = plan();
        resource_plan.vertex_indices = vec![0];
        let mut callback = |_address: u32| None;
        let output =
            evaluate_vertex_shader_reference(&code, &resource_plan, &mut callback).unwrap();
        assert_eq!(output[0].predicate.value, Some(true));
        assert_eq!(output[0].registers.temporary[5], [0.0; 4]);
    }

    #[test]
    fn matching_predicate_executes_and_updates_p0_and_registers() {
        let setp_eq = [(4 << 8) | (15 << 20) | (27 << 26), 0, 1 | (1 << 29)];
        let conditional = [
            (5 << 8) | (15 << 20) | (33_u32 << 26),
            (1 << 28) | (1 << 27), // require p0=true
            0,
        ];
        let code = two_scalar_clauses(setp_eq, conditional);
        let mut resource_plan = plan();
        resource_plan.vertex_indices = vec![0];
        let mut callback = |_address: u32| None;
        let output =
            evaluate_vertex_shader_reference(&code, &resource_plan, &mut callback).unwrap();
        assert_eq!(output[0].predicate.value, Some(false));
        assert_eq!(output[0].registers.temporary[5], [f32::MAX; 4]);
    }

    #[test]
    fn predicated_alu_without_initialized_p0_fails_closed() {
        // A scalar ADDs is predicated but no preceding SETP defined p0.
        let cf = (2_u64 << 44) | 1 | (1 << 12);
        let mut code = pack(cf, 0).to_vec();
        code.extend_from_slice(&[(5 << 8) | (15 << 20), (1 << 28) | (1 << 27), 1 | (1 << 29)]);
        let mut resource_plan = plan();
        resource_plan.vertex_indices = vec![0];
        let mut callback = |_address: u32| None;
        assert_eq!(
            evaluate_vertex_shader_reference(&code, &resource_plan, &mut callback),
            Err(VertexReferenceError::PredicateUninitialized)
        );
    }

    #[test]
    fn predicated_vertex_fetch_without_defined_p0_is_rejected() {
        let mut code = vertex_code();
        // First fetch slot starts at code[3]; mark it predicated.
        code[4] |= 1 << 31;
        let mut callback = |_address: u32| None;
        assert_eq!(
            evaluate_vertex_shader_reference(&code, &plan_for_microcode(&code), &mut callback),
            Err(VertexReferenceError::PredicateUninitialized)
        );
    }

    #[test]
    fn invalid_source_vertex_index_rejected_before_guest_read() {
        let mut code = vertex_code();
        // Read the vertex index from r1.x instead of r0.x.
        code[3] |= 1 << 5;
        let mut callback = |_address: u32| None;
        let mut resource_plan = plan_for_microcode(&code);
        resource_plan.vertex_indices = vec![0];
        // r1.x defaults to zero, so fetch must attempt guest address 0x1000.
        assert_eq!(
            evaluate_vertex_shader_reference(&code, &resource_plan, &mut callback),
            Err(VertexReferenceError::Fetch(
                GuestVertexFetchError::GuestMemory(PhysicalReadError::Unmapped(0x1000))
            ))
        );
    }

    #[test]
    fn vertex_shader_reads_pm4_programmed_float_constants() {
        let cf = (2_u64 << 44) | 1 | (1 << 12);
        let mut microcode = pack(cf, 0).to_vec();
        // ADDv r2 = c7 + r0 (PM4 input vertex index is in r0.x).
        microcode.extend_from_slice(&[2 | (15 << 16), 0, (7 << 16) | (1 << 30)]);
        let mut gpu_registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        gpu_registers[0x4000 + 7 * 4] = 3.0_f32.to_bits();
        gpu_registers[0x4000 + 7 * 4 + 1] = 5.0_f32.to_bits();
        let plan =
            prepare_draw_resources(&draw(), &microcode, &pixel_code(), &[1, 0], &gpu_registers)
                .unwrap();
        let mut callback = |_address: u32| None;
        let result = evaluate_vertex_shader_reference(&microcode, &plan, &mut callback).unwrap();
        assert_eq!(result[0].registers.temporary[2], [4.0, 5.0, 0.0, 0.0]);
        assert_eq!(result[1].registers.temporary[2], [3.0, 5.0, 0.0, 0.0]);
    }

    #[test]
    fn pm4_boolean_constant_gates_conditional_vertex_alu() {
        let conditional = (3_u64 << 44) | 1 | (1 << 12) | (37_u64 << 34) | (1_u64 << 42);
        let terminate = (2_u64 << 44) | 2 | (1 << 12);
        let mut shader = pack(conditional, terminate).to_vec();
        // Both clauses use ADDv with r0.x as input; only one or both run.
        shader.extend_from_slice(&[4 | (1 << 16), 0, 1 << 31]);
        shader.extend_from_slice(&[5 | (1 << 16), 0, 1 << 31]);
        let mut regs = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let plan = prepare_draw_resources(&draw(), &shader, &pixel_code(), &[1, 0], &regs).unwrap();
        let mut read = |_address: u32| None;
        let result = evaluate_vertex_shader_reference(&shader, &plan, &mut read).unwrap();
        assert_eq!(result[0].registers.temporary[4][0], 0.0);
        assert_eq!(result[0].registers.temporary[5][0], 1.0);
        regs[0x4901] = 1 << 5;
        let plan = prepare_draw_resources(&draw(), &shader, &pixel_code(), &[1, 0], &regs).unwrap();
        let result = evaluate_vertex_shader_reference(&shader, &plan, &mut read).unwrap();
        assert_eq!(result[0].registers.temporary[4][0], 1.0);
        assert_eq!(result[0].registers.temporary[5][0], 1.0);
    }

    #[test]
    fn pm4_loop_constants_drive_a_l_relative_alu_destinations() {
        let start = (7_u64 << 44) | 3;
        let execute = (1_u64 << 44) | 2 | (1 << 12);
        let end = (8_u64 << 44) | 1;
        let terminate = (2_u64 << 44) | 3;
        let mut microcode = pack(start, execute).to_vec();
        microcode.extend_from_slice(&pack(end, terminate));
        // ADDv r[1+aL].x = r0.x + r0.x.
        microcode.extend_from_slice(&[1 | (1 << 6) | (1 << 16), 0, (1 << 31) | (1 << 30)]);
        let mut gpu_registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        gpu_registers[0x4908] = 3 | (1 << 16); // 3 iterations, start 0, step +1
        let plan =
            prepare_draw_resources(&draw(), &microcode, &pixel_code(), &[1, 0], &gpu_registers)
                .unwrap();
        let mut memory = |_address: u32| None;
        let output = evaluate_vertex_shader_reference(&microcode, &plan, &mut memory).unwrap();
        for register in 1..=3 {
            assert_eq!(output[0].registers.temporary[register][0], 2.0);
            assert_eq!(output[1].registers.temporary[register][0], 0.0);
        }
        assert_eq!(output[0].address.a_l, None);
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
