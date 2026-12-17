//! Decode a genuine Xenos *resolve-time* EDRAM color-clear request.
//!
//! The write to RB_COLOR_CLEAR and the enable in RB_COPY_CONTROL are
//! configuration, not GPU completion. On Xenos the clear happens as part
//! of a COPY-mode draw/resolve over the guest vertex rectangle. This decoder
//! intentionally returns only an intent, never an authenticated RT binding,
//! EDRAM sample, memory write or permission to retire DRAW_INDX_2.

pub const RB_MODECONTROL: usize = 0x2208;
pub const RB_COPY_CONTROL: usize = 0x2318;
pub const RB_COLOR_CLEAR: usize = 0x231e;
pub const RB_COLOR_CLEAR_LO: usize = 0x231f;

pub const EDRAM_MODE_COPY: u32 = 6;
pub const COLOR_CLEAR_ENABLE: u32 = 1 << 8;
pub const COPY_CONTROL_CONVERT: u32 = 1 << 20;

/// Exact fixed vertex shader uploaded by XSDK's resolve path. The copy-clear
/// proof reads the same fetch constant and is valid only for this shader.
pub const XSDK_RESOLVE_VERTEX_SHADER: [u32; 12] = [
    0x1001_1002,
    0x0000_1200,
    0xC400_0000,
    0x0000_0000,
    0x1003_C200,
    0x2200_0000,
    0x0008_0000,
    0x0025_3B48,
    0x0000_0002,
    0xC80F_803E,
    0x0000_0000,
    0xC200_0000,
];

pub fn is_xsdk_resolve_vertex_shader(microcode: &[u32]) -> bool {
    microcode.len() >= XSDK_RESOLVE_VERTEX_SHADER.len()
        && microcode[..XSDK_RESOLVE_VERTEX_SHADER.len()] == XSDK_RESOLVE_VERTEX_SHADER
        // XSDK may include zero-filled dword padding after the shader's
        // terminal EXEC_END instruction in IM_LOAD_IMMEDIATE.
        && microcode[XSDK_RESOLVE_VERTEX_SHADER.len()..]
            .iter()
            .all(|word| *word == 0)
}

/// A register-derived candidate, not proof of executed geometry or clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestColorClearCandidate {
    pub raw_clear_color: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestColorClearDecodeError {
    MissingRegister,
    InvalidMode,
    NotCopyMode,
    UnsupportedCopyControl,
}

/// Copy mode is independent from the register writes that configure it.
/// Merely seeing a color-clear bit in regular color/depth mode is not an
/// initialization event. Reject reserved or unsupported copy-control fields
/// instead of silently treating other resolves as a whole-target clear.
pub fn decode_guest_color_clear_candidate(
    registers: &[u32],
) -> Result<Option<GuestColorClearCandidate>, GuestColorClearDecodeError> {
    let mode = *registers
        .get(RB_MODECONTROL)
        .ok_or(GuestColorClearDecodeError::MissingRegister)?;
    let control = *registers
        .get(RB_COPY_CONTROL)
        .ok_or(GuestColorClearDecodeError::MissingRegister)?;
    if mode & !7 != 0 {
        return Err(GuestColorClearDecodeError::InvalidMode);
    }
    if control & COLOR_CLEAR_ENABLE == 0 {
        return Ok(None);
    }
    if mode != EDRAM_MODE_COPY {
        return Err(GuestColorClearDecodeError::NotCopyMode);
    }
    // The first supported candidate is RT0, raw copy, sample 0, color
    // clear only. A candidate still needs independently verified geometry,
    // the old EDRAM resolve and an atomic physical/EDRAM retirement.
    if control != (COLOR_CLEAR_ENABLE | COPY_CONTROL_CONVERT) {
        return Err(GuestColorClearDecodeError::UnsupportedCopyControl);
    }
    let raw_clear_color = *registers
        .get(RB_COLOR_CLEAR)
        .ok_or(GuestColorClearDecodeError::MissingRegister)?;
    let raw_clear_color_lo = *registers
        .get(RB_COLOR_CLEAR_LO)
        .ok_or(GuestColorClearDecodeError::MissingRegister)?;
    if raw_clear_color_lo != raw_clear_color {
        return Err(GuestColorClearDecodeError::UnsupportedCopyControl);
    }
    Ok(Some(GuestColorClearCandidate { raw_clear_color }))
}

