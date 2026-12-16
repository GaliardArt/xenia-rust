//! CPU staging for guest Xenos RECTANGLE_LIST draws.
//!
//! This executes the bounded guest VS reference once for each input index,
//! expands every group of three exports to a four-vertex strip, and retains
//! all supported interpolators. Host clip XY is an explicit input: callers
//! must provide the same conversion used by the eventual Vulkan raster path.
//! This module does not submit Vulkan work or authorize PM4 retirement.

use crate::draw_resources::{DrawPreparationError, prepare_draw_resources};
use crate::pixel_spirv::{PixelSpirvError, translate_pixel_add_export};
use crate::rectangle_list::{
    RectangleListExpansionError, RectangleListStrip, expand_rectangle_list,
};
use crate::shader_exports::VertexExportFile;
use crate::spirv_validation::{SpirvStructureError, validate_spirv_structure};
use crate::vertex_shader_reference::{VertexReferenceError, evaluate_vertex_shader_reference};
use xenia_core::GpuDrawCommand;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RectangleListPreflightError {
    UnsupportedPrimitive,
    InvalidRectangleCount,
    HostClipPositionCount,
    Resource(DrawPreparationError),
    PixelTranslation(PixelSpirvError),
    InvalidSpirv(SpirvStructureError),
    VertexReference(VertexReferenceError),
    Expansion(RectangleListExpansionError),
    MissingExpandedPosition,
    NonFiniteExpandedPosition,
}

#[derive(Clone, Debug)]
pub struct StagedGuestRectangleList {
    /// One entry per guest RECTANGLE_LIST primitive, each containing four
    /// vertices in host triangle-strip order.
    pub strips: Vec<RectangleListStrip>,
    /// Flattened outputs, four per guest primitive, retaining interpolators.
    pub expanded_exports: Vec<VertexExportFile>,
    /// Tight little-endian float32 clip-space positions, four per primitive.
    pub position_bytes: Vec<u8>,
    pub pixel_spirv: Vec<u32>,
    /// Independent constant-pixel reference; None means no pixel proof.
    pub reference_pixel_rgba8: Option<[u8; 4]>,
}

