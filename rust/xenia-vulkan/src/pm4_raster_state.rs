//! Fail-closed raster-state preflight for the narrowly implemented Vulkan
//! triangle/1x-RGBA8 path. This is NOT a translation of all Xenos GPU state
//! and does not authorize retiring a PM4 draw.
//!
//! A nonzero, unhandled render-state register must not silently inherit the
//! host pipeline's fixed defaults. All non-render bank registers (including
//! shader constants and fetch descriptors) are checked by their own modules.

/// The currently observed render-target and copy register bank occupies
/// 0x2000..0x2400. RB_SURFACE_INFO (0x2000), RB_COLOR_INFO (0x2001)
/// and RB_COPY_CONTROL through RB_COPY_DEST_INFO (0x2318..0x231b)
/// are explicitly decoded by other preflight modules.
pub const RASTER_STATE_START: usize = 0x2000;
pub const RASTER_STATE_END: usize = 0x2400;
pub const RB_COLOR_MASK: usize = 0x2104;
pub const PA_SC_WINDOW_SCISSOR_TL: usize = 0x2081;
pub const PA_SC_WINDOW_SCISSOR_BR: usize = 0x2082;
pub const PA_SC_WINDOW_OFFSET: usize = 0x2080;
pub const PA_SC_SCREEN_SCISSOR_TL: usize = 0x200e;
pub const PA_SC_SCREEN_SCISSOR_BR: usize = 0x200f;
pub const VGT_MAX_VTX_INDX: usize = 0x2100;
pub const VGT_MIN_VTX_INDX: usize = 0x2101;
pub const VGT_INDX_OFFSET: usize = 0x2102;
pub const VGT_MULTI_PRIM_IB_RESET_INDX: usize = 0x2103;
pub const RB_BLEND_RED: usize = 0x2105;
pub const RB_STENCILREFMASK_BF: usize = 0x210c;
pub const RB_STENCILREFMASK: usize = 0x210d;
pub const PA_CL_VPORT_ZSCALE: usize = 0x2113;
pub const PA_CL_VPORT_ZOFFSET: usize = 0x2114;
pub const SQ_PROGRAM_CNTL: usize = 0x2180;
pub const SQ_CONTEXT_MISC: usize = 0x2181;
pub const SQ_INTERPOLATOR: usize = 0x2182;
pub const RB_DEPTHCONTROL: usize = 0x2200;

/// Stencil off and either no depth test or compare ALWAYS (bits 4-6 = 7): no pixel of the
/// draw can depend on the depth/stencil contents, so the draw is correct without a depth
/// attachment. A Z write still changes the (unmodeled) depth surface; the backend counts that.
pub fn depth_cannot_change_pixels(depth: u32) -> bool {
    depth & 1 == 0 && (depth & 0b10 == 0 || (depth >> 4) & 7 == 7)
}
pub const RB_BLENDCONTROL0: usize = 0x2201;
pub const RB_COLORCONTROL: usize = 0x2202;
pub const RB_HIZCONTROL: usize = 0x2203;
pub const PA_SU_POINT_SIZE: usize = 0x2280;
pub const PA_SU_POINT_MINMAX: usize = 0x2281;
pub const PA_SU_VTX_CNTL: usize = 0x2302;
pub const SQ_VS_CONST: usize = 0x2307;
pub const SQ_PS_CONST: usize = 0x2308;
pub const PA_SC_AA_MASK: usize = 0x2312;
pub const PA_CL_CLIP_CNTL: usize = 0x2204;
pub const PA_SU_SC_MODE_CNTL: usize = 0x2205;
pub const PA_CL_VTE_CNTL: usize = 0x2206;
pub const PA_CL_VPORT_XSCALE: usize = 0x210f;
pub const PA_CL_VPORT_XOFFSET: usize = 0x2110;
pub const PA_CL_VPORT_YSCALE: usize = 0x2111;
pub const PA_CL_VPORT_YOFFSET: usize = 0x2112;

/// The only Xenos raster subset for which the host diagnostic has a
/// corresponding viewport/scissor/cull pipeline representation. This is not
/// an authorization to retire a PM4 draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SupportedRasterSubset {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub viewport_x: u32,
    pub viewport_y: u32,
    pub viewport_width: u32,
    pub viewport_height: u32,
    /// Xenos permits a negative Y viewport scale; RECTANGLE_LIST staging
    /// flips clip-space Y before Vulkan's positive-height viewport.
    pub flip_y: bool,
    pub cull_front: bool,
    pub cull_back: bool,
    pub front_clockwise: bool,
}

/// Derive the active Xenos color target extent from surface pitch and
/// guest viewport/scissor state. RB_COPY_DEST_PITCH belongs to resolve/copy
/// packets and is not a reliable source for the draw target dimensions.
pub fn decode_guest_render_target_extent(
    registers: &[u32],
) -> Result<(u32, u32), RasterStateError> {
    decode_guest_render_target_extent_estimated(registers, None)
}

/// Canary's `DrawExtentEstimator` condition: the window and screen scissor reach 8192, so the
/// scissor says nothing about the target height and it comes from the draw's own vertices.
pub fn scissor_is_unbounded(registers: &[u32]) -> bool {
    let tl = registers.get(PA_SC_WINDOW_SCISSOR_TL).copied().unwrap_or(1);
    let br = registers.get(PA_SC_WINDOW_SCISSOR_BR).copied().unwrap_or(0);
    tl == 0 && (br & 0x3fff) >= 0x2000 && ((br >> 16) & 0x3fff) >= 0x2000
}

/// True when [`decode_guest_render_target_extent_estimated`] needs the height estimated from
/// the vertices: screen-space vertices (`PA_CL_VTE_CNTL=0x300`, no viewport) and no scissor.
pub fn extent_needs_vertex_estimate(registers: &[u32]) -> bool {
    registers.get(PA_CL_VTE_CNTL).copied() == Some(0x300) && scissor_is_unbounded(registers)
}

