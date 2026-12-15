//! Fail-closed P29 preparation bridge. Produces validated VS exports,
//! host vertex bytes and both narrow SPIR-V modules from one guest draw.
//! This is diagnostic preparation, NOT an executed or retired PM4 draw.

use crate::draw_resources::{DrawPreparationError, prepare_draw_resources};
use crate::pixel_spirv::{PixelSpirvError, translate_pixel_add_export};
use crate::spirv_validation::{SpirvStructureError, validate_spirv_structure};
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
}
