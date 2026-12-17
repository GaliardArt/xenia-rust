//! Fail-closed P29 preparation bridge. Produces validated VS exports,
//! host vertex bytes and both narrow SPIR-V modules from one guest draw.
//! This is diagnostic preparation, NOT an executed or retired PM4 draw.

use crate::draw_resources::{DrawPreparationError, prepare_draw_resources};
use crate::pixel_spirv::{PixelSpirvError, translate_pixel_add_export};
use crate::spirv_validation::{SpirvStructureError, validate_spirv_structure};
use crate::vertex_fetch_spirv::{VertexFetchSpirvError, translate_fetch_temp_add_export};
use crate::vertex_position_stream::{VertexPositionStreamError, encode_vertex_positions};
use crate::vertex_shader_reference::{
    VertexReferenceError, VertexReferenceResult, evaluate_vertex_shader_reference,
};
use crate::vertex_spirv::{VertexSpirvError, translate_vertex_add_export};
use xenia_core::GpuDrawCommand;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuestDrawPreflightError {
    UnsupportedPrimitive,
    UnsupportedCount,
    Resource(DrawPreparationError),
    VertexReference(VertexReferenceError),
    InvalidVertexPositions(VertexPositionStreamError),
    VertexTranslation(VertexSpirvError),
    PixelTranslation(PixelSpirvError),
    InvalidSpirv(SpirvStructureError),
    VertexFetchTranslation(VertexFetchSpirvError),
    InvalidFetchedData,
}

#[derive(Clone, Debug)]
pub struct GuestTrianglePreparation {
    pub vertices: Vec<VertexReferenceResult>,
    pub position_bytes: Vec<u8>,
    pub vertex_spirv: Vec<u32>,
    pub pixel_spirv: Vec<u32>,
}