/// As [`decode_guest_render_target_extent`], with the height Canary estimates from the draw's
/// vertices (`EstimateVertexMaxY`) for an unbounded scissor.
pub fn decode_guest_render_target_extent_estimated(
    registers: &[u32],
    estimated_height: Option<u32>,
) -> Result<(u32, u32), RasterStateError> {
    let surface_info = *registers
        .get(crate::edram_tiled::RB_SURFACE_INFO)
        .ok_or(RasterStateError::MissingStateBank)?;
    let width = surface_info & 0x3fff;
    if width == 0 || width > 4096 {
        return Err(RasterStateError::InvalidViewport);
    }

    let vte = *registers
        .get(PA_CL_VTE_CNTL)
        .ok_or(RasterStateError::MissingStateBank)?;
    // `0x300`: screen-space vertices with the viewport transform disabled, so the viewport
    // says nothing about the height (it comes from the scissor or the vertices).
    let viewport_bottom = if vte == 0 || vte == 0x300 {
        0
    } else if vte == 0xf || vte == 0x43f {
        let scale = f32::from_bits(
            *registers
                .get(PA_CL_VPORT_YSCALE)
                .ok_or(RasterStateError::MissingStateBank)?,
        );
        let offset = f32::from_bits(
            *registers
                .get(PA_CL_VPORT_YOFFSET)
                .ok_or(RasterStateError::MissingStateBank)?,
        );
        let origin = if scale < 0.0 {
            offset + scale
        } else {
            offset - scale
        };
        let bottom = origin + 2.0 * scale.abs();
        if ![scale, offset, origin, bottom]
            .iter()
            .all(|value| value.is_finite())
            || scale == 0.0
            || origin < 0.0
            || bottom <= 0.0
            || bottom > 4096.0
            || origin.fract() != 0.0
            || bottom.fract() != 0.0
        {
            return Err(RasterStateError::InvalidViewport);
        }
        bottom as u32
    } else {
        return Err(RasterStateError::InvalidViewport);
    };

    let scissor_tl = *registers
        .get(PA_SC_WINDOW_SCISSOR_TL)
        .ok_or(RasterStateError::MissingStateBank)?;
    let scissor_br = *registers
        .get(PA_SC_WINDOW_SCISSOR_BR)
        .ok_or(RasterStateError::MissingStateBank)?;
    let scissor_bottom = if (scissor_tl == 0 && scissor_br == 0) || scissor_is_unbounded(registers)
    {
        0
    } else {
        let right = scissor_br & 0x3fff;
        let bottom = (scissor_br >> 16) & 0x3fff;
        if right == 0 || right > width || bottom == 0 {
            return Err(RasterStateError::InvalidScissor);
        }
        bottom
    };

    let mut height = viewport_bottom.max(scissor_bottom);
    if height == 0 && extent_needs_vertex_estimate(registers) {
        height = estimated_height.ok_or(RasterStateError::InvalidViewport)?;
    } else if height == 0 {
        let copy_pitch = *registers
            .get(crate::edram_persistence::RB_COPY_DEST_PITCH)
            .ok_or(RasterStateError::MissingStateBank)?;
        height = copy_pitch >> 16;
    }
    let byte_count = u64::from(width) * u64::from(height) * 4;
    if height == 0 || height > 4096 || byte_count > 16 * 1024 * 1024 {
        return Err(RasterStateError::InvalidViewport);
    }
    Ok((width, height))
}

