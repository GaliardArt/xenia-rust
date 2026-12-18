//! PM4 draw resource inspection and shader fetch binding plan.
//!
//! A plan is not a rendered draw: no guest memory, Vulkan pipeline, shader
//! execution, fence completion or PM4 retirement is performed by this module.
//! Building the plan is a bounded preparation step for a future renderer.

use crate::guest_vertex_fetch::{
    GuestVertexFetchConstant, RegisteredVertexFetchError, read_vertex_fetch_constant_from_registers,
};
use crate::shader::{
    ClauseInstructionKind, ShaderDecodeError, ShaderStage, VertexFetchHeader,
    decode_shader_inspection_ir, decode_vertex_fetch_header,
};
use xenia_core::gpu::{GpuDrawCommand, XENON_GPU_REGISTER_COUNT};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundVertexFetch {
    pub instruction_address: usize,
    pub instruction: [u32; 3],
    /// The instruction whose index rounding applies: the fetch itself, or for a `vfetch_mini`
    /// the preceding `vfetch_full` (`ucode.h`: index rounding is applicable only to full).
    pub index_instruction: [u32; 3],
    pub header: VertexFetchHeader,
    pub constant: GuestVertexFetchConstant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawResourcePlan {
    pub primitive_type: u8,
    pub vertex_indices: Vec<u32>,
    pub vertex_fetches: Vec<BoundVertexFetch>,
    pub vertex_clause_count: usize,
    pub pixel_clause_count: usize,
    /// Guest-programmed Xenos SHADER_CONSTANT_LOOP_00..31 registers.
    /// Xenos boolean constant register words (256 bits).
    pub bool_constants: [u32; 8],
    pub loop_constants: [u32; 32],
    /// Raw vertex-stage float constants c0..c255 from PM4 registers 0x4000..0x43FF.
    pub vertex_constant_bits: [[u32; 4]; 256],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrawPreparationError {
    MissingVertexShader,
    MissingPixelShader,
    VertexShaderDecode(ShaderDecodeError),
    PixelShaderDecode(ShaderDecodeError),
    InvalidGpuRegisterBank,
    InvalidDrawIndexCount,
    UnsupportedVertexFetchOpcode(u8),
    UnsupportedTextureFetch,
    FetchConstant(RegisteredVertexFetchError<()>),
    /// A `vfetch_mini` reuses the address of the preceding `vfetch_full`; there was none.
    MiniFetchWithoutFullFetch,
}

/// Inspect shaders and bind each vertex-fetch instruction to the actual
/// PM4-written pair of fetch-constant registers. No guest memory is touched.
/// Invalid and unavailable resources are rejected rather than invented.
pub fn prepare_draw_resources(
    draw: &GpuDrawCommand,
    vertex_microcode: &[u32],
    pixel_microcode: &[u32],
    indices: &[u32],
    registers: &[u32],
) -> Result<DrawResourcePlan, DrawPreparationError> {
    if vertex_microcode.is_empty() {
        return Err(DrawPreparationError::MissingVertexShader);
    }
    if pixel_microcode.is_empty() {
        return Err(DrawPreparationError::MissingPixelShader);
    }
    if indices.len() != usize::from(draw.index_count) {
        return Err(DrawPreparationError::InvalidDrawIndexCount);
    }
    if registers.len() < XENON_GPU_REGISTER_COUNT {
        return Err(DrawPreparationError::InvalidGpuRegisterBank);
    }
    let vertex = decode_shader_inspection_ir(ShaderStage::Vertex, vertex_microcode)
        .map_err(DrawPreparationError::VertexShaderDecode)?;
    let pixel = decode_shader_inspection_ir(ShaderStage::Pixel, pixel_microcode)
        .map_err(DrawPreparationError::PixelShaderDecode)?;
    let mut vertex_fetches = Vec::new();
    for clause in &vertex.clauses {
        match clause.kind {
            ClauseInstructionKind::VertexFetch => {
                let mut header = decode_vertex_fetch_header(clause.words);
                let (constant, index_instruction) = if header.mini_fetch {
                    // Canary (`ucode.h`): constant index, source register, stride and index
                    // rounding apply only to vfetch_full and are reused by vfetch_mini, which
                    // keeps its own offset, format, swizzle and destination.
                    let full: &BoundVertexFetch = vertex_fetches
                        .iter()
                        .rev()
                        .find(|fetch: &&BoundVertexFetch| !fetch.header.mini_fetch)
                        .ok_or(DrawPreparationError::MiniFetchWithoutFullFetch)?;
                    header.fetch_constant_index = full.header.fetch_constant_index;
                    header.source_register = full.header.source_register;
                    header.source_component = full.header.source_component;
                    header.source_relative = full.header.source_relative;
                    header.stride_dwords = full.header.stride_dwords;
                    (full.constant, full.index_instruction)
                } else {
                    let constant = read_vertex_fetch_constant_from_registers(
                        registers,
                        header.fetch_constant_index,
                    )
                    .map_err(DrawPreparationError::FetchConstant)?;
                    (constant, clause.words)
                };
                vertex_fetches.push(BoundVertexFetch {
                    instruction_address: clause.address,
                    instruction: clause.words,
                    index_instruction,
                    header,
                    constant,
                });
            }
            ClauseInstructionKind::TextureFetch => {
                return Err(DrawPreparationError::UnsupportedTextureFetch);
            }
            ClauseInstructionKind::OtherFetch { opcode } => {
                return Err(DrawPreparationError::UnsupportedVertexFetchOpcode(opcode));
            }
            ClauseInstructionKind::Alu => {}
        }
    }
    Ok(DrawResourcePlan {
        primitive_type: draw.primitive_type,
        vertex_indices: indices.to_vec(),
        vertex_fetches,
        vertex_clause_count: vertex.clauses.len(),
        pixel_clause_count: pixel.clauses.len(),
        bool_constants: std::array::from_fn(|i| registers[0x4900 + i]),
        loop_constants: std::array::from_fn(|i| registers[0x4908 + i]),
        vertex_constant_bits: std::array::from_fn(|i| {
            std::array::from_fn(|component| registers[0x4000 + i * 4 + component])
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest_vertex_fetch::GuestVertexFetchError;
    use xenia_core::gpu::GpuDrawIndexSource;

    fn draw(count: u16) -> GpuDrawCommand {
        GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: count,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: GpuDrawIndexSource::AutoIndex,
        }
    }

    fn pack(a: u64, b: u64) -> [u32; 3] {
        [
            a as u32,
            ((a >> 32) as u32 & 0xffff) | (((b as u32) & 0xffff) << 16),
            (b >> 16) as u32,
        ]
    }

    fn shader_with_one_vertex_fetch() -> Vec<u32> {
        // EXEC_END: address 1, count 1, fetch slot.
        let cf = (2_u64 << 44) | 1 | (1 << 12) | (1 << 16);
        let mut code = pack(cf, 0).to_vec();
        // Vertex fetch opcode 0, destination r2, constant index 4.
        code.extend_from_slice(&[
            (2 << 12) | (1 << 20) | (1 << 25),
            (38 << 16) | 0b011_010_001_000,
            4,
        ]);
        code
    }

    fn pixel_shader() -> [u32; 3] {
        pack(2_u64 << 44, 0)
    }

    /// The vertex shader of anarch360's first RECTANGLE_LIST: a `vfetch_full` of the position
    /// followed by a `vfetch_mini` of a second attribute of the same vertex.
    const MINI_FETCH_VS: [u32; 27] = [
        0x30052003, 0x00001200, 0xC4000000, 0x00001005, 0x00001200, 0xC2000000, 0x00001006,
        0x10071200, 0x22000000, 0x30081000, 0x00393A88, 0x00000007, 0x00080000, 0x40263688,
        0x00000300, 0xC80F8000, 0x00000000, 0xE2000000, 0xC80F803E, 0x00000000, 0xE2010100,
        0xC8000000, 0x00000000, 0xE2000000, 0, 0, 0,
    ];

    #[test]
    fn a_mini_fetch_reuses_the_address_of_the_preceding_full_fetch() {
        let mut registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        // Fetch constant 0: vertex type, base 0x2009C, 21 dwords (3 vertices of 7).
        registers[0x4800] = 0x0002_009F;
        registers[0x4801] = 0x1000_0056;
        let plan = prepare_draw_resources(
            &draw(3),
            &MINI_FETCH_VS,
            &pixel_shader_words(),
            &[0, 1, 2],
            &registers,
        )
        .unwrap();
        assert_eq!(plan.vertex_fetches.len(), 2);
        let (full, mini) = (&plan.vertex_fetches[0], &plan.vertex_fetches[1]);
        assert!(!full.header.mini_fetch && mini.header.mini_fetch);
        assert_eq!(mini.constant, full.constant, "same buffer");
        assert_eq!(mini.header.stride_dwords, full.header.stride_dwords);
        assert_eq!(
            mini.header.fetch_constant_index,
            full.header.fetch_constant_index
        );
        assert_eq!(
            mini.index_instruction, full.instruction,
            "rounding comes from the full fetch"
        );
        assert_ne!(mini.instruction, full.instruction);
    }

    #[test]
    fn a_mini_fetch_without_a_full_fetch_before_it_is_refused() {
        // Turn the vfetch_full (the first fetch clause, words 9..12) into a mini fetch too, so
        // no full fetch precedes any mini fetch (`is_mini_fetch` is bit 30 of the second dword).
        let mut only_mini = MINI_FETCH_VS;
        only_mini[10] |= 1 << 30;
        let mut registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        registers[0x4800] = 0x0002_009F;
        registers[0x4801] = 0x1000_0056;
        assert_eq!(
            prepare_draw_resources(
                &draw(3),
                &only_mini,
                &pixel_shader_words(),
                &[0, 1, 2],
                &registers,
            )
            .unwrap_err(),
            DrawPreparationError::MiniFetchWithoutFullFetch
        );
    }

    fn pixel_shader_words() -> Vec<u32> {
        vec![
            0, 0x1001C400, 0x22000000, 0xC80F8000, 0, 0xE2000000, 0, 0, 0,
        ]
    }

    #[test]
    fn binds_real_pm4_fetch_constant_to_vertex_instruction() {
        let mut registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let register = 0x4800 + 4 * 2;
        registers[register] = 0x2003;
        registers[register + 1] = (16 << 2) | 2;
        let plan = prepare_draw_resources(
            &draw(3),
            &shader_with_one_vertex_fetch(),
            &pixel_shader(),
            &[0, 2, 1],
            &registers,
        )
        .unwrap();
        assert_eq!(plan.vertex_indices, vec![0, 2, 1]);
        assert_eq!(plan.vertex_fetches.len(), 1);
        assert_eq!(plan.vertex_fetches[0].header.fetch_constant_index, 4);
        assert_eq!(plan.vertex_fetches[0].constant.base_address, 0x2000);
        assert_eq!(plan.vertex_fetches[0].constant.size_dwords, 16);
        assert_eq!(plan.vertex_fetches[0].instruction_address, 1);
    }

    #[test]
    fn fails_closed_on_uninitialized_fetch_constant() {
        let registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        assert_eq!(
            prepare_draw_resources(
                &draw(1),
                &shader_with_one_vertex_fetch(),
                &pixel_shader(),
                &[0],
                &registers,
            ),
            Err(DrawPreparationError::FetchConstant(
                RegisteredVertexFetchError::Fetch(GuestVertexFetchError::InvalidConstantType(0))
            ))
        );
    }

    #[test]
    fn rejects_missing_resources_and_invalid_indices() {
        let registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        assert_eq!(
            prepare_draw_resources(&draw(1), &[], &pixel_shader(), &[0], &registers),
            Err(DrawPreparationError::MissingVertexShader)
        );
        assert_eq!(
            prepare_draw_resources(
                &draw(2),
                &shader_with_one_vertex_fetch(),
                &pixel_shader(),
                &[0],
                &registers
            ),
            Err(DrawPreparationError::InvalidDrawIndexCount)
        );
        assert_eq!(
            prepare_draw_resources(
                &draw(1),
                &shader_with_one_vertex_fetch(),
                &pixel_shader(),
                &[0],
                &registers[..0x4000]
            ),
            Err(DrawPreparationError::InvalidGpuRegisterBank)
        );
    }
}
