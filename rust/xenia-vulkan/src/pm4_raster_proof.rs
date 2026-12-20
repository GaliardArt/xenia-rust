//! Independent CPU raster oracle for the extremely narrow first-clear
//! Xenos triangle subset. Neither a readback nor caller-supplied PixelSample
//! bytes can choose the expected shader output or triangle coverage.
//! Passing this diagnostic check alone never retires a PM4 command: a real
//! guest RT binding and the synchronized Vulkan submission are still needed.

use crate::guest_color_target::PixelSample;
use crate::guest_draw_preflight::GuestGpuFetchTriangle;
use crate::pm4_raster_state::SupportedRasterSubset;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestRasterProofError {
    UnsupportedRaster,
    InvalidVertexReference,
    InvalidReadback,
    PixelMismatch,
    InsufficientCoverage,
}

fn signed_edge(a: (f32, f32), b: (f32, f32), p: (f32, f32)) -> f32 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}

/// First RT initialization can use a FULL guest overwrite, not a
/// synthetic guest clear. The expected vertices and pixel color come only
/// from the independently evaluated Xenos guest VS/PS. Every readback pixel
/// must agree; this also prevents an unknown old attachment from leaking.
pub fn verify_guest_full_overwrite_readback(
    prepared: &GuestGpuFetchTriangle,
    raster: SupportedRasterSubset,
    mask: u8,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<[u8; 4], GuestRasterProofError> {
    let color = prepared
        .reference_pixel_rgba8
        .ok_or(GuestRasterProofError::UnsupportedRaster)?;
    if width < 3
        || height < 3
        || width > 1024
        || height > 1024
        || mask != 0xf
        || raster.cull_front
        || raster.cull_back
        || raster.front_clockwise
        || raster.x != 0
        || raster.y != 0
        || raster.width != width
        || raster.height != height
        || raster.viewport_x != 0
        || raster.viewport_y != 0
        || raster.viewport_width != width
        || raster.viewport_height != height
    {
        return Err(GuestRasterProofError::UnsupportedRaster);
    }
    if u64::from(width) * u64::from(height) * 4 != pixels.len() as u64 {
        return Err(GuestRasterProofError::InvalidReadback);
    }
    if prepared.expected_position_bytes.len() != 48 {
        return Err(GuestRasterProofError::InvalidVertexReference);
    }
    let mut triangle = [(0.0_f32, 0.0_f32); 3];
    for (i, output) in triangle.iter_mut().enumerate() {
        let base = i * 16;
        let values: Vec<f32> = prepared.expected_position_bytes[base..base + 16]
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().expect("four bytes")))
            .collect();
        let (x, y, z, w) = (values[0], values[1], values[2], values[3]);
        if ![x, y, z, w].iter().all(|v| v.is_finite())
            || w != 1.0
            || z != 0.0
            || !(-8.0..=8.0).contains(&x)
            || !(-8.0..=8.0).contains(&y)
        {
            return Err(GuestRasterProofError::InvalidVertexReference);
        }
        *output = (
            (x + 1.0) * width as f32 * 0.5,
            (y + 1.0) * height as f32 * 0.5,
        );
    }
    let area = signed_edge(triangle[0], triangle[1], triangle[2]);
    if !area.is_finite() || area.abs() < 1.0 {
        return Err(GuestRasterProofError::InsufficientCoverage);
    }
    for i in 0..3 {
        let a = triangle[i];
        let b = triangle[(i + 1) % 3];
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if !length.is_finite() || length <= 0.0 {
            return Err(GuestRasterProofError::InvalidVertexReference);
        }
        for center in [
            (0.5, 0.5),
            (width as f32 - 0.5, 0.5),
            (0.5, height as f32 - 0.5),
            (width as f32 - 0.5, height as f32 - 0.5),
        ] {
            let distance = area.signum() * signed_edge(a, b, center) / length;
            if !distance.is_finite() || distance < 1.5 {
                return Err(GuestRasterProofError::InsufficientCoverage);
            }
        }
    }
    if pixels.chunks_exact(4).any(|rgba| rgba != color) {
        return Err(GuestRasterProofError::PixelMismatch);
    }
    Ok(color)
}