pub fn decode_supported_raster_subset(
    registers: &[u32],
    width: u32,
    height: u32,
) -> Result<SupportedRasterSubset, RasterStateError> {
    validate_no_unhandled_raster_state(registers)?;
    if width == 0 || height == 0 {
        return Err(RasterStateError::InvalidScissor);
    }
    // A Z write (compare ALWAYS) goes to the depth surface at RB_DEPTH_INFO's base; it must not
    // share EDRAM tiles with the color target or it would overwrite the pixels.
    if registers[RB_DEPTHCONTROL] & 0b110 == 0b110 {
        let (tile_w, tile_h) = (
            crate::edram_tiled::EDRAM_TILE_WIDTH,
            crate::edram_tiled::EDRAM_TILE_HEIGHT,
        );
        let pitch = registers[crate::edram_tiled::RB_SURFACE_INFO] & 0x3fff;
        let tiles = u64::from(pitch.div_ceil(tile_w)) * u64::from(height.div_ceil(tile_h));
        let color = u64::from(registers[crate::edram_tiled::RB_COLOR_INFO] & 0x7ff);
        let depth = u64::from(registers[0x2002] & 0x7ff);
        if color < depth + tiles && depth < color + tiles {
            return Err(RasterStateError::UnsupportedRegister {
                index: 0x2002,
                value: registers[0x2002],
            });
        }
    }
    let mode = registers[PA_SU_SC_MODE_CNTL];
    let vte = registers[PA_CL_VTE_CNTL];
    // `msaa_enable` (bit 15) is not read by the Canary pipeline.
    if ((vte == 0x300 || vte == 0x43f) && mode & !(1 << 15) != (1 << 16))
        || (vte != 0x300 && vte != 0x43f && mode & !0x7 != 0)
    {
        return Err(RasterStateError::UnsupportedRegister {
            index: PA_SU_SC_MODE_CNTL,
            value: mode,
        });
    }
    // Only untransformed NDC and the four explicitly enabled XY scale/
    // offset fields are accepted. Z transforms and format conversion require
    // separate depth and shader translation and remain fail-closed.
    if vte != 0 && vte != 0xf && vte != 0x43f && vte != 0x300 {
        return Err(RasterStateError::UnsupportedRegister {
            index: PA_CL_VTE_CNTL,
            value: vte,
        });
    }
    let (viewport_x, viewport_y, viewport_width, viewport_height, flip_y) =
        if vte == 0 || vte == 0x300 {
            (0, 0, width, height, false)
        } else {
            let xs = f32::from_bits(registers[PA_CL_VPORT_XSCALE]);
            let xo = f32::from_bits(registers[PA_CL_VPORT_XOFFSET]);
            let ys = f32::from_bits(registers[PA_CL_VPORT_YSCALE]);
            let yo = f32::from_bits(registers[PA_CL_VPORT_YOFFSET]);
            let x0 = xo - xs;
            let y0 = if ys < 0.0 { yo + ys } else { yo - ys };
            let w = 2.0 * xs;
            let h = 2.0 * ys.abs();
            let flip_y = ys < 0.0;
            if ![xs, xo, ys, yo, x0, y0, w, h].iter().all(|v| v.is_finite())
                || w <= 0.0
                || h <= 0.0
                || x0 < 0.0
                || y0 < 0.0
                || x0 + w > width as f32
                || y0 + h > height as f32
                || x0.fract() != 0.0
                || y0.fract() != 0.0
                || w.fract() != 0.0
                || h.fract() != 0.0
            {
                return Err(RasterStateError::InvalidViewport);
            }
            (x0 as u32, y0 as u32, w as u32, h as u32, flip_y)
        };
    let tl = registers[PA_SC_WINDOW_SCISSOR_TL];
    let br = registers[PA_SC_WINDOW_SCISSOR_BR];
    let (x, y, right, bottom) = if (tl == 0 && br == 0) || scissor_is_unbounded(registers) {
        (0, 0, width, height)
    } else {
        if (tl & 0xc000_c000) != 0 || (br & 0xc000_c000) != 0 {
            return Err(RasterStateError::InvalidScissor);
        }
        (
            tl & 0x3fff,
            (tl >> 16) & 0x3fff,
            br & 0x3fff,
            (br >> 16) & 0x3fff,
        )
    };
    if x >= right || y >= bottom || right > width || bottom > height {
        return Err(RasterStateError::InvalidScissor);
    }
    Ok(SupportedRasterSubset {
        x,
        y,
        width: right - x,
        height: bottom - y,
        viewport_x,
        viewport_y,
        viewport_width,
        viewport_height,
        flip_y,
        cull_front: mode & 1 != 0,
        cull_back: mode & 2 != 0,
        front_clockwise: mode & 4 != 0,
    })
}

const VERIFIED_COLOR_REGISTERS: [usize; 42] = [
    0x2000,
    0x2001,
    PA_SC_SCREEN_SCISSOR_TL,
    PA_SC_SCREEN_SCISSOR_BR,
    PA_SC_WINDOW_OFFSET,
    PA_SC_WINDOW_SCISSOR_TL,
    PA_SC_WINDOW_SCISSOR_BR,
    VGT_MAX_VTX_INDX,
    VGT_MIN_VTX_INDX,
    VGT_INDX_OFFSET,
    RB_COLOR_MASK,
    RB_STENCILREFMASK_BF,
    RB_STENCILREFMASK,
    PA_CL_VPORT_XSCALE,
    PA_CL_VPORT_XOFFSET,
    PA_CL_VPORT_YSCALE,
    PA_CL_VPORT_YOFFSET,
    PA_CL_VPORT_ZSCALE,
    PA_CL_VPORT_ZOFFSET,
    SQ_PROGRAM_CNTL,
    SQ_CONTEXT_MISC,
    SQ_INTERPOLATOR,
    RB_BLENDCONTROL0,
    RB_COLORCONTROL,
    PA_CL_CLIP_CNTL,
    PA_SU_SC_MODE_CNTL,
    PA_CL_VTE_CNTL,
    0x2208,
    PA_SU_POINT_SIZE,
    PA_SU_POINT_MINMAX,
    PA_SU_VTX_CNTL,
    SQ_VS_CONST,
    SQ_PS_CONST,
    PA_SC_AA_MASK,
    0x2318,
    0x2319,
    0x231a,
    0x231b,
    // RB_COPY_DEST_PIXEL_OFFSET: resolve-only state. The guest sets it for a
    // resolve and it persists into the next frame's draws, which never read it.
    0x231c,
    // RB_DEPTH_CLEAR: also resolve-only (the resolve's depth clear value).
    0x231d,
    crate::pm4_color_clear::RB_COLOR_CLEAR,
    crate::pm4_color_clear::RB_COLOR_CLEAR_LO,
];

const XSDK_COLOR_DRAW_STATE: [(usize, u32); 18] = [
    (PA_SC_SCREEN_SCISSOR_TL, 0),
    (PA_SC_SCREEN_SCISSOR_BR, 0x2000_2000),
    (VGT_MAX_VTX_INDX, 0x00ff_ffff),
    (VGT_MIN_VTX_INDX, 0),
    (VGT_INDX_OFFSET, 0),
    (RB_STENCILREFMASK_BF, 0x00ff_ff00),
    (RB_STENCILREFMASK, 0x00ff_ff00),
    (PA_CL_VPORT_ZSCALE, 0x3f80_0000),
    (PA_CL_VPORT_ZOFFSET, 0),
    (RB_DEPTHCONTROL, 0),
    (RB_BLENDCONTROL0, 0x0001_0001),
    (RB_COLORCONTROL, 0x8700_0007),
    (RB_HIZCONTROL, 0),
    (PA_SU_POINT_SIZE, 0x0008_0008),
    (PA_SU_POINT_MINMAX, 0xffff_0000),
    (PA_SU_VTX_CNTL, 4),
    (PA_SC_AA_MASK, 0x0000_ffff),
    (SQ_INTERPOLATOR, 0xffff_ffff),
];

