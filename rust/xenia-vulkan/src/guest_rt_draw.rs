//! M3.6.3: the authentic triangle drawn through persistent EDRAM.
//!
//! The render target comes from the typed snapshot's guest registers (extent,
//! EDRAM base/pitch/tiles, viewport, scissor, write mask). EDRAM is the owner of
//! the pixels: every draw LOADs the target's samples from EDRAM into the host
//! attachment, draws with the guest viewport, verifies the readback against an
//! independent CPU reference, and only then STOREs the samples back into EDRAM
//! at their guest tile addresses. The host attachment is a cache, never state.
//!
//! No guest memory is written here (that is the resolve, 3.6.5/3.6.6), and no
//! RPTR or fence is touched.

use crate::VulkanBackend;
use crate::edram_persistence::{PersistentEdramError, PersistentEdramRgba8};
use crate::edram_tiled::{EdramColorError, EdramColorTarget, validate_edram_target_extent};
use crate::guest_color_target::PixelSample;
use crate::guest_draw_snapshot::GuestDrawSnapshot;
use crate::guest_translated_draw::{TranslatedDraw, TranslationFailure};
use crate::pm4_raster_state::{
    PA_CL_VPORT_XOFFSET, PA_CL_VPORT_XSCALE, PA_CL_VPORT_YOFFSET, PA_CL_VPORT_YSCALE,
    RasterStateError, SupportedRasterSubset, decode_rt0_color_write_mask,
    decode_supported_raster_subset,
};

/// Barycentric distance from an edge inside which a sample is not checked.
const EDGE_MARGIN: f32 = 0.02;
const CHANNEL_TOLERANCE: u8 = 3;
/// EDRAM that the guest never wrote reads as zero. The real power-on content is
/// undefined; this is a modelling choice, recorded in every report.
const UNINITIALIZED_EDRAM_RGBA: [u8; 4] = [0, 0, 0, 0];

/// The render target and raster state the snapshot's registers describe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuestRtState {
    pub width: u32,
    pub height: u32,
    pub target: EdramColorTarget,
    pub raster: SupportedRasterSubset,
    /// Xenos viewport transform `screen = clip * scale + offset` (x, y).
    pub scale: (f32, f32),
    pub offset: (f32, f32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum RtDrawError {
    Raster(RasterStateError),
    UnsupportedColorMask(u8),
    Edram(EdramColorError),
    Translation(TranslationFailure),
    Vulkan(String),
    /// Some, but not all, of the target's EDRAM samples were written by the
    /// guest: ownership is ambiguous, so nothing is loaded or drawn.
    PartiallyInitialized {
        present: u64,
        total: u64,
    },
    NotEnoughSamples {
        inside: u32,
        outside: u32,
    },
    VerificationFailed {
        x: u32,
        y: u32,
        expected: [u8; 4],
        actual: [u8; 4],
    },
    Store(PersistentEdramError),
    MissingVertexData,
}

/// Evidence of one draw through EDRAM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RtDrawReport {
    pub device: String,
    pub extent: (u32, u32),
    pub edram_base_tile: u32,
    pub edram_pitch_tiles: u32,
    /// The target's samples came from guest-written EDRAM (`true`) or from the
    /// zero model of never-written EDRAM (`false`).
    pub loaded_from_guest_edram: bool,
    pub generation: u64,
    pub inside_checked: u32,
    pub outside_checked: u32,
    pub max_channel_error: u8,
}

pub fn decode_guest_rt_state(snapshot: &GuestDrawSnapshot) -> Result<GuestRtState, RtDrawError> {
    let registers = snapshot.full_registers();
    let (width, height) = (snapshot.evidence.width, snapshot.evidence.height);
    let raster =
        decode_supported_raster_subset(&registers, width, height).map_err(RtDrawError::Raster)?;
    let mask = decode_rt0_color_write_mask(&registers).map_err(RtDrawError::Raster)?;
    if mask != 0xF {
        return Err(RtDrawError::UnsupportedColorMask(mask));
    }
    let target =
        validate_edram_target_extent(&registers, width, height).map_err(RtDrawError::Edram)?;
    let float = |register: usize| f32::from_bits(registers[register]);
    Ok(GuestRtState {
        width,
        height,
        target,
        raster,
        scale: (float(PA_CL_VPORT_XSCALE), float(PA_CL_VPORT_YSCALE)),
        offset: (float(PA_CL_VPORT_XOFFSET), float(PA_CL_VPORT_YOFFSET)),
    })
}

