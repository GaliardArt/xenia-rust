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
                let header = decode_vertex_fetch_header(clause.words);
                let constant = read_vertex_fetch_constant_from_registers(
                    registers,
                    header.fetch_constant_index,
                )
                .map_err(DrawPreparationError::FetchConstant)?;
                vertex_fetches.push(BoundVertexFetch {
                    instruction_address: clause.address,
                    instruction: clause.words,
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