/// Only a three-vertex triangle-list with the restricted VS/PS ALU subset
/// can be prepared. Guest memory access is bounded by the existing reference
/// executor. The result has no guest fence, RPTR or render-target effects.
pub fn prepare_guest_triangle(
    draw: &GpuDrawCommand,
    vertex_microcode: &[u32],
    pixel_microcode: &[u32],
    indices: &[u32],
    registers: &[u32],
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<GuestTrianglePreparation, GuestDrawPreflightError> {
    if draw.primitive_type != 4 {
        return Err(GuestDrawPreflightError::UnsupportedPrimitive);
    }
    if indices.len() != 3 || draw.index_count != 3 {
        return Err(GuestDrawPreflightError::UnsupportedCount);
    }
    let plan = prepare_draw_resources(draw, vertex_microcode, pixel_microcode, indices, registers)
        .map_err(GuestDrawPreflightError::Resource)?;
    // The currently exposed PM4 c0..c255 bank is used for the restricted
    // diagnostic subset. This is NOT full stage-separated Xenos constant
    // resolution and does not enable generic guest rendering.
    let constants = std::array::from_fn(|reg| {
        std::array::from_fn(|lane| f32::from_bits(plan.vertex_constant_bits[reg][lane]))
    });
    let vertex_spirv = translate_vertex_add_export(vertex_microcode, &constants)
        .map_err(GuestDrawPreflightError::VertexTranslation)?;
    let pixel_spirv = translate_pixel_add_export(pixel_microcode, &constants)
        .map_err(GuestDrawPreflightError::PixelTranslation)?;
    validate_spirv_structure(&vertex_spirv).map_err(GuestDrawPreflightError::InvalidSpirv)?;
    validate_spirv_structure(&pixel_spirv).map_err(GuestDrawPreflightError::InvalidSpirv)?;
    let vertices = evaluate_vertex_shader_reference(vertex_microcode, &plan, read_physical)
        .map_err(GuestDrawPreflightError::VertexReference)?;
    let position_bytes = encode_vertex_positions(&vertices)
        .map_err(GuestDrawPreflightError::InvalidVertexPositions)?;

    Ok(GuestTrianglePreparation {
        vertices,
        position_bytes,
        vertex_spirv,
        pixel_spirv,
    })
}

/// CPU-reference VS staging for a bounded guest triangle. This accepts the
/// established guest vertex-fetch, temporary-ALU and export-62 reference
/// subset, while still requiring a real translated Xenos pixel shader.
/// The vertex shader is NOT translated to SPIR-V in this path.
#[derive(Clone, Debug)]
pub struct StagedGuestTriangle {
    pub vertices: Vec<VertexReferenceResult>,
    pub position_bytes: Vec<u8>,
    pub pixel_spirv: Vec<u32>,
    /// Independent CPU reference derived from guest PS constants, never a
    /// sample lifted from the Vulkan readback. None means no pixel proof.
    pub reference_pixel_rgba8: Option<[u8; 4]>,
}

pub fn prepare_guest_triangle_staged(
    draw: &GpuDrawCommand,
    vertex_microcode: &[u32],
    pixel_microcode: &[u32],
    indices: &[u32],
    registers: &[u32],
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<StagedGuestTriangle, GuestDrawPreflightError> {
    if draw.primitive_type != 4 {
        return Err(GuestDrawPreflightError::UnsupportedPrimitive);
    }
    if draw.index_count != 3 || indices.len() != 3 {
        return Err(GuestDrawPreflightError::UnsupportedCount);
    }
    let plan = prepare_draw_resources(draw, vertex_microcode, pixel_microcode, indices, registers)
        .map_err(GuestDrawPreflightError::Resource)?;
    let constants: [[f32; 4]; 256] = std::array::from_fn(|reg| {
        std::array::from_fn(|lane| f32::from_bits(plan.vertex_constant_bits[reg][lane]))
    });
    // Fail before guest reads when the pixel program cannot run.
    let pixel_spirv = translate_pixel_add_export(pixel_microcode, &constants)
        .map_err(GuestDrawPreflightError::PixelTranslation)?;
    validate_spirv_structure(&pixel_spirv).map_err(GuestDrawPreflightError::InvalidSpirv)?;
    let vertices = evaluate_vertex_shader_reference(vertex_microcode, &plan, read_physical)
        .map_err(GuestDrawPreflightError::VertexReference)?;
    let position_bytes = encode_vertex_positions(&vertices)
        .map_err(GuestDrawPreflightError::InvalidVertexPositions)?;
    let reference_pixel_rgba8 =
        crate::pixel_spirv::reference_pixel_add_export_rgba8(pixel_microcode, &constants);
    Ok(StagedGuestTriangle {
        vertices,
        position_bytes,
        pixel_spirv,
        reference_pixel_rgba8,
    })
}

#[derive(Clone, Debug)]
pub struct GuestGpuFetchTriangle {
    pub input_bytes: Vec<u8>,
    pub expected_position_bytes: Vec<u8>,
    pub vertex_spirv: Vec<u32>,
    pub pixel_spirv: Vec<u32>,
    pub reference_pixel_rgba8: Option<[u8; 4]>,
}

/// Strict guest-fetch path: stage only the decoded float4 fetch in the input
/// buffer. The ALU temporary and position export run in SPIR-V on Vulkan.
/// CPU reference exports are retained ONLY for differential verification.
pub fn prepare_guest_gpu_fetch_triangle(
    draw: &GpuDrawCommand,
    vertex_microcode: &[u32],
    pixel_microcode: &[u32],
    indices: &[u32],
    registers: &[u32],
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<GuestGpuFetchTriangle, GuestDrawPreflightError> {
    let shader = translate_fetch_temp_add_export(vertex_microcode)
        .map_err(GuestDrawPreflightError::VertexFetchTranslation)?;
    validate_spirv_structure(&shader).map_err(GuestDrawPreflightError::InvalidSpirv)?;
    let staged = prepare_guest_triangle_staged(
        draw,
        vertex_microcode,
        pixel_microcode,
        indices,
        registers,
        read_physical,
    )?;
    let mut bytes = Vec::with_capacity(48);
    for result in &staged.vertices {
        let fetched = result.registers.temporary[2];
        if fetched.iter().any(|v| !v.is_finite()) {
            return Err(GuestDrawPreflightError::InvalidFetchedData);
        }
        let expected = fetched.map(|v| (v + v) + (v + v));
        if expected.iter().any(|v| !v.is_finite()) || result.exports.slots[62] != Some(expected) {
            return Err(GuestDrawPreflightError::InvalidFetchedData);
        }
        for value in fetched {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    Ok(GuestGpuFetchTriangle {
        input_bytes: bytes,
        expected_position_bytes: staged.position_bytes,
        vertex_spirv: shader,
        pixel_spirv: staged.pixel_spirv,
        reference_pixel_rgba8: staged.reference_pixel_rgba8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenia_core::gpu::{GpuDrawIndexSource, XENON_GPU_REGISTER_COUNT};

    fn shader(slot: u32) -> Vec<u32> {
        let cf = (2_u64 << 44) | 1 | (1 << 12);
        vec![
            cf as u32,
            (cf >> 32) as u32,
            0,
            slot | (1 << 15) | (15 << 16),
            0,
            (3 << 16) | (7 << 8),
        ]
    }
    fn draw() -> GpuDrawCommand {
        GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: GpuDrawIndexSource::AutoIndex,
        }
    }

    #[test]
    fn positive_guest_preflight_produces_three_positions_and_two_modules() {
        let mut registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        registers[0x4000 + 3 * 4] = 0.25_f32.to_bits();
        registers[0x4000 + 7 * 4] = 0.5_f32.to_bits();
        let prep = prepare_guest_triangle(
            &draw(),
            &shader(62),
            &shader(0),
            &[0, 1, 2],
            &registers,
            &mut |_| None,
        )
        .unwrap();
        assert_eq!(prep.vertices.len(), 3);
        assert_eq!(prep.position_bytes.len(), 48);
        assert_eq!(&prep.position_bytes[0..4], &0.75_f32.to_le_bytes());
        assert_eq!(validate_spirv_structure(&prep.vertex_spirv), Ok(()));
        assert_eq!(validate_spirv_structure(&prep.pixel_spirv), Ok(()));
    }

    #[test]
    fn rejects_unsupported_primitive_bad_count_and_shader_without_side_effect() {
        let registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let mut d = draw();
        d.primitive_type = 1;
        assert!(matches!(
            prepare_guest_triangle(
                &d,
                &shader(62),
                &shader(0),
                &[0, 1, 2],
                &registers,
                &mut |_| None
            ),
            Err(GuestDrawPreflightError::UnsupportedPrimitive)
        ));
        let d = draw();
        assert!(matches!(
            prepare_guest_triangle(
                &d,
                &shader(62),
                &shader(0),
                &[0, 1],
                &registers,
                &mut |_| None
            ),
            Err(GuestDrawPreflightError::UnsupportedCount)
        ));
        assert!(matches!(
            prepare_guest_triangle(
                &d,
                &shader(0),
                &shader(0),
                &[0, 1, 2],
                &registers,
                &mut |_| None
            ),
            Err(GuestDrawPreflightError::VertexTranslation(
                VertexSpirvError::UnsupportedInstruction
            ))
        ));
        assert!(matches!(
            prepare_guest_triangle(
                &d,
                &shader(62),
                &shader(62),
                &[0, 1, 2],
                &registers,
                &mut |_| None
            ),
            Err(GuestDrawPreflightError::PixelTranslation(
                PixelSpirvError::UnsupportedInstruction
            ))
        ));
    }

    #[test]
    fn staged_vs_fetch_temp_alu_and_position_export_use_guest_memory() {
        // EXEC_END with vertex fetch, temporary ADDv and position export ADDv.
        let cf = (2_u64 << 44) | 1 | (3 << 12) | (1 << 16);
        let mut vs = vec![cf as u32, (cf >> 32) as u32, 0];
        vs.extend_from_slice(&[
            (2 << 12) | (1 << 20) | (1 << 25),
            (38 << 16) | 0b011_010_001_000,
            4,
        ]);
        vs.extend_from_slice(&[
            3 | (15 << 16),
            0,
            (2 << 16) | (2 << 8) | (1 << 31) | (1 << 30),
        ]);
        vs.extend_from_slice(&[
            62 | (1 << 15) | (15 << 16),
            0,
            (3 << 16) | (3 << 8) | (1 << 31) | (1 << 30),
        ]);
        let mut regs = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let f = 0x4800 + 4 * 2;
        regs[f] = 0x1003;
        regs[f + 1] = (16 << 2) | 2;
        let pixel = shader(0);
        let values = [
            [-0.20_f32, -0.20, 0.0, 0.25],
            [0.20, -0.20, 0.0, 0.25],
            [0.0, 0.20, 0.0, 0.25],
        ];
        let mut read_count = 0;
        let prepared =
            prepare_guest_triangle_staged(&draw(), &vs, &pixel, &[0, 1, 2], &regs, &mut |addr| {
                read_count += 1;
                let index = addr.checked_sub(0x1000)? as usize / 4;
                values.get(index / 4).map(|v| v[index % 4].to_bits())
            })
            .unwrap();
        assert!(read_count > 0);
        assert_eq!(prepared.vertices.len(), 3);
        assert_eq!(prepared.position_bytes.len(), 48);
        assert_eq!(
            prepared.vertices[0].exports.slots[62],
            Some([-0.8, -0.8, 0.0, 1.0])
        );
        assert_eq!(
            prepared.vertices[2].exports.slots[62],
            Some([0.0, 0.8, 0.0, 1.0])
        );
        assert_eq!(validate_spirv_structure(&prepared.pixel_spirv), Ok(()));
    }

    #[test]
    fn gpu_fetch_preflight_stages_rgba32_signed_integer_as_float_input() {
        // The guest fetch remains integer-typed; CPU vertex fetch performs
        // Xenos conversion and Vulkan executes the original shader ALU.
        let cf = (2_u64 << 44) | 1 | (3 << 12) | (1 << 16);
        let mut vs = vec![cf as u32, (cf >> 32) as u32, 0];
        vs.extend_from_slice(&[
            (2 << 12) | (1 << 20) | (1 << 25),
            (35 << 16) | (1 << 12) | (1 << 13) | 0b011_010_001_000,
            4,
        ]);
        vs.extend_from_slice(&[
            3 | (15 << 16),
            0,
            (2 << 16) | (2 << 8) | (1 << 31) | (1 << 30),
        ]);
        vs.extend_from_slice(&[
            62 | (1 << 15) | (15 << 16),
            0,
            (3 << 16) | (3 << 8) | (1 << 31) | (1 << 30),
        ]);
        let mut regs = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let fetch_constant = 0x4800 + 4 * 2;
        regs[fetch_constant] = 0x1003;
        regs[fetch_constant + 1] = (16 << 2) | 2;
        let guest_words = [
            (-2_i32) as u32,
            1,
            2,
            3,
            10,
            20,
            30,
            40,
            (-5_i32) as u32,
            6,
            7,
            8,
        ];
        let mut reads = 0;
        let prepared = prepare_guest_gpu_fetch_triangle(
            &draw(),
            &vs,
            &shader(0),
            &[0, 1, 2],
            &regs,
            &mut |address| {
                reads += 1;
                let offset = address.checked_sub(0x1000)? as usize / 4;
                guest_words.get(offset).copied()
            },
        )
        .unwrap();
        assert_eq!(reads, 12);
        assert_eq!(prepared.input_bytes.len(), 48);
        let first_vertex: [f32; 4] = std::array::from_fn(|lane| {
            let offset = lane * 4;
            f32::from_le_bytes(prepared.input_bytes[offset..offset + 4].try_into().unwrap())
        });
        assert_eq!(first_vertex, [-2.0, 1.0, 2.0, 3.0]);
        let first_position: [f32; 4] = std::array::from_fn(|lane| {
            let offset = lane * 4;
            f32::from_le_bytes(
                prepared.expected_position_bytes[offset..offset + 4]
                    .try_into()
                    .unwrap(),
            )
        });
        assert_eq!(first_position, [-8.0, 4.0, 8.0, 12.0]);
        assert_eq!(validate_spirv_structure(&prepared.vertex_spirv), Ok(()));
        assert_eq!(validate_spirv_structure(&prepared.pixel_spirv), Ok(()));
    }

    #[test]
    fn gpu_fetch_preflight_stages_signed_packed_10_11_11_as_float_input() {
        // The packed XYZ values are expanded by CPU Xenos fetch conversion;
        // W is the format's defined zero lane and guest ALU executes in SPIR-V.
        let cf = (2_u64 << 44) | 1 | (3 << 12) | (1 << 16);
        let mut vs = vec![cf as u32, (cf >> 32) as u32, 0];
        vs.extend_from_slice(&[
            (2 << 12) | (1 << 20) | (1 << 25),
            (16 << 16) | (1 << 12) | (1 << 13) | 0b100_010_001_000,
            4,
        ]);
        vs.extend_from_slice(&[
            3 | (15 << 16),
            0,
            (2 << 16) | (2 << 8) | (1 << 31) | (1 << 30),
        ]);
        vs.extend_from_slice(&[
            62 | (1 << 15) | (15 << 16),
            0,
            (3 << 16) | (3 << 8) | (1 << 31) | (1 << 30),
        ]);
        let mut regs = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let fetch_constant = 0x4800 + 4 * 2;
        regs[fetch_constant] = 0x1003;
        regs[fetch_constant + 1] = (16 << 2) | 2;
        // Big-endian guest DWORDs: signed 11/11/10-bit XYZ, then stride padding.
        let guest_words = [
            0x0080_0ffe_u32,
            0,
            0,
            0,
            0x017f_e003,
            0,
            0,
            0,
            0xffc0_3800,
            0,
            0,
            0,
        ];
        let mut reads = 0;
        let prepared = prepare_guest_gpu_fetch_triangle(
            &draw(),
            &vs,
            &shader(0),
            &[0, 1, 2],
            &regs,
            &mut |address| {
                reads += 1;
                let offset = address.checked_sub(0x1000)? as usize / 4;
                guest_words.get(offset).copied()
            },
        )
        .unwrap();
        assert_eq!(reads, 3);
        assert_eq!(prepared.input_bytes.len(), 48);
        let first_vertex: [f32; 4] = std::array::from_fn(|lane| {
            let offset = lane * 4;
            f32::from_le_bytes(prepared.input_bytes[offset..offset + 4].try_into().unwrap())
        });
        assert_eq!(first_vertex, [-2.0, 1.0, 2.0, 0.0]);
        let first_position: [f32; 4] = std::array::from_fn(|lane| {
            let offset = lane * 4;
            f32::from_le_bytes(
                prepared.expected_position_bytes[offset..offset + 4]
                    .try_into()
                    .unwrap(),
            )
        });
        assert_eq!(first_position, [-8.0, 4.0, 8.0, 0.0]);
        assert_eq!(validate_spirv_structure(&prepared.vertex_spirv), Ok(()));
        assert_eq!(validate_spirv_structure(&prepared.pixel_spirv), Ok(()));
    }

    #[test]
    fn gpu_fetch_preflight_stages_rgba32_float16_as_float_input() {
        // Two packed binary16 pairs per vertex are expanded by the guest
        // reference fetch; Vulkan receives the resulting float32 vec4.
        let cf = (2_u64 << 44) | 1 | (3 << 12) | (1 << 16);
        let mut vs = vec![cf as u32, (cf >> 32) as u32, 0];
        vs.extend_from_slice(&[
            (2 << 12) | (1 << 20) | (1 << 25),
            (32 << 16) | 0b011_010_001_000,
            4,
        ]);
        vs.extend_from_slice(&[
            3 | (15 << 16),
            0,
            (2 << 16) | (2 << 8) | (1 << 31) | (1 << 30),
        ]);
        vs.extend_from_slice(&[
            62 | (1 << 15) | (15 << 16),
            0,
            (3 << 16) | (3 << 8) | (1 << 31) | (1 << 30),
        ]);
        let mut regs = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let fetch_constant = 0x4800 + 4 * 2;
        regs[fetch_constant] = 0x1003;
        regs[fetch_constant + 1] = (12 << 2) | 2;
        // Format 32 (16_16_16_16_FLOAT) spans two dwords; the remaining two
        // dwords of each four-dword stride are padding.
        let guest_words = [
            0x3c00_3c00_u32,
            0x3c00_3c00,
            0,
            0,
            0x3c00_3c00,
            0x3c00_3c00,
            0,
            0,
            0x3c00_3c00,
            0x3c00_3c00,
            0,
            0,
        ];
        let mut reads = 0;
        let prepared = prepare_guest_gpu_fetch_triangle(
            &draw(),
            &vs,
            &shader(0),
            &[0, 1, 2],
            &regs,
            &mut |address| {
                reads += 1;
                let offset = address.checked_sub(0x1000)? as usize / 4;
                guest_words.get(offset).copied()
            },
        )
        .unwrap();
        assert_eq!(reads, 6);
        assert_eq!(prepared.input_bytes.len(), 48);
        for chunk in prepared.input_bytes.chunks_exact(4) {
            assert_eq!(f32::from_le_bytes(chunk.try_into().unwrap()), 1.0);
        }
        assert_eq!(prepared.expected_position_bytes.len(), 48);
        for chunk in prepared.expected_position_bytes.chunks_exact(4) {
            assert_eq!(f32::from_le_bytes(chunk.try_into().unwrap()), 4.0);
        }
        assert_eq!(validate_spirv_structure(&prepared.vertex_spirv), Ok(()));
        assert_eq!(validate_spirv_structure(&prepared.pixel_spirv), Ok(()));
    }

    #[test]
    fn staged_preflight_rejects_unsupported_pixel_before_guest_reads() {
        let regs = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let mut reads = 0;
        let result = prepare_guest_triangle_staged(
            &draw(),
            &shader(62),
            &shader(62),
            &[0, 1, 2],
            &regs,
            &mut |_| {
                reads += 1;
                None
            },
        );
        assert_eq!(reads, 0);
        assert!(matches!(
            result,
            Err(GuestDrawPreflightError::PixelTranslation(
                PixelSpirvError::UnsupportedInstruction
            ))
        ));
    }
}