impl GuestDrawSnapshot {
    /// Translation matching the snapshot's guest viewport (Y flip included).
    pub fn translate_for_render_target(
        &self,
        state: &GuestRtState,
    ) -> Result<TranslatedDraw, RtDrawError> {
        self.translate_with(state.raster.flip_y)
            .map_err(RtDrawError::Translation)
    }
}

struct Reference {
    /// Screen-space vertices from the guest viewport transform.
    screen: [(f32, f32); 3],
    colors: [[f32; 3]; 3],
}

/// Independent reference: five dwords per vertex in the guest's vertex buffer
/// (position x y, color r g b), clip space to screen with the guest's own
/// viewport registers. Uses neither the translator nor Vulkan.
fn reference_triangle(
    snapshot: &GuestDrawSnapshot,
    state: &GuestRtState,
) -> Result<Reference, RtDrawError> {
    let base = snapshot
        .evidence
        .vertex_buffers
        .first()
        .map(|buffer| buffer.address)
        .ok_or(RtDrawError::MissingVertexData)?;
    let word = |index: u32| {
        snapshot
            .memory
            .get(&(base + index * 4))
            .map(|bits| f32::from_bits(*bits))
            .ok_or(RtDrawError::MissingVertexData)
    };
    let mut screen = [(0.0, 0.0); 3];
    let mut colors = [[0.0; 3]; 3];
    for vertex in 0..3_u32 {
        let (x, y) = (word(vertex * 5)?, word(vertex * 5 + 1)?);
        screen[vertex as usize] = (
            x * state.scale.0 + state.offset.0,
            y * state.scale.1 + state.offset.1,
        );
        for channel in 0..3_u32 {
            colors[vertex as usize][channel as usize] = word(vertex * 5 + 2 + channel)?;
        }
    }
    Ok(Reference { screen, colors })
}