/// This is *only* a geometric observation for an eventual COPY-mode
/// clear. It does not execute the resolve, validate prior EDRAM ownership,
/// clear a tile, authenticate a render target or retire any PM4 packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestColorClearRectangle {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestColorClearGeometryError {
    MissingFetch,
    UnsupportedFetch,
    MissingVertex,
    InvalidVertex,
    PartialCoverage,
}

/// Xenia's COPY resolve rectangle is defined by the three float2 vertices
/// in fetch constant zero, not by RB_COPY_DEST_PITCH or RB_COLOR_CLEAR.
/// Restrict this first reference to a 6-dword float2 stream with GPU
/// big-endian dwords and an *exact*, full-size integer bounding box.
/// A verified rectangle is necessary but not sufficient for clear execution.
pub fn inspect_guest_color_clear_rectangle(
    registers: &[u32],
    width: u32,
    height: u32,
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<GuestColorClearRectangle, GuestColorClearGeometryError> {
    if width == 0 || height == 0 {
        return Err(GuestColorClearGeometryError::PartialCoverage);
    }
    let positions = read_guest_copy_triangle_positions(registers, read_physical)?;
    let min_x = positions.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let min_y = positions.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_x = positions
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = positions
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max);
    // Xenos pixel centers are at integer coordinates. XSDK places the
    // resolve quad's outer edges half a pixel up and left of the surface.
    if min_x != -0.5 || min_y != -0.5 || max_x != width as f32 - 0.5 || max_y != height as f32 - 0.5
    {
        return Err(GuestColorClearGeometryError::PartialCoverage);
    }
    Ok(GuestColorClearRectangle { width, height })
}