/// Verify all pixels comfortably away from triangle edges, not merely two
/// positions guessed from the GPU result. Edges are excluded to avoid driver
/// top-left rasterization tie-breaking. A foreground AND a background sample
/// must be proven from independent CPU inputs before returning evidence.
pub fn verify_guest_first_triangle_readback(
    prepared: &GuestGpuFetchTriangle,
    raster: SupportedRasterSubset,
    mask: u8,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<[PixelSample; 2], GuestRasterProofError> {
    let color = prepared
        .reference_pixel_rgba8
        .ok_or(GuestRasterProofError::UnsupportedRaster)?;
    let clear = [0, 0, 0, 255];
    if color == clear
        || mask != 0xf
        || raster.cull_front
        || raster.cull_back
        || raster.x != 0
        || raster.y != 0
        || raster.width != width
        || raster.height != height
        || raster.viewport_x != 0
        || raster.viewport_y != 0
        || raster.viewport_width != width
        || raster.viewport_height != height
        || width == 0
        || height == 0
    {
        return Err(GuestRasterProofError::UnsupportedRaster);
    }
    let byte_count = u64::from(width) * u64::from(height) * 4;
    if byte_count != pixels.len() as u64 {
        return Err(GuestRasterProofError::InvalidReadback);
    }
    if prepared.expected_position_bytes.len() != 48 {
        return Err(GuestRasterProofError::InvalidVertexReference);
    }
    let mut vertices = [(0.0_f32, 0.0_f32); 3];
    for (vertex_index, position) in vertices.iter_mut().enumerate() {
        let base = vertex_index * 16;
        let floats: Vec<f32> = prepared.expected_position_bytes[base..base + 16]
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().expect("four bytes")))
            .collect();
        let [x, y, z, w] = [floats[0], floats[1], floats[2], floats[3]];
        // No clipping, depth or perspective interpolation outside this
        // canonical subset. These must be implemented before accepting more.
        if ![x, y, z, w].iter().all(|f| f.is_finite())
            || w != 1.0
            || z != 0.0
            || !(-1.0..=1.0).contains(&x)
            || !(-1.0..=1.0).contains(&y)
        {
            return Err(GuestRasterProofError::InvalidVertexReference);
        }
        *position = (
            (x + 1.0) * width as f32 * 0.5,
            (y + 1.0) * height as f32 * 0.5,
        );
    }
    let area = signed_edge(vertices[0], vertices[1], vertices[2]);
    if !area.is_finite() || area.abs() < 1.0 {
        return Err(GuestRasterProofError::InvalidVertexReference);
    }
    let sign = area.signum();
    let edges = [
        (vertices[0], vertices[1]),
        (vertices[1], vertices[2]),
        (vertices[2], vertices[0]),
    ];
    let mut foreground = None;
    let mut background = None;
    for y in 0..height {
        for x in 0..width {
            let center = (x as f32 + 0.5, y as f32 + 0.5);
            let mut safely_inside = true;
            let mut safely_outside = false;
            for (a, b) in edges {
                let len = (b.0 - a.0).hypot(b.1 - a.1);
                if len <= 0.0 {
                    return Err(GuestRasterProofError::InvalidVertexReference);
                }
                let distance = sign * signed_edge(a, b, center) / len;
                if distance < 1.5 {
                    safely_inside = false;
                }
                if distance < -1.5 {
                    safely_outside = true;
                }
            }
            let expected = if safely_inside {
                color
            } else if safely_outside {
                clear
            } else {
                continue;
            };
            let at = (y as usize * width as usize + x as usize) * 4;
            if pixels[at..at + 4] != expected {
                return Err(GuestRasterProofError::PixelMismatch);
            }
            let sample = PixelSample {
                x,
                y,
                rgba: expected,
            };
            if safely_inside && foreground.is_none() {
                foreground = Some(sample);
            } else if safely_outside && background.is_none() {
                background = Some(sample);
            }
        }
    }
    match (foreground, background) {
        (Some(fg), Some(bg)) => Ok([fg, bg]),
        _ => Err(GuestRasterProofError::InsufficientCoverage),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (GuestGpuFetchTriangle, SupportedRasterSubset, Vec<u8>) {
        let mut positions = Vec::new();
        for vertex in [
            [-0.8_f32, -0.8, 0.0, 1.0],
            [0.8, -0.8, 0.0, 1.0],
            [0.0, 0.8, 0.0, 1.0],
        ] {
            for value in vertex {
                positions.extend_from_slice(&value.to_le_bytes());
            }
        }
        let prepared = GuestGpuFetchTriangle {
            input_bytes: vec![0; 48],
            expected_position_bytes: positions,
            vertex_spirv: Vec::new(),
            pixel_spirv: Vec::new(),
            reference_pixel_rgba8: Some([255, 255, 255, 255]),
        };
        let raster = SupportedRasterSubset {
            x: 0,
            y: 0,
            width: 32,
            height: 32,
            viewport_x: 0,
            viewport_y: 0,
            viewport_width: 32,
            viewport_height: 32,
            flip_y: false,
            cull_front: false,
            cull_back: false,
            front_clockwise: false,
        };
        let mut pixels = vec![0_u8; 32 * 32 * 4];
        for pixel in pixels.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        for y in 0..32_usize {
            for x in 0..32_usize {
                let cx = x as f32 + 0.5;
                let cy = y as f32 + 0.5;
                let v = [(3.2, 3.2), (28.8, 3.2), (16.0, 28.8)];
                let area = signed_edge(v[0], v[1], v[2]).signum();
                let inside = [(0, 1), (1, 2), (2, 0)]
                    .iter()
                    .all(|&(a, b)| area * signed_edge(v[a], v[b], (cx, cy)) >= 0.0);
                if inside {
                    pixels[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4]
                        .copy_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
        (prepared, raster, pixels)
    }

    #[test]
    fn first_full_overwrite_requires_every_guest_pixel_and_full_coverage() {
        let (mut prepared, raster, mut pixels) = fixture();
        prepared.expected_position_bytes.clear();
        for vertex in [
            [-4.0_f32, -4.0, 0.0, 1.0],
            [8.0, -4.0, 0.0, 1.0],
            [-4.0, 8.0, 0.0, 1.0],
        ] {
            for value in vertex {
                prepared
                    .expected_position_bytes
                    .extend_from_slice(&value.to_le_bytes());
            }
        }
        pixels.fill(255);
        assert_eq!(
            verify_guest_full_overwrite_readback(&prepared, raster, 0xf, 32, 32, &pixels),
            Ok([255; 4])
        );
        pixels[4] = 0;
        assert_eq!(
            verify_guest_full_overwrite_readback(&prepared, raster, 0xf, 32, 32, &pixels),
            Err(GuestRasterProofError::PixelMismatch)
        );
        pixels[4] = 255;
        assert_eq!(
            verify_guest_full_overwrite_readback(&prepared, raster, 0, 32, 32, &pixels),
            Err(GuestRasterProofError::UnsupportedRaster)
        );
        prepared.expected_position_bytes[0..4].copy_from_slice(&0.0_f32.to_le_bytes());
        assert_eq!(
            verify_guest_full_overwrite_readback(&prepared, raster, 0xf, 32, 32, &pixels),
            Err(GuestRasterProofError::InsufficientCoverage)
        );
        assert_eq!(
            verify_guest_full_overwrite_readback(&prepared, raster, 0xf, 32, 32, &pixels[..4]),
            Err(GuestRasterProofError::InvalidReadback)
        );
    }

    #[test]
    fn internally_predicted_triangle_proves_foreground_and_background() {
        let (prepared, raster, pixels) = fixture();
        let samples =
            verify_guest_first_triangle_readback(&prepared, raster, 0xf, 32, 32, &pixels).unwrap();
        assert_eq!(samples[0].rgba, [255, 255, 255, 255]);
        assert_eq!(samples[1].rgba, [0, 0, 0, 255]);
        assert_ne!((samples[0].x, samples[0].y), (samples[1].x, samples[1].y));
    }

    #[test]
    fn rejects_forged_pixels_unknown_shader_and_unhandled_raster() {
        let (mut prepared, mut raster, mut pixels) = fixture();
        pixels[(16 * 32 + 16) * 4] = 0;
        assert_eq!(
            verify_guest_first_triangle_readback(&prepared, raster, 0xf, 32, 32, &pixels),
            Err(GuestRasterProofError::PixelMismatch)
        );
        pixels[(16 * 32 + 16) * 4] = 255;
        prepared.reference_pixel_rgba8 = None;
        assert_eq!(
            verify_guest_first_triangle_readback(&prepared, raster, 0xf, 32, 32, &pixels),
            Err(GuestRasterProofError::UnsupportedRaster)
        );
        prepared.reference_pixel_rgba8 = Some([255; 4]);
        raster.cull_back = true;
        assert_eq!(
            verify_guest_first_triangle_readback(&prepared, raster, 0xf, 32, 32, &pixels),
            Err(GuestRasterProofError::UnsupportedRaster)
        );
        raster.cull_back = false;
        assert_eq!(
            verify_guest_first_triangle_readback(&prepared, raster, 0, 32, 32, &pixels),
            Err(GuestRasterProofError::UnsupportedRaster)
        );
        assert_eq!(
            verify_guest_first_triangle_readback(&prepared, raster, 0xf, 32, 32, &pixels[..8]),
            Err(GuestRasterProofError::InvalidReadback)
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RectangleListRasterProofError {
    UnsupportedRaster,
    InvalidReadback,
    InvalidVertexReference,
    PixelMismatch,
    InsufficientCoverage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RectanglePixelCoverage {
    Inside,
    Outside,
    Ambiguous,
}

fn rectangle_edge(a: (f32, f32), b: (f32, f32), p: (f32, f32)) -> f32 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}

fn rectangle_quads(
    prepared: &crate::rectangle_list_preflight::StagedGuestRectangleList,
    raster: SupportedRasterSubset,
    width: u32,
    height: u32,
) -> Result<Vec<[(f32, f32); 4]>, RectangleListRasterProofError> {
    if width == 0
        || height == 0
        || raster.width == 0
        || raster.height == 0
        || raster.x.checked_add(raster.width).is_none_or(|v| v > width)
        || raster
            .y
            .checked_add(raster.height)
            .is_none_or(|v| v > height)
        || raster.viewport_width == 0
        || raster.viewport_height == 0
        || raster
            .viewport_x
            .checked_add(raster.viewport_width)
            .is_none_or(|v| v > width)
        || raster
            .viewport_y
            .checked_add(raster.viewport_height)
            .is_none_or(|v| v > height)
        || raster.cull_front
        || raster.cull_back
        || prepared.strips.is_empty()
    {
        return Err(RectangleListRasterProofError::UnsupportedRaster);
    }
    let mut quads = Vec::with_capacity(prepared.strips.len());
    for strip in &prepared.strips {
        let mut positions = [(0.0_f32, 0.0_f32); 4];
        for (index, vertex) in strip.vertices.iter().enumerate() {
            let [x, y, z, w] =
                vertex.slots[62].ok_or(RectangleListRasterProofError::InvalidVertexReference)?;
            if ![x, y, z, w].iter().all(|v| v.is_finite())
                || z != 0.0
                || w != 1.0
                || !(-8.0..=8.0).contains(&x)
                || !(-8.0..=8.0).contains(&y)
            {
                return Err(RectangleListRasterProofError::InvalidVertexReference);
            }
            let host_y = if raster.flip_y {
                raster.viewport_y as f32 + (1.0 - y) * 0.5 * raster.viewport_height as f32
            } else {
                raster.viewport_y as f32 + (y + 1.0) * 0.5 * raster.viewport_height as f32
            };
            positions[index] = (
                raster.viewport_x as f32 + (x + 1.0) * 0.5 * raster.viewport_width as f32,
                host_y,
            );
        }
        // The expansion contract makes vertex 3 the parallelogram completion
        // of 0, 1 and 2. Validate that invariant before using the convex quad
        // as the coverage oracle; the internal strip diagonal is not an edge.
        let expected_fourth = (
            positions[1].0 - positions[0].0 + positions[2].0,
            positions[1].1 - positions[0].1 + positions[2].1,
        );
        if (positions[3].0 - expected_fourth.0).abs() > 0.0001
            || (positions[3].1 - expected_fourth.1).abs() > 0.0001
        {
            return Err(RectangleListRasterProofError::InvalidVertexReference);
        }
        let quad = [positions[0], positions[1], positions[3], positions[2]];
        let mut area = 0.0;
        for index in 0..4 {
            let a = quad[index];
            let b = quad[(index + 1) % 4];
            if (b.0 - a.0).hypot(b.1 - a.1) <= 0.0001 {
                return Err(RectangleListRasterProofError::InvalidVertexReference);
            }
            area += a.0 * b.1 - a.1 * b.0;
        }
        if !area.is_finite() || area.abs() < 0.0001 {
            return Err(RectangleListRasterProofError::InvalidVertexReference);
        }
        quads.push(quad);
    }
    Ok(quads)
}

fn classify_rectangle_quad(quad: &[(f32, f32); 4], point: (f32, f32)) -> RectanglePixelCoverage {
    let mut area = 0.0;
    for index in 0..4 {
        let a = quad[index];
        let b = quad[(index + 1) % 4];
        area += a.0 * b.1 - a.1 * b.0;
    }
    let sign = area.signum();
    let mut inside = true;
    let mut outside = false;
    for index in 0..4 {
        let a = quad[index];
        let b = quad[(index + 1) % 4];
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if !length.is_finite() || length <= 0.0 {
            return RectanglePixelCoverage::Ambiguous;
        }
        let distance = sign * rectangle_edge(a, b, point) / length;
        if distance < 0.0001 {
            inside = false;
        }
        if distance <= -0.0001 {
            outside = true;
        }
    }
    if inside {
        RectanglePixelCoverage::Inside
    } else if outside {
        RectanglePixelCoverage::Outside
    } else {
        RectanglePixelCoverage::Ambiguous
    }
}

fn classify_rectangle_pixel(
    quads: &[[(f32, f32); 4]],
    point: (f32, f32),
) -> RectanglePixelCoverage {
    let mut uncertain = false;
    for quad in quads {
        match classify_rectangle_quad(quad, point) {
            RectanglePixelCoverage::Inside => return RectanglePixelCoverage::Inside,
            RectanglePixelCoverage::Ambiguous => uncertain = true,
            RectanglePixelCoverage::Outside => {}
        }
    }
    if uncertain {
        RectanglePixelCoverage::Ambiguous
    } else {
        RectanglePixelCoverage::Outside
    }
}

fn interpolated_pixel_color(
    strip: &crate::rectangle_list::RectangleListStrip,
    quad: &[(f32, f32); 4],
    point: (f32, f32),
    passthrough: bool,
) -> Result<[u8; 4], RectangleListRasterProofError> {
    let first =
        strip.vertices[0].slots[0].ok_or(RectangleListRasterProofError::InvalidVertexReference)?;
    let second =
        strip.vertices[1].slots[0].ok_or(RectangleListRasterProofError::InvalidVertexReference)?;
    let third =
        strip.vertices[2].slots[0].ok_or(RectangleListRasterProofError::InvalidVertexReference)?;
    let fourth =
        strip.vertices[3].slots[0].ok_or(RectangleListRasterProofError::InvalidVertexReference)?;
    if !first
        .iter()
        .chain(second.iter())
        .chain(third.iter())
        .chain(fourth.iter())
        .all(|value| value.is_finite())
    {
        return Err(RectangleListRasterProofError::InvalidVertexReference);
    }
    for component in 0..4 {
        let expected = second[component] - first[component] + third[component];
        if (fourth[component] - expected).abs() > 0.0001 {
            return Err(RectangleListRasterProofError::InvalidVertexReference);
        }
    }

    // Affine interpolation is perspective-correct here because the accepted
    // Xenos subset requires z=0,w=1 for every expanded position.
    let origin = quad[0];
    let axis_u = (quad[1].0 - origin.0, quad[1].1 - origin.1);
    let axis_v = (quad[3].0 - origin.0, quad[3].1 - origin.1);
    let relative = (point.0 - origin.0, point.1 - origin.1);
    let determinant = axis_u.0 * axis_v.1 - axis_u.1 * axis_v.0;
    if !determinant.is_finite() || determinant.abs() < 0.0001 {
        return Err(RectangleListRasterProofError::InvalidVertexReference);
    }
    let u = (relative.0 * axis_v.1 - relative.1 * axis_v.0) / determinant;
    let v = (axis_u.0 * relative.1 - axis_u.1 * relative.0) / determinant;
    if !u.is_finite() || !v.is_finite() {
        return Err(RectangleListRasterProofError::InvalidVertexReference);
    }
    let mut output = [0_u8; 4];
    // The XSDK shader doubles RGB and writes alpha 1; the passthrough shader writes all four
    // interpolated lanes unchanged.
    let (scale, lanes) = if passthrough { (1.0, 4) } else { (2.0, 3) };
    for component in 0..lanes {
        let interpolated = first[component]
            + u * (second[component] - first[component])
            + v * (third[component] - first[component]);
        let guest_output = (interpolated * scale).clamp(0.0, 1.0);
        if !guest_output.is_finite() {
            return Err(RectangleListRasterProofError::InvalidVertexReference);
        }
        output[component] = (guest_output * 255.0).round() as u8;
    }
    if !passthrough {
        output[3] = 255;
    }
    Ok(output)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RectanglePixelReference {
    Inside([u8; 4]),
    Outside,
    Ambiguous,
}

fn reference_rectangle_pixel(
    prepared: &crate::rectangle_list_preflight::StagedGuestRectangleList,
    quads: &[[(f32, f32); 4]],
    point: (f32, f32),
) -> Result<RectanglePixelReference, RectangleListRasterProofError> {
    if let Some(color) = prepared.reference_pixel_rgba8 {
        return Ok(match classify_rectangle_pixel(quads, point) {
            RectanglePixelCoverage::Inside => RectanglePixelReference::Inside(color),
            RectanglePixelCoverage::Outside => RectanglePixelReference::Outside,
            RectanglePixelCoverage::Ambiguous => RectanglePixelReference::Ambiguous,
        });
    }
    if !(prepared.reference_interpolator0_double || prepared.reference_interpolator0_passthrough)
        || prepared.strips.len() != quads.len()
    {
        return Err(RectangleListRasterProofError::UnsupportedRaster);
    }
    let mut result = None;
    let mut uncertain = false;
    for (strip, quad) in prepared.strips.iter().zip(quads) {
        match classify_rectangle_quad(quad, point) {
            RectanglePixelCoverage::Inside => {
                result = Some(interpolated_pixel_color(
                    strip,
                    quad,
                    point,
                    prepared.reference_interpolator0_passthrough,
                )?);
                // Later strips overwrite earlier ones, including any
                // uncertain edge pixels from an earlier strip.
                uncertain = false;
            }
            RectanglePixelCoverage::Ambiguous => uncertain = true,
            RectanglePixelCoverage::Outside => {}
        }
    }
    if uncertain {
        Ok(RectanglePixelReference::Ambiguous)
    } else if let Some(color) = result {
        Ok(RectanglePixelReference::Inside(color))
    } else {
        Ok(RectanglePixelReference::Outside)
    }
}

fn readback_matches_reference(actual: &[u8], expected: [u8; 4]) -> bool {
    actual.len() == 4
        && actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| actual.abs_diff(expected) <= 1)
}

/// Prove that a first RECTANGLE_LIST draw covers every pixel center and that
/// every Vulkan pixel matches the independently evaluated flat guest PS.
pub fn verify_guest_rectangle_list_full_overwrite_readback(
    prepared: &crate::rectangle_list_preflight::StagedGuestRectangleList,
    raster: SupportedRasterSubset,
    mask: u8,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<[u8; 4], RectangleListRasterProofError> {
    if mask != 0xf
        || raster.x != 0
        || raster.y != 0
        || raster.width != width
        || raster.height != height
        || raster.viewport_x != 0
        || raster.viewport_y != 0
        || raster.viewport_width != width
        || raster.viewport_height != height
        || u64::from(width) * u64::from(height) * 4 != pixels.len() as u64
        || (prepared.reference_pixel_rgba8.is_none()
            && !prepared.reference_interpolator0_double
            && !prepared.reference_interpolator0_passthrough)
    {
        return Err(RectangleListRasterProofError::UnsupportedRaster);
    }
    let quads = rectangle_quads(prepared, raster, width, height)?;
    let mut uniform_color = None;
    for y in 0..height {
        for x in 0..width {
            let expected = match reference_rectangle_pixel(
                prepared,
                &quads,
                (x as f32 + 0.5, y as f32 + 0.5),
            )? {
                RectanglePixelReference::Inside(color) => color,
                RectanglePixelReference::Outside | RectanglePixelReference::Ambiguous => {
                    return Err(RectangleListRasterProofError::InsufficientCoverage);
                }
            };
            if uniform_color.is_some_and(|color| color != expected) {
                return Err(RectangleListRasterProofError::InsufficientCoverage);
            }
            uniform_color.get_or_insert(expected);
            let at = (y as usize * width as usize + x as usize) * 4;
            if !readback_matches_reference(&pixels[at..at + 4], expected) {
                return Err(RectangleListRasterProofError::PixelMismatch);
            }
        }
    }
    uniform_color.ok_or(RectangleListRasterProofError::InsufficientCoverage)
}

/// Prove a RECTANGLE_LIST draw onto a target that held `sentinel` everywhere beforehand (a color
/// the draw could not otherwise be expected to produce): every pixel whose center the rectangles
/// cover must show the guest pixel shader's output, every other pixel must still show the
/// sentinel, and no center may sit on an edge. Returns, per pixel in row-major order, whether the
/// draw wrote it. The covered set is derived from geometry, never from the readback.
pub fn verify_guest_rectangle_list_partial_readback(
    prepared: &crate::rectangle_list_preflight::StagedGuestRectangleList,
    raster: SupportedRasterSubset,
    mask: u8,
    width: u32,
    height: u32,
    sentinel: [u8; 4],
    pixels: &[u8],
) -> Result<Vec<bool>, RectangleListRasterProofError> {
    if mask != 0xf
        || raster.x != 0
        || raster.y != 0
        || raster.width != width
        || raster.height != height
        || u64::from(width) * u64::from(height) * 4 != pixels.len() as u64
        || (prepared.reference_pixel_rgba8.is_none()
            && !prepared.reference_interpolator0_double
            && !prepared.reference_interpolator0_passthrough)
    {
        return Err(RectangleListRasterProofError::UnsupportedRaster);
    }
    let quads = rectangle_quads(prepared, raster, width, height)?;
    let mut covered = vec![false; width as usize * height as usize];
    let mut inside = 0_u64;
    for y in 0..height {
        for x in 0..width {
            let index = y as usize * width as usize + x as usize;
            let actual = &pixels[index * 4..index * 4 + 4];
            match reference_rectangle_pixel(prepared, &quads, (x as f32 + 0.5, y as f32 + 0.5))? {
                RectanglePixelReference::Inside(color) => {
                    if !readback_matches_reference(actual, color) {
                        return Err(RectangleListRasterProofError::PixelMismatch);
                    }
                    covered[index] = true;
                    inside += 1;
                }
                RectanglePixelReference::Outside => {
                    if !readback_matches_reference(actual, sentinel) {
                        return Err(RectangleListRasterProofError::PixelMismatch);
                    }
                }
                RectanglePixelReference::Ambiguous => {
                    return Err(RectangleListRasterProofError::InsufficientCoverage);
                }
            }
        }
    }
    if inside == 0 {
        return Err(RectangleListRasterProofError::InsufficientCoverage);
    }
    Ok(covered)
}

/// Prove a subsequent draw against authenticated EDRAM. All pixel centers
/// must be unambiguous under the conservative edge margin; unchanged pixels
/// must match the prior EDRAM snapshot and covered pixels the guest PS output.
pub fn verify_guest_rectangle_list_update_readback(
    prepared: &crate::rectangle_list_preflight::StagedGuestRectangleList,
    raster: SupportedRasterSubset,
    mask: u8,
    width: u32,
    height: u32,
    previous: &[u8],
    pixels: &[u8],
) -> Result<[PixelSample; 2], RectangleListRasterProofError> {
    let byte_count = u64::from(width) * u64::from(height) * 4;
    if mask != 0xf
        || byte_count != previous.len() as u64
        || byte_count != pixels.len() as u64
        || (prepared.reference_pixel_rgba8.is_none()
            && !prepared.reference_interpolator0_double
            && !prepared.reference_interpolator0_passthrough)
    {
        return Err(RectangleListRasterProofError::InvalidReadback);
    }
    let quads = rectangle_quads(prepared, raster, width, height)?;
    let mut foreground = None;
    let mut background = None;
    let mut any_inside: Option<PixelSample> = None;
    let mut second_inside: Option<PixelSample> = None;
    for y in 0..height {
        for x in 0..width {
            let in_scissor = x >= raster.x
                && x < raster.x + raster.width
                && y >= raster.y
                && y < raster.y + raster.height;
            let coverage = if in_scissor {
                reference_rectangle_pixel(prepared, &quads, (x as f32 + 0.5, y as f32 + 0.5))?
            } else {
                RectanglePixelReference::Outside
            };
            let at = (y as usize * width as usize + x as usize) * 4;
            let old: [u8; 4] = previous[at..at + 4].try_into().expect("RGBA8 pixel");
            let expected = match coverage {
                RectanglePixelReference::Inside(color) => color,
                RectanglePixelReference::Outside => old,
                RectanglePixelReference::Ambiguous => {
                    return Err(RectangleListRasterProofError::InsufficientCoverage);
                }
            };
            let actual = &pixels[at..at + 4];
            if !readback_matches_reference(actual, expected) {
                return Err(RectangleListRasterProofError::PixelMismatch);
            }
            let sample = PixelSample {
                x,
                y,
                rgba: actual.try_into().expect("RGBA8 pixel"),
            };
            if matches!(coverage, RectanglePixelReference::Inside(_)) && sample.rgba != old {
                foreground.get_or_insert(sample);
            } else if coverage == RectanglePixelReference::Outside {
                background.get_or_insert(sample);
            }
            if matches!(coverage, RectanglePixelReference::Inside(_)) {
                if any_inside.is_none() {
                    any_inside = Some(sample);
                } else if second_inside.is_none() {
                    second_inside = Some(sample);
                }
            }
        }
    }
    if crate::gpu_draw_bridge::lenient_approximations() {
        // Lenient launcher: a draw that covers the whole target, or repaints the colour already
        // there (a full-screen clear over a clear), has no distinguishable foreground and
        // background. Every pixel was still checked against the reference above; the two samples
        // only feed the report, so two covered pixels at different positions serve (identical colors are accepted only in lenient mode).
        if let (Some(first), Some(second)) = (any_inside, second_inside) {
            return Ok([foreground.unwrap_or(first), background.unwrap_or(second)]);
        }
    }
    let foreground = foreground.ok_or(RectangleListRasterProofError::InsufficientCoverage)?;
    let background = background.ok_or(RectangleListRasterProofError::InsufficientCoverage)?;
    if foreground.rgba == background.rgba {
        return Err(RectangleListRasterProofError::InsufficientCoverage);
    }
    Ok([foreground, background])
}

#[cfg(test)]
mod rectangle_list_tests {
    use super::*;
    use crate::rectangle_list::RectangleListStrip;
    use crate::rectangle_list_preflight::StagedGuestRectangleList;
    use crate::shader_exports::VertexExportFile;

    fn prepared(rectangles: &[[f32; 4]]) -> StagedGuestRectangleList {
        let strips = rectangles
            .iter()
            .map(|bounds| {
                let [left, top, right, bottom] = *bounds;
                let positions = [
                    [left, top, 0.0, 1.0],
                    [right, top, 0.0, 1.0],
                    [left, bottom, 0.0, 1.0],
                    [right, bottom, 0.0, 1.0],
                ];
                let vertices = std::array::from_fn(|i| {
                    let mut exports = VertexExportFile::default();
                    exports.slots[62] = Some(positions[i]);
                    exports.slots[0] = Some([1.0, 0.0, 0.0, 1.0]);
                    exports
                });
                RectangleListStrip {
                    guest_vertex_order: [0, 1, 2],
                    vertices,
                }
            })
            .collect::<Vec<_>>();
        let expanded_exports = strips
            .iter()
            .flat_map(|s| s.vertices.iter().cloned())
            .collect();
        let position_bytes = strips
            .iter()
            .flat_map(|s| s.vertices.iter())
            .flat_map(|v| v.slots[62].unwrap())
            .flat_map(f32::to_le_bytes)
            .collect();
        StagedGuestRectangleList {
            strips,
            expanded_exports,
            position_bytes,
            pixel_spirv: Vec::new(),
            reference_pixel_rgba8: Some([200, 40, 20, 255]),
            reference_interpolator0_double: false,
            reference_interpolator0_passthrough: false,
        }
    }

    fn raster() -> SupportedRasterSubset {
        SupportedRasterSubset {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
            viewport_x: 0,
            viewport_y: 0,
            viewport_width: 8,
            viewport_height: 8,
            flip_y: false,
            cull_front: false,
            cull_back: false,
            front_clockwise: false,
        }
    }

    #[test]
    fn interpolator_pixel_reference_proves_flat_bootstrap_and_rgb_gradient() {
        let mut flat = prepared(&[[-1.0, -1.0, 1.0, 1.0]]);
        flat.reference_pixel_rgba8 = None;
        flat.reference_interpolator0_double = true;
        let pixels = [255, 0, 0, 255].repeat(64);
        assert_eq!(
            verify_guest_rectangle_list_full_overwrite_readback(
                &flat,
                raster(),
                0xf,
                8,
                8,
                &pixels,
            ),
            Ok([255, 0, 0, 255])
        );

        let mut gradient = prepared(&[[-1.0, -1.0, 1.0, 1.0]]);
        gradient.reference_pixel_rgba8 = None;
        gradient.reference_interpolator0_double = true;
        let colors = [
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0, 1.0],
        ];
        for (vertex, color) in gradient.strips[0].vertices.iter_mut().zip(colors) {
            vertex.slots[0] = Some(color);
        }
        let quads = rectangle_quads(&gradient, raster(), 8, 8).unwrap();
        assert_eq!(
            reference_rectangle_pixel(&gradient, &quads, (4.5, 4.5)).unwrap(),
            RectanglePixelReference::Inside([0, 255, 255, 255])
        );
    }

    #[test]
    fn a_partial_rectangle_is_proven_pixel_by_pixel_against_the_sentinel() {
        // A band covering rows 6 and 7 of an 8x8 target (clip y from 0.5 to 1.0).
        let band = prepared(&[[-1.0, 0.5, 1.0, 1.0]]);
        let sentinel = [32, 64, 96, 128];
        let paint = [200, 40, 20, 255];
        let mut pixels = Vec::new();
        for y in 0..8 {
            for _ in 0..8 {
                pixels.extend_from_slice(if y >= 6 { &paint } else { &sentinel });
            }
        }
        let covered = verify_guest_rectangle_list_partial_readback(
            &band,
            raster(),
            0xf,
            8,
            8,
            sentinel,
            &pixels,
        )
        .unwrap();
        assert_eq!(covered.iter().filter(|c| **c).count(), 16);
        assert!(covered[6 * 8..].iter().all(|c| *c));
        assert!(covered[..6 * 8].iter().all(|c| !*c));
        // A covered pixel that kept the sentinel, or an uncovered one that changed, is a mismatch.
        let mut stale = pixels.clone();
        stale[(7 * 8 + 3) * 4..(7 * 8 + 3) * 4 + 4].copy_from_slice(&sentinel);
        let mut stray = pixels.clone();
        stray[4..8].copy_from_slice(&paint);
        for bad in [stale, stray] {
            assert_eq!(
                verify_guest_rectangle_list_partial_readback(
                    &band,
                    raster(),
                    0xf,
                    8,
                    8,
                    sentinel,
                    &bad,
                ),
                Err(RectangleListRasterProofError::PixelMismatch)
            );
        }
        // A rectangle that reaches no pixel center proves nothing.
        let empty = prepared(&[[-1.0, -1.0, -0.99, -0.99]]); // 0.04 px: no pixel center
        let untouched = sentinel.repeat(64);
        assert_eq!(
            verify_guest_rectangle_list_partial_readback(
                &empty,
                raster(),
                0xf,
                8,
                8,
                sentinel,
                &untouched,
            ),
            Err(RectangleListRasterProofError::InsufficientCoverage)
        );
    }

    #[test]
    fn full_overwrite_requires_union_of_rectangles_to_cover_every_pixel() {
        let full = prepared(&[[-1.0, -1.0, 0.0, 1.0], [0.0, -1.0, 1.0, 1.0]]);
        let pixels = [200, 40, 20, 255].repeat(64);
        assert_eq!(
            verify_guest_rectangle_list_full_overwrite_readback(
                &full,
                raster(),
                0xf,
                8,
                8,
                &pixels
            ),
            Ok([200, 40, 20, 255])
        );
        let gap = prepared(&[[-1.0, -1.0, -0.5, 1.0], [0.5, -1.0, 1.0, 1.0]]);
        assert_eq!(
            verify_guest_rectangle_list_full_overwrite_readback(&gap, raster(), 0xf, 8, 8, &pixels),
            Err(RectangleListRasterProofError::InsufficientCoverage)
        );
    }

    #[test]
    fn update_proof_checks_foreground_background_and_rejects_forgery() {
        let rect = prepared(&[[-0.5, -0.5, 0.5, 0.5]]);
        let previous = [0, 0, 0, 255].repeat(64);
        let mut pixels = previous.clone();
        for y in 2..6 {
            for x in 2..6 {
                let at = (y * 8 + x) * 4;
                pixels[at..at + 4].copy_from_slice(&[200, 40, 20, 255]);
            }
        }
        let proof = verify_guest_rectangle_list_update_readback(
            &rect,
            raster(),
            0xf,
            8,
            8,
            &previous,
            &pixels,
        )
        .unwrap();
        assert_eq!(proof[0].rgba, [200, 40, 20, 255]);
        assert_eq!(proof[1].rgba, [0, 0, 0, 255]);
        assert_eq!(
            verify_guest_rectangle_list_update_readback(
                &rect,
                raster(),
                0x7,
                8,
                8,
                &previous,
                &pixels,
            ),
            Err(RectangleListRasterProofError::InvalidReadback)
        );
        let mut forged = pixels.clone();
        forged[0] = 99;
        assert_eq!(
            verify_guest_rectangle_list_update_readback(
                &rect,
                raster(),
                0xf,
                8,
                8,
                &previous,
                &forged,
            ),
            Err(RectangleListRasterProofError::PixelMismatch)
        );
    }
}