/// LOAD the target from EDRAM, draw the translated triangle with the guest
/// raster state, verify, STORE. EDRAM is unchanged unless every step succeeds.
pub fn draw_triangle_through_edram(
    backend: &mut VulkanBackend,
    edram: &mut PersistentEdramRgba8,
    snapshot: &GuestDrawSnapshot,
    translated: &TranslatedDraw,
) -> Result<RtDrawReport, RtDrawError> {
    let state = decode_guest_rt_state(snapshot)?;
    let reference = reference_triangle(snapshot, &state)?;
    let (width, height) = (state.width, state.height);

    // LOAD: EDRAM -> host attachment.
    let (present, total) = edram
        .coverage(state.target, width, height)
        .map_err(RtDrawError::Store)?;
    let loaded_from_guest_edram = present == total;
    let previous = if present == 0 {
        UNINITIALIZED_EDRAM_RGBA.repeat((width * height) as usize)
    } else if present == total {
        edram
            .read_visible_rgba8(state.target, width, height)
            .map_err(RtDrawError::Store)?
    } else {
        return Err(RtDrawError::PartiallyInitialized { present, total });
    };
    let vulkan = |error: &dyn std::fmt::Debug| RtDrawError::Vulkan(format!("{error:?}"));
    if backend.offscreen_target_extent() != Some((width, height)) {
        backend
            .create_offscreen_target(width, height)
            .map_err(|error| vulkan(&error))?;
    }
    backend
        .upload_offscreen_rgba8(&previous)
        .map_err(|error| vulkan(&error))?;
    backend
        .draw_translated_guest_triangle_diagnostic(
            &translated.vertex.spirv,
            &translated.pixel.spirv,
            &translated.stream,
            translated.stride_bytes,
            true,
            Some(state.raster),
        )
        .map_err(|error| vulkan(&error))?;
    let readback = backend
        .read_offscreen_rgba8()
        .map_err(|error| vulkan(&error))?;

    // Verify against the independent reference before anything is stored.
    let p = reference.screen;
    let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
    let mut inside_proof: Option<PixelSample> = None;
    let mut outside_proof: Option<PixelSample> = None;
    let (mut inside, mut outside, mut max_error) = (0_u32, 0_u32, 0_u8);
    for y in 0..height {
        for x in 0..width {
            let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
            let w1 = ((sx - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (sy - p[0].1)) / area;
            let w2 = ((p[1].0 - p[0].0) * (sy - p[0].1) - (sx - p[0].0) * (p[1].1 - p[0].1)) / area;
            let weights = [1.0 - w1 - w2, w1, w2];
            let at = ((y * width + x) * 4) as usize;
            let actual: [u8; 4] = readback[at..at + 4].try_into().expect("RGBA pixel");
            if weights.iter().all(|w| *w > EDGE_MARGIN) {
                let mut expected = [0_u8, 0, 0, 255];
                for (channel, slot) in expected.iter_mut().take(3).enumerate() {
                    let value: f32 = weights
                        .iter()
                        .zip(&reference.colors)
                        .map(|(w, color)| w * color[channel])
                        .sum();
                    *slot = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
                let error = (0..4)
                    .map(|c| expected[c].abs_diff(actual[c]))
                    .max()
                    .unwrap_or(0);
                if error > CHANNEL_TOLERANCE {
                    return Err(RtDrawError::VerificationFailed {
                        x,
                        y,
                        expected,
                        actual,
                    });
                }
                max_error = max_error.max(error);
                inside += 1;
                inside_proof.get_or_insert(PixelSample { x, y, rgba: actual });
            } else if weights.iter().any(|w| *w < -EDGE_MARGIN) {
                // Not covered: the previous EDRAM content must be untouched.
                let expected: [u8; 4] = previous[at..at + 4].try_into().expect("RGBA pixel");
                if actual != expected {
                    return Err(RtDrawError::VerificationFailed {
                        x,
                        y,
                        expected,
                        actual,
                    });
                }
                outside += 1;
                outside_proof.get_or_insert(PixelSample { x, y, rgba: actual });
            }
        }
    }
    let (Some(inside_proof), Some(outside_proof)) = (inside_proof, outside_proof) else {
        return Err(RtDrawError::NotEnoughSamples { inside, outside });
    };
    if inside < 100 || outside < 100 {
        return Err(RtDrawError::NotEnoughSamples { inside, outside });
    }

    // STORE: host attachment -> EDRAM at the guest tile addresses (atomic).
    let generation = edram
        .store_verified(
            state.target,
            width,
            height,
            &readback,
            [inside_proof, outside_proof],
        )
        .map_err(RtDrawError::Store)?;
    Ok(RtDrawReport {
        device: backend.device_info().name.clone(),
        extent: (width, height),
        edram_base_tile: state.target.base_tile,
        edram_pitch_tiles: state.target.pitch_tiles,
        loaded_from_guest_edram,
        generation,
        inside_checked: inside,
        outside_checked: outside,
        max_channel_error: max_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest_draw_snapshot::tests::authentic_snapshot;

    fn device() -> Option<VulkanBackend> {
        VulkanBackend::new().ok()
    }

    fn translated(snapshot: &GuestDrawSnapshot) -> (GuestRtState, TranslatedDraw) {
        let state = decode_guest_rt_state(snapshot).unwrap();
        let draw = snapshot.translate_for_render_target(&state).unwrap();
        (state, draw)
    }

    #[test]
    fn render_target_state_comes_from_the_snapshot_registers() {
        let snapshot = authentic_snapshot(&[]);
        let (state, _) = translated(&snapshot);
        assert_eq!((state.width, state.height), (1280, 720));
        assert_eq!(state.target.base_tile, 720);
        assert_eq!(state.target.pitch_tiles, 16);
        assert_eq!(state.scale, (640.0, -360.0));
        assert_eq!(state.offset, (640.0, 360.0));
        assert!(state.raster.flip_y);
        assert_eq!(
            (state.raster.viewport_width, state.raster.viewport_height),
            (1280, 720)
        );
    }

    #[test]
    fn unsupported_guest_render_state_is_rejected_before_any_gpu_work() {
        // Face culling enabled (PA_SU_SC_MODE_CNTL bit 0) is outside the subset.
        let mut snapshot = authentic_snapshot(&[]);
        snapshot.registers.insert(0x2205, (1 << 16) | 1);
        assert!(matches!(
            decode_guest_rt_state(&snapshot),
            Err(RtDrawError::Raster(_))
        ));
        // A narrower color write mask is not modelled.
        let mut masked = authentic_snapshot(&[]);
        masked.registers.insert(0x2104, 0x7);
        assert!(matches!(
            decode_guest_rt_state(&masked),
            Err(RtDrawError::UnsupportedColorMask(_)) | Err(RtDrawError::Raster(_))
        ));
    }

    #[test]
    fn first_draw_loads_zero_edram_draws_with_the_guest_viewport_and_stores_tiles() {
        let Some(mut backend) = device() else { return };
        let snapshot = authentic_snapshot(&[]);
        let (state, draw) = translated(&snapshot);
        let mut edram = PersistentEdramRgba8::default();
        let report = draw_triangle_through_edram(&mut backend, &mut edram, &snapshot, &draw)
            .expect("authentic triangle through EDRAM");
        println!("EDRAM draw report: {report:?}");
        assert!(!report.loaded_from_guest_edram);
        assert_eq!(report.generation, 1);
        assert!(report.inside_checked > 100_000, "{report:?}");
        assert!(report.outside_checked > 100_000, "{report:?}");
        assert!(report.max_channel_error <= CHANNEL_TOLERANCE);

        // Independent tile addressing: EDRAM tile = base + (y/16)*pitch + x/80,
        // row-major 80x16 samples of 4 bytes, 5120 bytes per tile.
        let tile_offset = |x: u32, y: u32| {
            let tile = 720 + (y / 16) * 16 + x / 80;
            tile * 5120 + ((y % 16) * 80 + x % 80) * 4
        };
        let reference = reference_triangle(&snapshot, &state).unwrap();
        // The triangle's centroid is inside; the corner (0,0) is outside.
        let centroid = (
            (reference.screen[0].0 + reference.screen[1].0 + reference.screen[2].0) / 3.0,
            (reference.screen[0].1 + reference.screen[1].1 + reference.screen[2].1) / 3.0,
        );
        let (cx, cy) = (centroid.0 as u32, centroid.1 as u32);
        let centroid_sample = edram.sample_at_offset(tile_offset(cx, cy)).unwrap();
        assert_eq!(centroid_sample[3], 255);
        assert!(
            centroid_sample[..3].iter().all(|c| *c > 60),
            "{centroid_sample:?}"
        );
        assert_eq!(
            edram.sample_at_offset(tile_offset(0, 0)),
            Some([0, 0, 0, 0])
        );
        // The stored range is exactly tiles [720, 1440).
        assert!(edram.sample_at_offset(719 * 5120 + 4).is_none());
        assert!(
            edram
                .sample_at_offset(1440 * 5120 % (2048 * 5120))
                .is_none()
        );
        assert!(edram.sample_at_offset(1439 * 5120 + 5116).is_some());
    }

    #[test]
    fn second_draw_preserves_edram_through_load_and_store() {
        let Some(mut backend) = device() else { return };
        let first = authentic_snapshot(&[]);
        let (_, first_draw) = translated(&first);
        let mut edram = PersistentEdramRgba8::default();
        draw_triangle_through_edram(&mut backend, &mut edram, &first, &first_draw).unwrap();

        // Second draw: the same triangle mirrored to the other side, different
        // pixels. Its guest vertex words are rewritten before translation.
        let mut second = authentic_snapshot(&[]);
        let base = second.evidence.vertex_buffers[0].address;
        for vertex in 0..3_u32 {
            let at = base + vertex * 5 * 4;
            let x = f32::from_bits(second.memory[&at]);
            second.memory.insert(at, (-x * 0.5).to_bits());
            let y = f32::from_bits(second.memory[&(at + 4)]);
            second.memory.insert(at + 4, (-y).to_bits());
        }
        let (state, second_draw) = translated(&second);
        let before = edram.read_visible_rgba8(state.target, 1280, 720).unwrap();
        let report =
            draw_triangle_through_edram(&mut backend, &mut edram, &second, &second_draw).unwrap();
        assert!(report.loaded_from_guest_edram);
        assert_eq!(report.generation, 2);
        let after = edram.read_visible_rgba8(state.target, 1280, 720).unwrap();
        // Pixels the second triangle does not cover are exactly the first draw's.
        let reference = reference_triangle(&second, &state).unwrap();
        let area = (reference.screen[1].0 - reference.screen[0].0)
            * (reference.screen[2].1 - reference.screen[0].1)
            - (reference.screen[2].0 - reference.screen[0].0)
                * (reference.screen[1].1 - reference.screen[0].1);
        let (mut preserved, mut changed) = (0_u32, 0_u32);
        for y in 0..720_u32 {
            for x in 0..1280_u32 {
                let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
                let p = reference.screen;
                let w1 =
                    ((sx - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (sy - p[0].1)) / area;
                let w2 =
                    ((p[1].0 - p[0].0) * (sy - p[0].1) - (sx - p[0].0) * (p[1].1 - p[0].1)) / area;
                let weights = [1.0 - w1 - w2, w1, w2];
                let at = ((y * 1280 + x) * 4) as usize;
                if weights.iter().any(|w| *w < -0.05) {
                    assert_eq!(after[at..at + 4], before[at..at + 4], "pixel {x},{y}");
                    preserved += 1;
                } else if weights.iter().all(|w| *w > 0.05) {
                    changed += 1;
                }
            }
        }
        assert!(
            preserved > 100_000 && changed > 10_000,
            "{preserved} {changed}"
        );
        assert_ne!(after, before);
    }

    #[test]
    fn a_wrong_render_is_not_stored_and_edram_is_unchanged() {
        let Some(mut backend) = device() else { return };
        let snapshot = authentic_snapshot(&[]);
        let (_, mut draw) = translated(&snapshot);
        // Swap two vertices' colors in the host stream only.
        let stride = draw.stride_bytes;
        let first: Vec<u8> = draw.stream[0..16].to_vec();
        let second: Vec<u8> = draw.stream[stride..stride + 16].to_vec();
        draw.stream[0..16].copy_from_slice(&second);
        draw.stream[stride..stride + 16].copy_from_slice(&first);
        let mut edram = PersistentEdramRgba8::default();
        assert!(matches!(
            draw_triangle_through_edram(&mut backend, &mut edram, &snapshot, &draw),
            Err(RtDrawError::VerificationFailed { .. })
        ));
        assert_eq!(edram.generation(), 0);
        assert_eq!(edram.sample_at_offset(720 * 5120), None);
    }

    #[test]
    fn partially_written_edram_is_not_loaded() {
        let Some(mut backend) = device() else { return };
        let snapshot = authentic_snapshot(&[]);
        let (state, draw) = translated(&snapshot);
        let mut edram = PersistentEdramRgba8::default();
        draw_triangle_through_edram(&mut backend, &mut edram, &snapshot, &draw).unwrap();
        // A target shifted by one tile row overlaps the stored range partially.
        let mut shifted = authentic_snapshot(&[]);
        shifted.registers.insert(0x2001, 0x2D0 + 16);
        let (_, shifted_draw) = translated(&shifted);
        let _ = state;
        let generation = edram.generation();
        assert!(matches!(
            draw_triangle_through_edram(&mut backend, &mut edram, &shifted, &shifted_draw),
            Err(RtDrawError::PartiallyInitialized { .. })
        ));
        assert_eq!(edram.generation(), generation);
    }
}