/// Stage a RECTANGLE_LIST draw using the restricted CPU guest-VS executor.
///
/// host_clip_xy must contain one already-converted host clip-space XY pair
/// per guest index, in draw order. The caller owns NDC/viewport/Y conversion;
/// this function deliberately does not guess it. Three guest indices form
/// one rectangle. Unsupported shaders, exports, positions and partial groups
/// are rejected before any GPU/PM4 side effect.
pub fn prepare_guest_rectangle_list_staged(
    draw: &GpuDrawCommand,
    vertex_microcode: &[u32],
    pixel_microcode: &[u32],
    indices: &[u32],
    registers: &[u32],
    host_clip_xy: &[[f32; 2]],
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<StagedGuestRectangleList, RectangleListPreflightError> {
    if draw.primitive_type != 8 {
        return Err(RectangleListPreflightError::UnsupportedPrimitive);
    }
    if draw.index_count as usize != indices.len() || indices.is_empty() || indices.len() % 3 != 0 {
        return Err(RectangleListPreflightError::InvalidRectangleCount);
    }
    if host_clip_xy.len() != indices.len() {
        return Err(RectangleListPreflightError::HostClipPositionCount);
    }

    let plan = prepare_draw_resources(draw, vertex_microcode, pixel_microcode, indices, registers)
        .map_err(RectangleListPreflightError::Resource)?;
    let constants: [[f32; 4]; 256] = std::array::from_fn(|reg| {
        std::array::from_fn(|lane| f32::from_bits(plan.vertex_constant_bits[reg][lane]))
    });
    let pixel_spirv = translate_pixel_add_export(pixel_microcode, &constants)
        .map_err(RectangleListPreflightError::PixelTranslation)?;
    validate_spirv_structure(&pixel_spirv).map_err(RectangleListPreflightError::InvalidSpirv)?;

    // Each index is evaluated independently with a fresh guest register bank.
    let guest_vertices = evaluate_vertex_shader_reference(vertex_microcode, &plan, read_physical)
        .map_err(RectangleListPreflightError::VertexReference)?;
    if guest_vertices.len() != indices.len() {
        return Err(RectangleListPreflightError::InvalidRectangleCount);
    }

    let mut strips = Vec::with_capacity(indices.len() / 3);
    let mut expanded_exports = Vec::with_capacity(indices.len() / 3 * 4);
    let mut position_bytes = Vec::with_capacity(indices.len() / 3 * 4 * 16);
    for primitive in 0..indices.len() / 3 {
        let base = primitive * 3;
        let guest_exports = [
            guest_vertices[base].exports.clone(),
            guest_vertices[base + 1].exports.clone(),
            guest_vertices[base + 2].exports.clone(),
        ];
        let host_positions = [
            host_clip_xy[base],
            host_clip_xy[base + 1],
            host_clip_xy[base + 2],
        ];
        let strip = expand_rectangle_list(&guest_exports, host_positions)
            .map_err(RectangleListPreflightError::Expansion)?;
        for exports in &strip.vertices {
            let position =
                exports.slots[62].ok_or(RectangleListPreflightError::MissingExpandedPosition)?;
            for value in position {
                if !value.is_finite() {
                    return Err(RectangleListPreflightError::NonFiniteExpandedPosition);
                }
                position_bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        expanded_exports.extend(strip.vertices.iter().cloned());
        strips.push(strip);
    }

    Ok(StagedGuestRectangleList {
        strips,
        expanded_exports,
        position_bytes,
        pixel_spirv,
        reference_pixel_rgba8: crate::pixel_spirv::reference_pixel_add_export_rgba8(
            pixel_microcode,
            &constants,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenia_core::gpu::{GpuDrawIndexSource, XENON_GPU_REGISTER_COUNT};

    fn pack(a: u64, b: u64) -> [u32; 3] {
        [
            a as u32,
            ((a >> 32) as u32 & 0xffff) | (((b as u32) & 0xffff) << 16),
            (b >> 16) as u32,
        ]
    }

    fn vertex_shader() -> Vec<u32> {
        let cf = (2_u64 << 44) | 1 | (3 << 12) | (1 << 16);
        let mut code = pack(cf, 0).to_vec();
        code.extend_from_slice(&[
            (2 << 12) | (1 << 20) | (1 << 25),
            (38 << 16) | 0b011_010_001_000,
            4,
        ]);
        code.extend_from_slice(&[
            3 | (15 << 16),
            0,
            (2 << 16) | (2 << 8) | (1 << 31) | (1 << 30),
        ]);
        code.extend_from_slice(&[
            62 | (1 << 15) | (15 << 16),
            0,
            (3 << 16) | (3 << 8) | (1 << 31) | (1 << 30),
        ]);
        code
    }

    fn pixel_shader() -> Vec<u32> {
        let cf = (2_u64 << 44) | 1 | (1 << 12);
        vec![
            cf as u32,
            (cf >> 32) as u32,
            0,
            (1 << 15) | (15 << 16),
            0,
            (3 << 16) | (7 << 8),
        ]
    }

    fn draw(primitive_type: u8, index_count: u16) -> GpuDrawCommand {
        GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type,
            index_count,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: GpuDrawIndexSource::AutoIndex,
        }
    }

    #[test]
    fn runs_guest_vs_three_times_and_stages_four_strip_vertices() {
        let mut registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let fetch = 0x4800 + 4 * 2;
        registers[fetch] = 0x1003;
        registers[fetch + 1] = (16 << 2) | 2;
        let input = [
            [-0.20_f32, -0.20, 0.0, 0.25],
            [0.20, -0.20, 0.0, 0.25],
            [0.0, 0.20, 0.0, 0.25],
        ];
        let host_xy = [[-0.8, -0.8], [0.8, -0.8], [0.0, 0.8]];
        let mut reads = 0;
        let staged = prepare_guest_rectangle_list_staged(
            &draw(8, 3),
            &vertex_shader(),
            &pixel_shader(),
            &[0, 1, 2],
            &registers,
            &host_xy,
            &mut |address| {
                reads += 1;
                let index = address.checked_sub(0x1000)? as usize / 4;
                input.get(index / 4).map(|value| value[index % 4].to_bits())
            },
        )
        .unwrap();

        assert_eq!(reads, 12);
        assert_eq!(staged.strips.len(), 1);
        assert_eq!(staged.expanded_exports.len(), 4);
        assert_eq!(staged.position_bytes.len(), 64);
        assert_eq!(
            staged.strips[0].vertices[3].slots[62],
            Some([-1.6, 0.8, 0.0, 1.0])
        );
        assert_eq!(validate_spirv_structure(&staged.pixel_spirv), Ok(()));
    }

    #[test]
    fn rejects_wrong_primitive_partial_group_and_host_position_mismatch() {
        let registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        assert_eq!(
            prepare_guest_rectangle_list_staged(
                &draw(4, 3),
                &vertex_shader(),
                &pixel_shader(),
                &[0, 1, 2],
                &registers,
                &[[0.0, 0.0]; 3],
                &mut |_| None
            )
            .unwrap_err(),
            RectangleListPreflightError::UnsupportedPrimitive
        );
        assert_eq!(
            prepare_guest_rectangle_list_staged(
                &draw(8, 2),
                &vertex_shader(),
                &pixel_shader(),
                &[0, 1],
                &registers,
                &[[0.0, 0.0]; 2],
                &mut |_| None
            )
            .unwrap_err(),
            RectangleListPreflightError::InvalidRectangleCount
        );
        assert_eq!(
            prepare_guest_rectangle_list_staged(
                &draw(8, 3),
                &vertex_shader(),
                &pixel_shader(),
                &[0, 1, 2],
                &registers,
                &[[0.0, 0.0]; 2],
                &mut |_| None
            )
            .unwrap_err(),
            RectangleListPreflightError::HostClipPositionCount
        );
    }
}
