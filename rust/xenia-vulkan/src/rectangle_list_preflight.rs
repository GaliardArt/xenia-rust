//! CPU staging for guest Xenos RECTANGLE_LIST draws.
//!
//! This executes the bounded guest VS reference once for each input index,
//! expands every group of three exports to a four-vertex strip, and retains
//! all supported interpolators. Host clip XY is derived from guest VS export
//! 62 and the validated PM4 viewport.
//! This module does not submit Vulkan work or authorize PM4 retirement.

use crate::draw_resources::{DrawPreparationError, prepare_draw_resources};
use crate::pixel_spirv::{
    PixelSpirvError, translate_pixel_add_export, translate_pixel_interpolator0_double_export,
};
use crate::pm4_raster_state::SupportedRasterSubset;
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
    InvalidRasterViewport,
    InvalidHostPosition,
    /// Screen-space positions that depth testing, clipping or `w != 1` would make matter.
    UnsupportedScreenSpacePosition,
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
    /// Independent constant-pixel reference; None when a supported guest
    /// interpolator reference is used instead.
    pub reference_pixel_rgba8: Option<[u8; 4]>,
    /// Exact XSDK PS subset: output is 2*interpolator0.rgb and alpha=1.
    pub reference_interpolator0_double: bool,
    /// The pixel shader writes interpolator 0 to color 0 unchanged (see
    /// `is_interpolator0_passthrough_ps`); the proof's reference is `output = input`.
    pub reference_interpolator0_passthrough: bool,
}

/// Convert an accepted guest clip position to host pixel-space XY.
/// The restricted z=0,w=1 form and positive viewport make this affine mapping
/// sufficient for longest-edge selection; it is not a complete Xenos rasterizer.
pub fn guest_clip_position_to_host_xy(
    exports: &VertexExportFile,
    raster: &SupportedRasterSubset,
) -> Result<[f32; 2], RectangleListPreflightError> {
    if raster.viewport_width == 0
        || raster.viewport_height == 0
        || raster
            .viewport_x
            .checked_add(raster.viewport_width)
            .is_none()
        || raster
            .viewport_y
            .checked_add(raster.viewport_height)
            .is_none()
    {
        return Err(RectangleListPreflightError::InvalidRasterViewport);
    }
    let position = exports.slots[62].ok_or(RectangleListPreflightError::MissingExpandedPosition)?;
    if !position.iter().all(|value| value.is_finite()) || position[2] != 0.0 || position[3] != 1.0 {
        return Err(RectangleListPreflightError::InvalidHostPosition);
    }
    let x = raster.viewport_x as f32 + (position[0] + 1.0) * 0.5 * raster.viewport_width as f32;
    let y = if raster.flip_y {
        raster.viewport_y as f32 + (1.0 - position[1]) * 0.5 * raster.viewport_height as f32
    } else {
        raster.viewport_y as f32 + (position[1] + 1.0) * 0.5 * raster.viewport_height as f32
    };
    if !x.is_finite() || !y.is_finite() {
        return Err(RectangleListPreflightError::InvalidHostPosition);
    }
    Ok([x, y])
}