fn read_guest_copy_triangle_positions(
    registers: &[u32],
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<[(f32, f32); 3], GuestColorClearGeometryError> {
    use crate::guest_vertex_fetch::read_vertex_fetch_constant_from_registers;
    let fetch = read_vertex_fetch_constant_from_registers(registers, 0)
        .map_err(|_| GuestColorClearGeometryError::MissingFetch)?;
    if fetch.endian != 2 || fetch.size_dwords != 6 || fetch.base_address & 3 != 0 {
        return Err(GuestColorClearGeometryError::UnsupportedFetch);
    }
    let mut positions = [(0.0_f32, 0.0_f32); 3];
    for (vertex_index, vertex) in positions.iter_mut().enumerate() {
        let address = u64::from(fetch.base_address) + vertex_index as u64 * 8;
        let first =
            u32::try_from(address).map_err(|_| GuestColorClearGeometryError::InvalidVertex)?;
        let second = first
            .checked_add(4)
            .ok_or(GuestColorClearGeometryError::InvalidVertex)?;
        let x = f32::from_bits(
            read_physical(first).ok_or(GuestColorClearGeometryError::MissingVertex)?,
        );
        let y = f32::from_bits(
            read_physical(second).ok_or(GuestColorClearGeometryError::MissingVertex)?,
        );
        if !x.is_finite() || !y.is_finite() {
            return Err(GuestColorClearGeometryError::InvalidVertex);
        }
        *vertex = (x, y);
    }
    Ok(positions)
}

/// Independently prove that *every* pixel center is covered by the guest
/// rectangle, not merely enclosed by its bounding box. Xenos sample
/// centers are integer coordinates; XSDK places the outer quad edges half
/// a pixel outside the first/last centers. Require every center to be
/// strictly inside all four edges, avoiding edge-rule ambiguity.
///
/// A passing result still does NOT authenticate the clear: scissor, primitive
/// decoding, the previous EDRAM source and ordered COPY+clear retirement
/// must be independently proven by the future PM4 resolve executor.
pub fn prove_guest_copy_clear_full_coverage(
    registers: &[u32],
    width: u32,
    height: u32,
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<GuestColorClearRectangle, GuestColorClearGeometryError> {
    if width < 3 || height < 3 || width > 4096 || height > 4096 {
        return Err(GuestColorClearGeometryError::PartialCoverage);
    }
    let vertices = read_guest_copy_triangle_positions(registers, read_physical)?;
    let p0 = vertices[0];
    let p1 = vertices[1];
    let p2 = vertices[2];
    // The longest edge is the rectangle's diagonal. The fourth corner mirrors
    // the remaining vertex across it, whatever order the guest wrote them in.
    let squared = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2);
    let (d01, d02, d12) = (squared(p0, p1), squared(p0, p2), squared(p1, p2));
    let (corner, a, b) = if d12 >= d01 && d12 >= d02 {
        (p0, p1, p2)
    } else if d02 >= d01 {
        (p1, p2, p0)
    } else {
        (p2, p0, p1)
    };
    let quad = [corner, a, (a.0 + b.0 - corner.0, a.1 + b.1 - corner.1), b];
    let mut twice_area = 0.0_f32;
    for index in 0..4 {
        let a = quad[index];
        let b = quad[(index + 1) % 4];
        twice_area += a.0 * b.1 - a.1 * b.0;
    }
    if !twice_area.is_finite() || twice_area.abs() < 0.0001 {
        return Err(GuestColorClearGeometryError::PartialCoverage);
    }
    let orientation = twice_area.signum();
    // XSDK's resolve packet is RECTANGLE_LIST, not TRIANGLE_LIST. Its
    // fourth corner is the parallelogram completion of the three fetched
    // float2 vertices. Prove every pixel center against all four edges.
    for y in 0..height {
        for x in 0..width {
            let point = (x as f32, y as f32);
            for index in 0..4 {
                let a = quad[index];
                let b = quad[(index + 1) % 4];
                let dx = b.0 - a.0;
                let dy = b.1 - a.1;
                let length = dx.hypot(dy);
                if !length.is_finite() || length <= 0.0 {
                    return Err(GuestColorClearGeometryError::PartialCoverage);
                }
                let cross = dx * (point.1 - a.1) - dy * (point.0 - a.0);
                let distance = orientation * cross / length;
                if !distance.is_finite() || distance <= 0.0001 {
                    return Err(GuestColorClearGeometryError::PartialCoverage);
                }
            }
        }
    }
    Ok(GuestColorClearRectangle { width, height })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registers() -> Vec<u32> {
        vec![0_u32; RB_COLOR_CLEAR_LO + 1]
    }

    #[test]
    fn copy_clear_accepts_xsdk_corner_order() {
        let mut regs = registers();
        regs.resize(0x4802, 0);
        regs[0x4800] = 0x1003;
        regs[0x4801] = (6 << 2) | 2;
        // Top left, top right, bottom right, as xsdk_gpu_rectangle writes them.
        let corners = [-0.5_f32, -0.5, 1279.5, 0.0, 1279.5, 719.5];
        let mut read = |address: u32| {
            let index = (address.checked_sub(0x1000)? / 4) as usize;
            corners.get(index).map(|f| f.to_bits())
        };
        assert!(prove_guest_copy_clear_full_coverage(&regs, 1280, 720, &mut read).is_ok());
        assert_eq!(
            prove_guest_copy_clear_full_coverage(&regs, 1280, 736, &mut read),
            Err(GuestColorClearGeometryError::PartialCoverage)
        );
    }

    #[test]
    fn copy_clear_rectangle_list_proves_parallelogram_coverage() {
        let mut regs = registers();
        regs.resize(0x4802, 0);
        regs[0x4800] = 0x1003;
        regs[0x4801] = (6 << 2) | 2;
        // Three vertices complete a full 32x16 parallelogram; the source
        // packet is RECTANGLE_LIST, so the fourth corner is part of the draw.
        let half_triangle = [-0.5_f32, -0.5, 31.5, 0.0, -0.5, 15.5];
        let mut half_read = |address: u32| {
            let index = (address.checked_sub(0x1000)? / 4) as usize;
            half_triangle.get(index).map(|f| f.to_bits())
        };
        assert_eq!(
            inspect_guest_color_clear_rectangle(&regs, 32, 16, &mut half_read),
            Ok(GuestColorClearRectangle {
                width: 32,
                height: 16,
            })
        );
        assert_eq!(
            prove_guest_copy_clear_full_coverage(&regs, 32, 16, &mut half_read),
            Ok(GuestColorClearRectangle {
                width: 32,
                height: 16,
            })
        );
        assert_eq!(
            prove_guest_copy_clear_full_coverage(&regs, 32, 32, &mut half_read),
            Err(GuestColorClearGeometryError::PartialCoverage)
        );
        // Oversized parallelogram safely encloses all pixel centers. This is
        // geometry evidence, not a PM4 commit.
        let full_triangle = [-64.0_f32, -64.0, 128.0, -64.0, -64.0, 128.0];
        let mut full_read = |address: u32| {
            let index = (address.checked_sub(0x1000)? / 4) as usize;
            full_triangle.get(index).map(|f| f.to_bits())
        };
        assert_eq!(
            prove_guest_copy_clear_full_coverage(&regs, 32, 16, &mut full_read),
            Ok(GuestColorClearRectangle {
                width: 32,
                height: 16,
            })
        );
        assert_eq!(
            prove_guest_copy_clear_full_coverage(&regs, 32, 32, &mut full_read),
            Ok(GuestColorClearRectangle {
                width: 32,
                height: 32,
            })
        );
        let diamond = [16.0_f32, 0.0, 32.0, 16.0, 0.0, 16.0];
        let mut diamond_read = |address: u32| {
            let index = (address.checked_sub(0x1000)? / 4) as usize;
            diamond.get(index).map(|value| value.to_bits())
        };
        assert_eq!(
            prove_guest_copy_clear_full_coverage(&regs, 32, 32, &mut diamond_read),
            Err(GuestColorClearGeometryError::PartialCoverage)
        );
        let square_cover = [-128.0_f32, -128.0, 256.0, -128.0, -128.0, 256.0];
        let mut square_read = |address: u32| {
            let index = (address.checked_sub(0x1000)? / 4) as usize;
            square_cover.get(index).map(|f| f.to_bits())
        };
        assert_eq!(
            prove_guest_copy_clear_full_coverage(&regs, 32, 32, &mut square_read),
            Ok(GuestColorClearRectangle {
                width: 32,
                height: 32,
            })
        );
        assert_eq!(
            prove_guest_copy_clear_full_coverage(&regs, 2, 16, &mut full_read),
            Err(GuestColorClearGeometryError::PartialCoverage)
        );
        assert_eq!(
            prove_guest_copy_clear_full_coverage(&regs, 32, 16, &mut |_| None),
            Err(GuestColorClearGeometryError::MissingVertex)
        );
        let degenerate = [0.0_f32, 0.0, 32.0, 0.0, 16.0, 0.0];
        let mut degenerate_read = |address: u32| {
            let index = (address.checked_sub(0x1000)? / 4) as usize;
            degenerate.get(index).map(|f| f.to_bits())
        };
        assert_eq!(
            prove_guest_copy_clear_full_coverage(&regs, 32, 16, &mut degenerate_read),
            Err(GuestColorClearGeometryError::PartialCoverage)
        );
    }

    #[test]
    fn fetch_zero_resolve_vertices_observe_only_full_surface_rectangle() {
        let mut regs = registers();
        regs.resize(0x4802, 0);
        regs[0x4800] = 0x1003;
        regs[0x4801] = (6 << 2) | 2;
        let vertices = [-0.5_f32, -0.5, 31.5, 0.0, -0.5, 15.5];
        let mut read = |address: u32| {
            let index = (address.checked_sub(0x1000)? / 4) as usize;
            vertices.get(index).map(|v| v.to_bits())
        };
        assert_eq!(
            inspect_guest_color_clear_rectangle(&regs, 32, 16, &mut read),
            Ok(GuestColorClearRectangle {
                width: 32,
                height: 16,
            })
        );
        assert_eq!(
            inspect_guest_color_clear_rectangle(&regs, 32, 32, &mut read),
            Err(GuestColorClearGeometryError::PartialCoverage)
        );
        assert_eq!(
            inspect_guest_color_clear_rectangle(&regs, 32, 16, &mut |_| None),
            Err(GuestColorClearGeometryError::MissingVertex)
        );
        regs[0x4801] = 6 << 2;
        assert_eq!(
            inspect_guest_color_clear_rectangle(&regs, 32, 16, &mut read),
            Err(GuestColorClearGeometryError::UnsupportedFetch)
        );
        regs[0x4801] = (6 << 2) | 2;
        let invalid = [f32::NAN, 0.0, 32.0, 0.0, 0.0, 16.0];
        let mut invalid_read = |address: u32| {
            let index = (address.checked_sub(0x1000)? / 4) as usize;
            invalid.get(index).map(|v| v.to_bits())
        };
        assert_eq!(
            inspect_guest_color_clear_rectangle(&regs, 32, 16, &mut invalid_read),
            Err(GuestColorClearGeometryError::InvalidVertex)
        );
    }

    #[test]
    fn pins_the_xsdk_resolve_vertex_shader_exactly() {
        assert!(is_xsdk_resolve_vertex_shader(&XSDK_RESOLVE_VERTEX_SHADER));
        let mut altered = XSDK_RESOLVE_VERTEX_SHADER;
        altered[7] ^= 1;
        assert!(!is_xsdk_resolve_vertex_shader(&altered));
    }

    #[test]
    fn accepts_zero_padding_after_xsdk_resolve_shader_end() {
        let mut padded = XSDK_RESOLVE_VERTEX_SHADER.to_vec();
        padded.extend_from_slice(&[0, 0, 0]);
        assert!(is_xsdk_resolve_vertex_shader(&padded));
        padded[13] = 1;
        assert!(!is_xsdk_resolve_vertex_shader(&padded));
    }

    #[test]
    fn copy_mode_color_clear_is_only_an_intent() {
        let mut regs = registers();
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY;
        regs[RB_COPY_CONTROL] = COLOR_CLEAR_ENABLE | COPY_CONTROL_CONVERT;
        regs[RB_COLOR_CLEAR] = 0xff00_0000;
        regs[RB_COLOR_CLEAR_LO] = 0xff00_0000;
        assert_eq!(
            decode_guest_color_clear_candidate(&regs),
            Ok(Some(GuestColorClearCandidate {
                raw_clear_color: 0xff00_0000,
            }))
        );
        regs[RB_COLOR_CLEAR] = 0x1122_3344;
        regs[RB_COLOR_CLEAR_LO] = 0x1122_3344;
        assert_eq!(
            decode_guest_color_clear_candidate(&regs),
            Ok(Some(GuestColorClearCandidate {
                raw_clear_color: 0x1122_3344,
            }))
        );
    }

    #[test]
    fn register_writes_and_non_copy_mode_cannot_initialize_edram() {
        let mut regs = registers();
        regs[RB_COLOR_CLEAR] = 0xff00_0000;
        assert_eq!(decode_guest_color_clear_candidate(&regs), Ok(None));
        regs[RB_COPY_CONTROL] = COLOR_CLEAR_ENABLE;
        for mode in [0, 4, 5] {
            regs[RB_MODECONTROL] = mode;
            assert_eq!(
                decode_guest_color_clear_candidate(&regs),
                Err(GuestColorClearDecodeError::NotCopyMode)
            );
        }
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY;
        regs[RB_COPY_CONTROL] = 0;
        assert_eq!(decode_guest_color_clear_candidate(&regs), Ok(None));
    }

    #[test]
    fn rejects_depth_msaa_other_targets_or_reserved_bits() {
        let mut regs = registers();
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY;
        for extra in [1, 1 << 4, 1 << 9, 1 << 10, 1 << 31] {
            regs[RB_COPY_CONTROL] = COLOR_CLEAR_ENABLE | COPY_CONTROL_CONVERT | extra;
            assert_eq!(
                decode_guest_color_clear_candidate(&regs),
                Err(GuestColorClearDecodeError::UnsupportedCopyControl)
            );
        }
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY | (1 << 3);
        regs[RB_COPY_CONTROL] = COLOR_CLEAR_ENABLE;
        assert_eq!(
            decode_guest_color_clear_candidate(&regs),
            Err(GuestColorClearDecodeError::InvalidMode)
        );
        assert_eq!(
            decode_guest_color_clear_candidate(&regs[..RB_COPY_CONTROL]),
            Err(GuestColorClearDecodeError::MissingRegister)
        );
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY;
        regs[RB_COPY_CONTROL] = COLOR_CLEAR_ENABLE | COPY_CONTROL_CONVERT;
        assert_eq!(
            decode_guest_color_clear_candidate(&regs[..RB_COLOR_CLEAR]),
            Err(GuestColorClearDecodeError::MissingRegister)
        );
    }
}