/// The XSDK's exact value, or a value the Canary source proves equivalent for the draws these
/// paths accept (color or screen-space rectangle draws; no points, no stencil, no alpha test).
///
/// * `VGT_MAX_VTX_INDX`: hardware reset default `0x0000FFFF` (`register_file.cc`). It only
///   clamps fetched vertex indices, so any value that clamps no 16-bit index is the same.
/// * `RB_STENCILREFMASK`: unused while stencil is disabled (`RB_DEPTHCONTROL` is already
///   required to be zero).
/// * `PA_SU_POINT_MINMAX`: reset default `0x04000010`; it clamps point sizes only, and these
///   paths draw no points.
/// * `RB_COLORCONTROL`: `alpha_func` (bits 0-2) and the alpha-to-mask offsets (bits 24-31)
///   only matter with `alpha_test_enable` (bit 3) / `alpha_to_mask_enable` (bit 4), so only
///   those two bits are required to be clear (`registers.h`, `RB_COLORCONTROL`).
/// * `SQ_INTERPOLATOR_CNTL`: Canary never reads `param_shade`/`sampling_pattern`.
fn profile_value_accepted(registers: &[u32], index: usize, expected: u32) -> bool {
    let value = registers[index];
    if value == expected {
        return true;
    }
    match index {
        VGT_MAX_VTX_INDX => value >= 0x0000_FFFF,
        RB_STENCILREFMASK => registers[RB_DEPTHCONTROL] & 1 == 0,
        // Canary writes depth only with `z_enable`, and stencil only with `stencil_enable`
        // (`VulkanPipelineCache`): with both off the other fields cannot change a pixel.
        RB_DEPTHCONTROL => depth_cannot_change_pixels(value),
        // `hiz_write_enable` (bit 0) only feeds the hardware's hierarchical-Z cache; Canary reads
        // RB_HIZCONTROL only for visibility-survey draws (`draw_util.cc`), never for these.
        RB_HIZCONTROL => value & !1 == 0,
        // SQ_PROGRAM_CNTL: the register counts, resource flags, export count and ps export mode
        // only size allocations; Canary reads `vs_export_mode` (memexport), `param_gen`,
        // `gen_index_pix` and `gen_index_vtx` for behaviour, and all four must be off.
        SQ_PROGRAM_CNTL => {
            value & (0b111 << 24) == 0
                && value & (1 << 18) == 0
                && value & (1 << 19) == 0
                && value >> 31 == 0
        }
        // `sc_sample_cntl` only chooses between centroid and center interpolation, which differ
        // only when the surface is multisampled (`xenos.h`, `SampleControl`).
        SQ_CONTEXT_MISC => {
            // bits 2-3 are `sc_sample_cntl`: any value is the same on a 1x surface.
            value & !0b1100 == 0 && (registers[crate::edram_tiled::RB_SURFACE_INFO] >> 16) & 3 == 0
        }
        PA_SU_POINT_MINMAX => value == 0x0400_0010,
        RB_COLORCONTROL => value & 0b1_1000 == 0,
        SQ_INTERPOLATOR => true,
        _ => false,
    }
}