/// Stage a RECTANGLE_LIST draw using the restricted CPU guest-VS executor.
///
/// Host positions are derived internally from VS export 62 and the validated
/// raster viewport; callers cannot inject strip-selection geometry. Three
/// guest indices form one rectangle. Unsupported shaders, exports, positions,
/// raster viewports and partial groups fail before GPU/PM4 side effects.
/// Canary's `DrawExtentEstimator::EstimateVertexMaxY` for a draw whose scissor does not bound
/// the target (`draw_extent_estimator.cc`): run the vertex shader for every index, take the
/// largest exported Y (no divide by W when `vtx_xy_fmt` is set; viewport scale/offset only when
/// enabled), add 0.5 px for the D3D-zero pixel center, add the window offset when enabled, and
/// round up to a whole row (`+127` without MSAA, `+255` with it; then `>> 8`, in 24.8 fixed
/// point). Returns `None` when the estimate cannot be made, never a guess.
pub fn estimate_vertex_max_y_rows(
    draw: &GpuDrawCommand,
    vertex_microcode: &[u32],
    pixel_microcode: &[u32],
    indices: &[u32],
    registers: &[u32],
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Option<u32> {
    use crate::pm4_raster_state::{
        PA_CL_VPORT_YOFFSET, PA_CL_VPORT_YSCALE, PA_CL_VTE_CNTL, PA_SC_WINDOW_OFFSET,
        PA_SU_SC_MODE_CNTL, PA_SU_VTX_CNTL,
    };
    if indices.is_empty() {
        return Some(0);
    }
    let plan =
        prepare_draw_resources(draw, vertex_microcode, pixel_microcode, indices, registers).ok()?;
    let vertices = evaluate_vertex_shader_reference(vertex_microcode, &plan, read_physical).ok()?;
    let vte = *registers.get(PA_CL_VTE_CNTL)?;
    let scale = if vte & 0b100 != 0 {
        f32::from_bits(*registers.get(PA_CL_VPORT_YSCALE)?)
    } else {
        1.0
    };
    let offset = if vte & 0b1000 != 0 {
        f32::from_bits(*registers.get(PA_CL_VPORT_YOFFSET)?)
    } else {
        0.0
    };
    let xy_already_divided = vte & (1 << 8) != 0;
    let mut max_y = f32::MIN;
    for vertex in &vertices {
        let position = vertex.exports.slots[62]?;
        let mut y = position[1];
        if !xy_already_divided {
            y /= position[3];
        }
        y = y * scale + offset;
        if y.is_finite() && y > max_y {
            max_y = y;
        }
    }
    if max_y == f32::MIN {
        return None;
    }
    let window_offset = if *registers.get(PA_SU_SC_MODE_CNTL)? & (1 << 16) != 0 {
        // The signed window Y offset occupies bits 16..30 of PA_SC_WINDOW_OFFSET.
        let raw = (*registers.get(PA_SC_WINDOW_OFFSET)? >> 16) & 0x7FFF;
        Some(if raw & 0x4000 != 0 {
            i64::from(raw) - 0x8000
        } else {
            i64::from(raw)
        })
    } else {
        None
    };
    let msaa_1x = (*registers.get(crate::edram_tiled::RB_SURFACE_INFO)? >> 16) & 3 == 0;
    Some(max_y_to_target_rows(
        max_y,
        *registers.get(PA_SU_VTX_CNTL)? & 1 == 0,
        window_offset,
        msaa_1x,
    ))
}

/// The arithmetic tail of Canary's `EstimateVertexMaxY`, in 24.8 fixed point: round the largest
/// vertex Y to nearest-even 1/256 (`FloatToD3D11Fixed16p8`), add half a pixel for the D3D-zero
/// pixel center, add the window offset when `vtx_window_offset_enable` is set, then round up to
/// a whole row (`+127` without MSAA, `+255` with it) and drop the fraction.
pub fn max_y_to_target_rows(
    max_y: f32,
    pixel_center_d3d_zero: bool,
    window_y_offset: Option<i64>,
    msaa_1x: bool,
) -> u32 {
    let mut fixed = if max_y.abs() < 1.0 / 512.0 {
        0
    } else {
        (f64::from(max_y) * 256.0)
            .round_ties_even()
            .clamp(-8_388_608.0, 8_388_607.0) as i64
    };
    if pixel_center_d3d_zero {
        fixed += 128;
    }
    if let Some(offset) = window_y_offset {
        fixed += offset * 256;
    }
    let rounding = if msaa_1x { 127 } else { 255 };
    ((fixed.max(0) + rounding) >> 8) as u32
}

/// Convert vertex positions that the shader exports in window pixels (`PA_CL_VTE_CNTL = 0x300`:
/// no viewport transform, XY and Z formats set) to the clip space the rest of the path uses.
///
/// Canary treats such positions as already being in the window: with the D3D-zero pixel center
/// (`PA_SU_VTX_CNTL.pix_center == 0`) they are shifted by half a pixel before rasterization (the
/// same `+0.5` `EstimateVertexMaxY` applies), so a rectangle from -0.5 to 1919.5 covers exactly
/// the pixels 0..=1919. Z is dropped (set to 0): this is only accepted when no depth test or
/// write exists and clipping is disabled, i.e. when Z cannot change a pixel.
pub fn screen_space_positions_to_clip(
    exports: &mut VertexExportFile,
    registers: &[u32],
    width: u32,
    height: u32,
) -> Result<(), RectangleListPreflightError> {
    use crate::pm4_raster_state::{
        PA_CL_CLIP_CNTL, PA_CL_VTE_CNTL, PA_SU_VTX_CNTL, RB_DEPTHCONTROL,
    };
    let state = |index: usize| registers.get(index).copied();
    if state(PA_CL_VTE_CNTL) != Some(0x300)
        || !state(RB_DEPTHCONTROL).is_some_and(crate::pm4_raster_state::depth_cannot_change_pixels)
        || state(PA_CL_CLIP_CNTL).is_none_or(|clip| clip & (1 << 16) == 0)
        || width == 0
        || height == 0
    {
        return Err(RectangleListPreflightError::UnsupportedScreenSpacePosition);
    }
    let shift = if state(PA_SU_VTX_CNTL).is_none_or(|vtx| vtx & 1 == 0) {
        0.5
    } else {
        0.0
    };
    let position = exports.slots[62].ok_or(RectangleListPreflightError::MissingExpandedPosition)?;
    if !position.iter().all(|value| value.is_finite())
        || position[3] != 1.0
        || !(0.0..=1.0).contains(&position[2])
    {
        return Err(RectangleListPreflightError::UnsupportedScreenSpacePosition);
    }
    exports.slots[62] = Some([
        (position[0] + shift) * 2.0 / width as f32 - 1.0,
        (position[1] + shift) * 2.0 / height as f32 - 1.0,
        0.0,
        1.0,
    ]);
    Ok(())
}

pub fn prepare_guest_rectangle_list_staged(
    draw: &GpuDrawCommand,
    vertex_microcode: &[u32],
    pixel_microcode: &[u32],
    indices: &[u32],
    registers: &[u32],
    raster: &SupportedRasterSubset,
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<StagedGuestRectangleList, RectangleListPreflightError> {
    if draw.primitive_type != 8 {
        return Err(RectangleListPreflightError::UnsupportedPrimitive);
    }
    if draw.index_count as usize != indices.len() || indices.is_empty() || indices.len() % 3 != 0 {
        return Err(RectangleListPreflightError::InvalidRectangleCount);
    }
    if raster.viewport_width == 0
        || raster.viewport_height == 0
        || raster
            .viewport_x
            .checked_add(raster.viewport_width)
            .is_none()
        || raster
            .viewport_y
            .checked_add(raster.viewport_height)
            .is_none()
    {
        return Err(RectangleListPreflightError::InvalidRasterViewport);
    }

    let plan = prepare_draw_resources(draw, vertex_microcode, pixel_microcode, indices, registers)
        .map_err(RectangleListPreflightError::Resource)?;
    let constants: [[f32; 4]; 256] = std::array::from_fn(|reg| {
        std::array::from_fn(|lane| f32::from_bits(plan.vertex_constant_bits[reg][lane]))
    });
    let mut reference_interpolator0_passthrough = false;
    let (pixel_spirv, reference_interpolator0_double) =
        match translate_pixel_add_export(pixel_microcode, &constants) {
            Ok(spirv) => (spirv, false),
            Err(_) if crate::pixel_spirv::is_interpolator0_passthrough_ps(pixel_microcode) => {
                // The SPIR-V comes from the general Xenos translator (derived from the
                // microcode); the proof's reference is the independent closed form.
                reference_interpolator0_passthrough = true;
                (
                    crate::xenos_translator::translate_pixel_shader(pixel_microcode)
                        .map_err(|_| {
                            RectangleListPreflightError::PixelTranslation(
                                PixelSpirvError::UnsupportedInstruction,
                            )
                        })?
                        .spirv,
                    false,
                )
            }
            Err(_) => (
                translate_pixel_interpolator0_double_export(pixel_microcode)
                    .map_err(RectangleListPreflightError::PixelTranslation)?,
                true,
            ),
        };
    validate_spirv_structure(&pixel_spirv).map_err(RectangleListPreflightError::InvalidSpirv)?;

    // Each index is evaluated independently with a fresh guest register bank.
    let mut guest_vertices =
        evaluate_vertex_shader_reference(vertex_microcode, &plan, read_physical)
            .map_err(RectangleListPreflightError::VertexReference)?;
    if registers
        .get(crate::pm4_raster_state::PA_CL_VTE_CNTL)
        .copied()
        == Some(0x300)
    {
        for vertex in &mut guest_vertices {
            screen_space_positions_to_clip(
                &mut vertex.exports,
                registers,
                raster.viewport_width,
                raster.viewport_height,
            )?;
        }
    }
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
            guest_clip_position_to_host_xy(&guest_vertices[base].exports, raster)?,
            guest_clip_position_to_host_xy(&guest_vertices[base + 1].exports, raster)?,
            guest_clip_position_to_host_xy(&guest_vertices[base + 2].exports, raster)?,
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
        reference_pixel_rgba8: if reference_interpolator0_double
            || reference_interpolator0_passthrough
        {
            None
        } else {
            crate::pixel_spirv::reference_pixel_add_export_rgba8(pixel_microcode, &constants)
        },
        reference_interpolator0_double,
        reference_interpolator0_passthrough,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen_state() -> Vec<u32> {
        let mut r = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        r[crate::pm4_raster_state::PA_CL_VTE_CNTL] = 0x300;
        r[crate::pm4_raster_state::PA_CL_CLIP_CNTL] = 1 << 16;
        r
    }

    fn exports_at(position: [f32; 4]) -> VertexExportFile {
        let mut exports = VertexExportFile::default();
        exports.slots[62] = Some(position);
        exports
    }

    #[test]
    fn window_pixel_positions_become_clip_space_with_the_d3d_pixel_center() {
        // anarch360's first RECTANGLE_LIST corners: x -0.5..1919.5, y 1071.5..1079.5 on 1920x1080.
        let r = screen_state();
        let clip = |position: [f32; 4]| {
            let mut e = exports_at(position);
            screen_space_positions_to_clip(&mut e, &r, 1920, 1080).unwrap();
            e.slots[62].unwrap()
        };
        let a = clip([-0.5, 1071.5, 0.99998, 1.0]);
        let b = clip([1919.5, 1079.5, 0.99998, 1.0]);
        assert_eq!((a[0], a[2], a[3]), (-1.0, 0.0, 1.0));
        assert_eq!(b[0], 1.0);
        // The pixel centers of rows 1072..=1079 are covered; row 1071's is not.
        let to_pixel_edge = |ndc: f32| (ndc + 1.0) * 0.5 * 1080.0;
        assert_eq!((to_pixel_edge(a[1]), to_pixel_edge(b[1])), (1072.0, 1080.0));
        // With the half-pixel (OpenGL-style) center nothing is shifted.
        let mut gl = screen_state();
        gl[crate::pm4_raster_state::PA_SU_VTX_CNTL] = 1;
        let mut e = exports_at([0.0, 0.0, 0.0, 1.0]);
        screen_space_positions_to_clip(&mut e, &gl, 1920, 1080).unwrap();
        assert_eq!(e.slots[62].unwrap()[0], -1.0);
    }

    #[test]
    fn window_pixel_positions_are_refused_when_depth_clip_or_w_could_matter() {
        let refuse = |mutate: &dyn Fn(&mut Vec<u32>), position: [f32; 4]| {
            let mut r = screen_state();
            mutate(&mut r);
            let mut e = exports_at(position);
            assert_eq!(
                screen_space_positions_to_clip(&mut e, &r, 1920, 1080),
                Err(RectangleListPreflightError::UnsupportedScreenSpacePosition)
            );
        };
        let ok = [10.0, 10.0, 0.5, 1.0];
        refuse(&|r| r[crate::pm4_raster_state::RB_DEPTHCONTROL] = 1, ok);
        refuse(&|r| r[crate::pm4_raster_state::PA_CL_CLIP_CNTL] = 0, ok);
        refuse(&|r| r[crate::pm4_raster_state::PA_CL_VTE_CNTL] = 0x43f, ok);
        refuse(&|_| {}, [10.0, 10.0, 0.5, 2.0]);
        refuse(&|_| {}, [10.0, 10.0, 1.5, 1.0]);
        refuse(&|_| {}, [10.0, 10.0, f32::NAN, 1.0]);
    }

    #[test]
    fn target_rows_follow_canarys_estimate_vertex_max_y() {
        // anarch360's first RECTANGLE_LIST: largest vertex Y 1079.5, D3D-zero pixel center.
        assert_eq!(max_y_to_target_rows(1079.5, true, None, true), 1080);
        // Half a pixel less is one row less; with MSAA the rounding is stricter.
        assert_eq!(max_y_to_target_rows(1079.0, true, None, true), 1079);
        assert_eq!(max_y_to_target_rows(1079.0, true, None, false), 1080);
        // Pixel center at .5 adds nothing, and an edge at 719.5 is exclusive (top-left rule):
        // the center of row 719 is not covered, so 719 rows (719.5*256+127)>>8. A window
        // offset moves the bottom.
        assert_eq!(max_y_to_target_rows(719.5, false, None, true), 719);
        assert_eq!(max_y_to_target_rows(720.0, false, None, true), 720);
        assert_eq!(max_y_to_target_rows(100.0, true, Some(8), true), 108);
        // Negative extents clamp to zero rows.
        assert_eq!(max_y_to_target_rows(-50.0, true, None, true), 0);
    }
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
        let mut reads = 0;
        let staged = prepare_guest_rectangle_list_staged(
            &draw(8, 3),
            &vertex_shader(),
            &pixel_shader(),
            &[0, 1, 2],
            &registers,
            &crate::pm4_raster_state::SupportedRasterSubset {
                x: 0,
                y: 0,
                width: 64,
                height: 64,
                viewport_x: 0,
                viewport_y: 0,
                viewport_width: 64,
                viewport_height: 64,
                flip_y: false,
                cull_front: false,
                cull_back: false,
                front_clockwise: false,
            },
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
    fn stages_multiple_guest_rectangles_as_independent_four_vertex_strips() {
        let mut registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let fetch = 0x4800 + 4 * 2;
        registers[fetch] = 0x1003;
        registers[fetch + 1] = (24 << 2) | 2;
        let input = [
            [-0.20_f32, -0.20, 0.0, 0.25],
            [0.20, -0.20, 0.0, 0.25],
            [0.0, 0.20, 0.0, 0.25],
            [-0.10, -0.10, 0.0, 0.25],
            [0.10, -0.10, 0.0, 0.25],
            [0.0, 0.10, 0.0, 0.25],
        ];
        let raster = crate::pm4_raster_state::SupportedRasterSubset {
            x: 0,
            y: 0,
            width: 64,
            height: 64,
            viewport_x: 0,
            viewport_y: 0,
            viewport_width: 64,
            viewport_height: 64,
            flip_y: false,
            cull_front: false,
            cull_back: false,
            front_clockwise: false,
        };
        let mut reads = 0;
        let staged = prepare_guest_rectangle_list_staged(
            &draw(8, 6),
            &vertex_shader(),
            &pixel_shader(),
            &[0, 1, 2, 3, 4, 5],
            &registers,
            &raster,
            &mut |address| {
                reads += 1;
                let index = address.checked_sub(0x1000)? as usize / 4;
                input.get(index / 4).map(|value| value[index % 4].to_bits())
            },
        )
        .unwrap();

        assert_eq!(reads, 24);
        assert_eq!(staged.strips.len(), 2);
        assert_eq!(staged.expanded_exports.len(), 8);
        assert_eq!(staged.position_bytes.len(), 128);
        assert_eq!(
            staged.strips[0].vertices[3].slots[62],
            Some([-1.6, 0.8, 0.0, 1.0])
        );
        assert_eq!(
            staged.strips[1].vertices[3].slots[62],
            Some([-0.8, 0.4, 0.0, 1.0])
        );
        let stream =
            crate::rectangle_list_vertex_stream::encode_rectangle_list_strips(&staged.strips)
                .unwrap();
        assert_eq!(stream.strip_ranges, [0..4, 4..8]);
        assert_eq!(
            stream.bytes.len(),
            8 * crate::rectangle_list_vertex_stream::RECTANGLE_LIST_VERTEX_STRIDE_BYTES
        );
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
                &crate::pm4_raster_state::SupportedRasterSubset {
                    x: 0,
                    y: 0,
                    width: 64,
                    height: 64,
                    viewport_x: 0,
                    viewport_y: 0,
                    viewport_width: 64,
                    viewport_height: 64,
                    flip_y: false,
                    cull_front: false,
                    cull_back: false,
                    front_clockwise: false,
                },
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
                &crate::pm4_raster_state::SupportedRasterSubset {
                    x: 0,
                    y: 0,
                    width: 64,
                    height: 64,
                    viewport_x: 0,
                    viewport_y: 0,
                    viewport_width: 64,
                    viewport_height: 64,
                    flip_y: false,
                    cull_front: false,
                    cull_back: false,
                    front_clockwise: false,
                },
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
                &crate::pm4_raster_state::SupportedRasterSubset {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                    viewport_x: 0,
                    viewport_y: 0,
                    viewport_width: 0,
                    viewport_height: 1,
                    flip_y: false,
                    cull_front: false,
                    cull_back: false,
                    front_clockwise: false,
                },
                &mut |_| None
            )
            .unwrap_err(),
            RectangleListPreflightError::InvalidRasterViewport
        );
    }
    #[test]
    fn derives_host_xy_from_guest_clip_position_and_validated_viewport() {
        let mut exports = VertexExportFile::default();
        exports.slots[62] = Some([-1.0, 1.0, 0.0, 1.0]);
        let raster = crate::pm4_raster_state::SupportedRasterSubset {
            x: 0,
            y: 0,
            width: 64,
            height: 32,
            viewport_x: 4,
            viewport_y: 6,
            viewport_width: 16,
            viewport_height: 12,
            flip_y: false,
            cull_front: false,
            cull_back: false,
            front_clockwise: false,
        };
        assert_eq!(
            guest_clip_position_to_host_xy(&exports, &raster),
            Ok([4.0, 18.0])
        );
        exports.slots[62] = Some([0.0, f32::NAN, 0.0, 1.0]);
        assert_eq!(
            guest_clip_position_to_host_xy(&exports, &raster),
            Err(RectangleListPreflightError::InvalidHostPosition)
        );
        exports.slots[62] = Some([0.0, 0.0, 1.0, 1.0]);
        assert_eq!(
            guest_clip_position_to_host_xy(&exports, &raster),
            Err(RectangleListPreflightError::InvalidHostPosition)
        );
    }

    #[test]
    fn derives_host_xy_with_negative_guest_viewport_y_scale() {
        let mut exports = VertexExportFile::default();
        exports.slots[62] = Some([0.0, 0.5, 0.0, 1.0]);
        let raster = crate::pm4_raster_state::SupportedRasterSubset {
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            viewport_x: 0,
            viewport_y: 0,
            viewport_width: 1280,
            viewport_height: 720,
            flip_y: true,
            cull_front: false,
            cull_back: false,
            front_clockwise: false,
        };
        assert_eq!(
            guest_clip_position_to_host_xy(&exports, &raster),
            Ok([640.0, 180.0])
        );
    }
}