const XSDK_SHADER_DRAW_STATE: [(usize, u32); 4] = [
    (SQ_PROGRAM_CNTL, 0x1001_0001),
    (SQ_CONTEXT_MISC, 4),
    (SQ_VS_CONST, 0x000f_f000),
    (SQ_PS_CONST, 0x000f_f100),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterStateError {
    MissingStateBank,
    InvalidScissor,
    InvalidViewport,
    UnsupportedColorTargets(u32),
    UnsupportedRegister { index: usize, value: u32 },
}

/// Xenos RB_COLOR_MASK stores four write-enable bits per color target.
/// The current Vulkan path has exactly one RGBA8 color attachment; accepting
/// nonzero masks for RT1..RT3 would silently lose guest writes.
pub fn decode_rt0_color_write_mask(registers: &[u32]) -> Result<u8, RasterStateError> {
    let raw = *registers
        .get(RB_COLOR_MASK)
        .ok_or(RasterStateError::MissingStateBank)?;
    if raw & !0xf != 0 {
        return Err(RasterStateError::UnsupportedColorTargets(raw));
    }
    Ok((raw & 0xf) as u8)
}

/// A conservative guard, not a promise that all-zero guest raster state
/// reproduces Vulkan's viewport, depth, blend and culling conventions.
/// That semantic proof is a separate gate before any successful PM4 draw.
pub fn validate_no_unhandled_raster_state(registers: &[u32]) -> Result<(), RasterStateError> {
    let bank = registers
        .get(RASTER_STATE_START..RASTER_STATE_END)
        .ok_or(RasterStateError::MissingStateBank)?;
    decode_rt0_color_write_mask(registers)?;
    let vte = registers[PA_CL_VTE_CNTL];
    let xsdk_profile = [
        PA_SC_SCREEN_SCISSOR_BR,
        RB_BLENDCONTROL0,
        RB_COLORCONTROL,
        SQ_PROGRAM_CNTL,
        PA_SU_POINT_SIZE,
        PA_SU_VTX_CNTL,
        PA_SC_AA_MASK,
        SQ_INTERPOLATOR,
    ]
    .iter()
    .any(|&index| registers[index] != 0);
    if xsdk_profile {
        for &(index, expected) in &XSDK_COLOR_DRAW_STATE {
            if !profile_value_accepted(registers, index, expected) {
                return Err(RasterStateError::UnsupportedRegister {
                    index,
                    value: registers[index],
                });
            }
        }
        if vte == 0x43f {
            for &(index, expected) in &XSDK_SHADER_DRAW_STATE {
                if !profile_value_accepted(registers, index, expected) {
                    return Err(RasterStateError::UnsupportedRegister {
                        index,
                        value: registers[index],
                    });
                }
            }
        }
    }
    let mode = registers[0x2208];
    if mode != 0 && mode != 4 {
        return Err(RasterStateError::UnsupportedRegister {
            index: 0x2208,
            value: mode,
        });
    }
    for &index in &[PA_SC_WINDOW_SCISSOR_TL, PA_SC_WINDOW_SCISSOR_BR] {
        if registers[index] & 0xc000_c000 != 0 {
            return Err(RasterStateError::InvalidScissor);
        }
    }
    let vte = registers[PA_CL_VTE_CNTL];
    let clip = registers[PA_CL_CLIP_CNTL];
    let sc_mode = registers[PA_SU_SC_MODE_CNTL];
    if vte != 0 && vte != 0xf && vte != 0x43f && vte != 0x300 {
        return Err(RasterStateError::UnsupportedRegister {
            index: PA_CL_VTE_CNTL,
            value: vte,
        });
    }
    if vte == 0 {
        for &index in &[
            PA_CL_VPORT_XSCALE,
            PA_CL_VPORT_XOFFSET,
            PA_CL_VPORT_YSCALE,
            PA_CL_VPORT_YOFFSET,
        ] {
            if registers[index] != 0 {
                return Err(RasterStateError::UnsupportedRegister {
                    index,
                    value: registers[index],
                });
            }
        }
        if clip != 0 || sc_mode & !0x7 != 0 {
            return Err(RasterStateError::UnsupportedRegister {
                index: PA_SU_SC_MODE_CNTL,
                value: sc_mode,
            });
        }
    } else if vte == 0x300 {
        // XSDK's resolve rectangle emits screen-space XY with clipping
        // disabled and window offset enabled. The window offset must be zero.
        if clip != (1 << 16) || sc_mode != (1 << 16) || registers[PA_SC_WINDOW_OFFSET] != 0 {
            return Err(RasterStateError::UnsupportedRegister {
                index: PA_CL_VTE_CNTL,
                value: vte,
            });
        }
    } else if vte == 0x43f {
        // XSDK normal draws enable XY/Z viewport plus W0, D3D clip space,
        // and window offset with a zero offset. The supported shader subset
        // fixes z=0,w=1, so only the decoded XY transform affects pixels.
        // `msaa_enable` (bit 15) is not read by the Canary pipeline; the sample count comes from
        // RB_SURFACE_INFO.
        if clip != 0x0008_0000
            || sc_mode & !(1 << 15) != (1 << 16)
            || registers[PA_SC_WINDOW_OFFSET] != 0
        {
            return Err(RasterStateError::UnsupportedRegister {
                index: PA_CL_VTE_CNTL,
                value: vte,
            });
        }
    } else if clip != 0 || sc_mode & !0x7 != 0 {
        return Err(RasterStateError::UnsupportedRegister {
            index: PA_SU_SC_MODE_CNTL,
            value: sc_mode,
        });
    }
    for (offset, &value) in bank.iter().enumerate() {
        let index = RASTER_STATE_START + offset;
        // VGT_MULTI_PRIM_IB_RESET_INDX (reset default 0xFFFF) is read only for DMA indices when
        // PA_SU_SC_MODE_CNTL.multi_prim_ib_ena (bit 21) is set (`draw_extent_estimator.cc`).
        let reset_index_unused = index == VGT_MULTI_PRIM_IB_RESET_INDX && sc_mode & (1 << 21) == 0;
        // RB_BLEND_RED/GREEN/BLUE/ALPHA matter only when a blend factor of RT0 is a constant
        // color/alpha one (`BlendFactor` 12..=15 in `xenos.h`); `ONE`/`ZERO` do not read them.
        let blend_constant_unused = (RB_BLEND_RED..=RB_BLEND_RED + 3).contains(&index)
            && [0, 8, 16, 24]
                .iter()
                .all(|shift| !(12..=15).contains(&((registers[RB_BLENDCONTROL0] >> shift) & 0x1F)));
        // RB_BLENDCONTROL1..3 configure render targets 1..3, whose color mask is empty
        // (normalized from the pixel shader's writes), so they cannot take effect.
        let rt_blend_unused = (RB_BLENDCONTROL0 + 8..=RB_BLENDCONTROL0 + 10).contains(&index)
            && (registers[RB_COLOR_MASK] >> (4 * (index - RB_BLENDCONTROL0 - 7))) & 0xF == 0;
        // State of features these draws do not use, accepted only at the hardware reset value
        // the Canary source lists (`register_file.cc`) or when the feature is off:
        // line width/control (no lines), tessellation (VGT_OUTPUT_PATH_CNTL not 1) and the
        // clip guard band (clipping disabled).
        let unused_feature_state = match index {
            // RB_DEPTH_INFO: Canary only manages a depth surface for draws that need one; the
            // surface's overlap with the color tiles is checked by the caller (it knows the size).
            // PA_SC_AA_CONFIG: MSAA sample layout, only meaningful for the 1x approximation's
            // lenient mode, where the surface's multisampling is already being ignored.
            0x2301 => crate::gpu_draw_bridge::lenient_approximations(),
            0x2002 => depth_cannot_change_pixels(registers[RB_DEPTHCONTROL]),
            0x2282 => value == 0x0000_0008,
            0x2300 => value == 0x0000_0400,
            // Vertex reuse tuning: Canary only initializes these, never reads them.
            // pm4_command_processor_implement.h: "RB_SAMPLE_COUNT_CTL is unused by real hardware."
            0x2324 => true,
            0x2316 => value == 0x0000_000E,
            0x2317 => value == 0x0000_0010,
            0x2285..=0x2288 => registers[0x2284] & 3 != 1,
            // The guard band adjusts (reset 2.0 clip, 1.0 discard) are never read by Canary's
            // pipeline, so only a changed value could matter and is refused.
            0x2303 | 0x2305 => value == 0x4000_0000,
            0x2304 | 0x2306 => value == 0x3F80_0000,
            _ => false,
        };
        if !VERIFIED_COLOR_REGISTERS.contains(&index)
            && !unused_feature_state
            && !reset_index_unused
            && !blend_constant_unused
            && !rt_blend_unused
            && !(index == RB_DEPTHCONTROL && depth_cannot_change_pixels(value))
            && !(index == RB_HIZCONTROL && value & !1 == 0)
            && value != 0
        {
            return Err(RasterStateError::UnsupportedRegister { index, value });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn depth_that_cannot_change_a_pixel_is_only_off_or_compare_always_without_stencil() {
        use super::depth_cannot_change_pixels as ok;
        assert!(ok(0), "everything off");
        assert!(ok(0x76), "z test + write with compare ALWAYS (Yu-Gi-Oh!)");
        assert!(ok(0b10 | (7 << 4)), "z test ALWAYS, no write");
        assert!(!ok(0b10 | (1 << 4)), "z test LESS reads depth");
        assert!(!ok(0x77), "stencil enabled");
        assert!(!ok(0x8777), "stencil + depth (anarch360's depth clear)");
    }

    use super::*;

    /// The first RECTANGLE_LIST state a real homebrew (anarch360) leaves, as measured from its
    /// run: hardware-reset defaults for most registers, screen-space vertices, no scissor.
    fn homebrew_clear_state() -> Vec<u32> {
        let mut r = vec![0_u32; 0x5000];
        for (index, value) in [
            (0x2000, 0x1E00_0780),
            (0x200F, 0x2000_2000),
            (0x2082, 0x2000_2000),
            (VGT_MAX_VTX_INDX, 0x0000_FFFF),
            (VGT_MULTI_PRIM_IB_RESET_INDX, 0x0000_FFFF),
            (RB_COLOR_MASK, 0xF),
            (RB_BLEND_RED, 0x3F80_0000),
            (RB_BLEND_RED + 1, 0x3F80_0000),
            (RB_BLEND_RED + 2, 0x3F80_0000),
            (RB_BLEND_RED + 3, 0x3F80_0000),
            (RB_STENCILREFMASK_BF, 0x00FF_FF00),
            (RB_STENCILREFMASK, 0x00FF_0000),
            (PA_CL_VPORT_XSCALE, 0x4470_0000),
            (PA_CL_VPORT_ZSCALE, 0x3F80_0000),
            (SQ_PROGRAM_CNTL, 0x1001_0001),
            (RB_BLENDCONTROL0, 0x0001_0001),
            (0x2209, 0x0001_0001),
            (0x220A, 0x0001_0001),
            (0x220B, 0x0001_0001),
            (PA_CL_CLIP_CNTL, 1 << 16),
            (PA_SU_SC_MODE_CNTL, 1 << 16),
            (PA_CL_VTE_CNTL, 0x300),
            (0x2208, 4),
            (PA_SU_POINT_SIZE, 0x0008_0008),
            (PA_SU_POINT_MINMAX, 0x0400_0010),
            (0x2282, 8),
            (0x2285, 1),
            (0x2286, 0x3F80_0000),
            (0x2287, 0x3F80_0000),
            (0x2288, 0xE),
            (0x2300, 0x400),
            (PA_SU_VTX_CNTL, 4),
            (0x2303, 0x4000_0000),
            (0x2304, 0x3F80_0000),
            (0x2305, 0x4000_0000),
            (0x2306, 0x3F80_0000),
            (PA_SC_AA_MASK, 0xFFFF),
            (0x2316, 0xE),
            (0x2317, 0x10),
            (0x2324, 2),
        ] {
            r[index] = value;
        }
        r
    }

    #[test]
    fn a_state_of_hardware_defaults_and_unused_features_is_accepted() {
        let r = homebrew_clear_state();
        assert!(extent_needs_vertex_estimate(&r));
        assert_eq!(validate_no_unhandled_raster_state(&r), Ok(()));
        // The height comes only from the caller's vertex estimate, never from a guess.
        assert_eq!(
            decode_guest_render_target_extent(&r),
            Err(RasterStateError::InvalidViewport)
        );
        assert_eq!(
            decode_guest_render_target_extent_estimated(&r, Some(1080)),
            Ok((1920, 1080))
        );
        let raster = decode_supported_raster_subset(&r, 1920, 1080).unwrap();
        assert_eq!(
            (raster.x, raster.y, raster.width, raster.height),
            (0, 0, 1920, 1080)
        );
    }

    #[test]
    fn unused_feature_state_is_refused_when_the_feature_could_be_on() {
        let mut base = homebrew_clear_state();
        let refuse = |mutate: &dyn Fn(&mut Vec<u32>)| {
            let mut r = base.clone();
            mutate(&mut r);
            assert!(validate_no_unhandled_raster_state(&r).is_err());
        };
        // A blend factor that reads the constant color makes the blend constants matter.
        refuse(&|r| r[RB_BLENDCONTROL0] = 0x0001_000C);
        // Render targets 1..3 are only ignorable while their color mask is empty.
        refuse(&|r| r[RB_COLOR_MASK] = 0xFF);
        // Tessellation makes the HOS registers matter.
        refuse(&|r| r[0x2284] = 1);
        // A non-default guard band never passes.
        refuse(&|r| r[0x2303] = 0x3F80_0000);
        // Alpha test or alpha-to-mask enabled makes RB_COLORCONTROL matter.
        refuse(&|r| r[RB_COLORCONTROL] = 0x8);
        refuse(&|r| r[RB_COLORCONTROL] = 0x10);
        // Stencil enabled makes the stencil reference/mask matter.
        refuse(&|r| r[RB_DEPTHCONTROL] = 1);
        // A real primitive-restart index (multi_prim_ib_ena) makes the reset index matter.
        refuse(&|r| r[PA_SU_SC_MODE_CNTL] |= 1 << 21);
        // Alpha func alone does not matter while the test is off.
        base[RB_COLORCONTROL] = 0x8700_0007;
        assert_eq!(validate_no_unhandled_raster_state(&base), Ok(()));
    }

    #[test]
    fn a_bounded_scissor_still_decides_the_height() {
        let mut r = homebrew_clear_state();
        r[PA_SC_WINDOW_SCISSOR_TL] = 0;
        r[PA_SC_WINDOW_SCISSOR_BR] = (720 << 16) | 1920;
        assert!(!scissor_is_unbounded(&r));
        assert!(!extent_needs_vertex_estimate(&r));
        assert_eq!(decode_guest_render_target_extent(&r), Ok((1920, 720)));
    }

    #[test]
    fn color_draw_mode_is_explicit_and_copy_mode_is_not_raster() {
        let mut regs = vec![0_u32; RASTER_STATE_END];
        regs[0x2208] = 4;
        assert_eq!(validate_no_unhandled_raster_state(&regs), Ok(()));
        regs[0x2208] = 6;
        assert_eq!(
            validate_no_unhandled_raster_state(&regs),
            Err(RasterStateError::UnsupportedRegister {
                index: 0x2208,
                value: 6,
            })
        );
    }

    #[test]
    fn permits_only_explicitly_decoded_render_target_and_copy_fields() {
        let mut registers = vec![0; RASTER_STATE_END];
        for (index, value) in [
            0x2000,
            0x2001,
            RB_COLOR_MASK,
            0x2318,
            0x2319,
            0x231a,
            0x231b,
        ]
        .into_iter()
        .zip([80, 17, 0, 0, 0x30, 32 | (32 << 16), 6 << 7])
        {
            registers[index] = value;
        }
        assert_eq!(validate_no_unhandled_raster_state(&registers), Ok(()));
        registers[0x2200] = 0x11;
        assert_eq!(
            validate_no_unhandled_raster_state(&registers),
            Err(RasterStateError::UnsupportedRegister {
                index: 0x2200,
                value: 0x11
            })
        );
        registers[0x2200] = 0;
        registers[0x23ff] = 1;
        assert_eq!(
            validate_no_unhandled_raster_state(&registers),
            Err(RasterStateError::UnsupportedRegister {
                index: 0x23ff,
                value: 1
            })
        );
    }

    #[test]
    fn decodes_each_color_channel_and_rejects_other_render_targets() {
        let mut registers = vec![0; RASTER_STATE_END];
        for raw in 0..=15 {
            registers[RB_COLOR_MASK] = raw;
            assert_eq!(decode_rt0_color_write_mask(&registers), Ok(raw as u8));
            assert_eq!(validate_no_unhandled_raster_state(&registers), Ok(()));
        }
        for raw in [0x10, 0x100, 0x1000, 0xffff_ffff] {
            registers[RB_COLOR_MASK] = raw;
            assert_eq!(
                validate_no_unhandled_raster_state(&registers),
                Err(RasterStateError::UnsupportedColorTargets(raw))
            );
        }
    }

    #[test]
    fn decodes_scissor_and_front_back_culling_without_host_defaults() {
        let mut regs = vec![0; RASTER_STATE_END];
        let baseline = decode_supported_raster_subset(&regs, 64, 32).unwrap();
        assert_eq!(
            (baseline.x, baseline.y, baseline.width, baseline.height),
            (0, 0, 64, 32)
        );
        regs[PA_SC_WINDOW_SCISSOR_TL] = 4 | (5 << 16);
        regs[PA_SC_WINDOW_SCISSOR_BR] = 48 | (20 << 16);
        for cull in 0..=7 {
            regs[PA_SU_SC_MODE_CNTL] = cull;
            let raster = decode_supported_raster_subset(&regs, 64, 32).unwrap();
            assert_eq!(
                (raster.x, raster.y, raster.width, raster.height),
                (4, 5, 44, 15)
            );
            assert_eq!(raster.cull_front, cull & 1 != 0);
            assert_eq!(raster.cull_back, cull & 2 != 0);
            assert_eq!(raster.front_clockwise, cull & 4 != 0);
        }
    }

    #[test]
    fn translates_bounded_integer_xy_viewport_without_guessing_depth() {
        let mut regs = vec![0; RASTER_STATE_END];
        regs[PA_CL_VTE_CNTL] = 0xf;
        regs[PA_CL_VPORT_XSCALE] = 8.0_f32.to_bits();
        regs[PA_CL_VPORT_XOFFSET] = 12.0_f32.to_bits();
        regs[PA_CL_VPORT_YSCALE] = 6.0_f32.to_bits();
        regs[PA_CL_VPORT_YOFFSET] = 10.0_f32.to_bits();
        let viewport = decode_supported_raster_subset(&regs, 64, 32).unwrap();
        assert_eq!(
            (
                viewport.viewport_x,
                viewport.viewport_y,
                viewport.viewport_width,
                viewport.viewport_height
            ),
            (4, 4, 16, 12)
        );
        for bad in [f32::NAN, f32::INFINITY, -1.0, 50.0, 1.25] {
            regs[PA_CL_VPORT_XSCALE] = bad.to_bits();
            assert_eq!(
                decode_supported_raster_subset(&regs, 64, 32),
                Err(RasterStateError::InvalidViewport)
            );
        }
        regs[PA_CL_VPORT_XSCALE] = 8.0_f32.to_bits();
        regs[PA_CL_VTE_CNTL] = 0x1f;
        assert!(decode_supported_raster_subset(&regs, 64, 32).is_err());
        regs[PA_CL_VTE_CNTL] = 0;
        assert!(decode_supported_raster_subset(&regs, 64, 32).is_err());
    }

    #[test]
    fn derives_draw_extent_from_surface_pitch_and_viewport_not_copy_pitch() {
        let mut registers = vec![0_u32; RASTER_STATE_END];
        registers[crate::edram_tiled::RB_SURFACE_INFO] = 0x1400_0500;
        registers[crate::edram_persistence::RB_COPY_DEST_PITCH] = 4;
        registers[PA_CL_VTE_CNTL] = 0x43f;
        registers[PA_CL_VPORT_YSCALE] = (-360.0_f32).to_bits();
        registers[PA_CL_VPORT_YOFFSET] = 360.0_f32.to_bits();
        registers[PA_SC_WINDOW_SCISSOR_BR] = 0x02D0_0500;

        assert_eq!(
            decode_guest_render_target_extent(&registers),
            Ok((1280, 720))
        );
    }

    #[test]
    fn accepts_xsdk_normal_draw_viewport_and_d3d_clip_state() {
        let mut registers = vec![0_u32; RASTER_STATE_END];
        registers[RB_COLOR_MASK] = 0xf;
        registers[0x2208] = 4;
        registers[PA_CL_CLIP_CNTL] = 0x0008_0000;
        registers[PA_SU_SC_MODE_CNTL] = 1 << 16;
        registers[PA_CL_VTE_CNTL] = 0x43f;
        registers[PA_SC_WINDOW_SCISSOR_BR] = 0x02D0_0500;
        registers[PA_CL_VPORT_XSCALE] = 640.0_f32.to_bits();
        registers[PA_CL_VPORT_XOFFSET] = 640.0_f32.to_bits();
        registers[PA_CL_VPORT_YSCALE] = (-360.0_f32).to_bits();
        registers[PA_CL_VPORT_YOFFSET] = 360.0_f32.to_bits();

        let raster = decode_supported_raster_subset(&registers, 1280, 720).unwrap();
        assert_eq!(
            (
                raster.viewport_x,
                raster.viewport_y,
                raster.viewport_width,
                raster.viewport_height,
                raster.flip_y,
                raster.cull_front,
                raster.cull_back,
            ),
            (0, 0, 1280, 720, true, false, false)
        );
    }

    #[test]
    fn accepts_xsdk_screen_space_resolve_raster_state() {
        let mut registers = vec![0_u32; RASTER_STATE_END];
        registers[RB_COLOR_MASK] = 0xf;
        registers[PA_CL_CLIP_CNTL] = 1 << 16;
        registers[PA_SU_SC_MODE_CNTL] = 1 << 16;
        registers[PA_CL_VTE_CNTL] = 0x300;
        registers[PA_SC_WINDOW_SCISSOR_BR] = 0x02D0_0500;
        registers[PA_CL_VPORT_XSCALE] = 640.0_f32.to_bits();
        registers[PA_CL_VPORT_XOFFSET] = 640.0_f32.to_bits();
        registers[PA_CL_VPORT_YSCALE] = (-360.0_f32).to_bits();
        registers[PA_CL_VPORT_YOFFSET] = 360.0_f32.to_bits();

        let raster = decode_supported_raster_subset(&registers, 1280, 720).unwrap();
        assert_eq!(
            (
                raster.viewport_x,
                raster.viewport_y,
                raster.viewport_width,
                raster.viewport_height,
                raster.flip_y,
                raster.cull_front,
                raster.cull_back,
            ),
            (0, 0, 1280, 720, false, false, false)
        );
    }

    #[test]
    fn accepts_negative_xenos_viewport_y_scale_as_vertical_flip() {
        let mut registers = vec![0_u32; RASTER_STATE_END];
        registers[0x2208] = 4;
        registers[RB_COLOR_MASK] = 0xf;
        registers[PA_CL_VTE_CNTL] = 0xf;
        registers[PA_CL_VPORT_XSCALE] = 640.0_f32.to_bits();
        registers[PA_CL_VPORT_XOFFSET] = 640.0_f32.to_bits();
        registers[PA_CL_VPORT_YSCALE] = (-360.0_f32).to_bits();
        registers[PA_CL_VPORT_YOFFSET] = 360.0_f32.to_bits();

        let raster = decode_supported_raster_subset(&registers, 1280, 720).unwrap();
        assert_eq!(
            (
                raster.viewport_x,
                raster.viewport_y,
                raster.viewport_width,
                raster.viewport_height,
                raster.flip_y,
            ),
            (0, 0, 1280, 720, true)
        );
    }

    #[test]
    fn rejects_scissor_overflow_and_unimplemented_depth_blend_viewport() {
        let mut regs = vec![0; RASTER_STATE_END];
        regs[PA_SC_WINDOW_SCISSOR_BR] = 65 | (32 << 16);
        assert_eq!(
            decode_supported_raster_subset(&regs, 64, 32),
            Err(RasterStateError::InvalidScissor)
        );
        regs[PA_SC_WINDOW_SCISSOR_BR] = 0;
        regs[PA_SC_WINDOW_SCISSOR_TL] = 1 << 14;
        assert_eq!(
            decode_supported_raster_subset(&regs, 64, 32),
            Err(RasterStateError::InvalidScissor)
        );
        regs[PA_SC_WINDOW_SCISSOR_TL] = 0;
        for index in [0x2200, 0x2201, 0x2202] {
            regs[index] = 1;
            assert!(decode_supported_raster_subset(&regs, 64, 32).is_err());
            regs[index] = 0;
        }
        regs[PA_SU_SC_MODE_CNTL] = 1 << 15;
        assert!(decode_supported_raster_subset(&regs, 64, 32).is_err());
    }

    #[test]
    fn rejects_incomplete_register_bank_instead_of_assuming_zeroes() {
        assert_eq!(
            validate_no_unhandled_raster_state(&vec![0; RASTER_STATE_END - 1]),
            Err(RasterStateError::MissingStateBank)
        );
        assert_eq!(
            validate_no_unhandled_raster_state(&[]),
            Err(RasterStateError::MissingStateBank)
        );
    }
}
