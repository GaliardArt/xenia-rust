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
    RB_BLENDCONTROL0, RB_DEPTHCONTROL, RasterStateError, SupportedRasterSubset,
    decode_rt0_color_write_mask, decode_supported_raster_subset,
};

/// Barycentric distance from an edge inside which a sample is not checked.
const EDGE_MARGIN: f32 = 0.02;
const CHANNEL_TOLERANCE: u8 = 3;
/// EDRAM that the guest never wrote reads as zero. The real power-on content is
/// undefined; this is a modelling choice, recorded in every report.
const UNINITIALIZED_EDRAM_RGBA: [u8; 4] = [0, 0, 0, 0];

/// Depth and blend state the guest registers select, mapped onto the host
/// pipeline. Only the combination the trace needs is representable: no depth
/// test/write (so the pipeline has no depth attachment) and the pass-through
/// blend `ONE * src + ZERO * dst` for color and alpha (host blending off).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestPipelineState {
    pub depth_test: bool,
    pub blend_src: u32,
    pub blend_dst: u32,
    pub blend_op: u32,
}

fn decode_pipeline_state(registers: &[u32]) -> Result<GuestPipelineState, RtDrawError> {
    let depth = registers[RB_DEPTHCONTROL];
    let blend = registers[RB_BLENDCONTROL0];
    // Color and alpha halves must be identical: src bits 0-4, op 5-7, dst 8-12.
    let (color, alpha) = (blend & 0x1FFF, (blend >> 16) & 0x1FFF);
    let state = GuestPipelineState {
        depth_test: depth & 1 != 0,
        blend_src: color & 0x1F,
        blend_dst: (color >> 8) & 0x1F,
        blend_op: (color >> 5) & 7,
    };
    // Xenos blend factor 1 = ONE, 0 = ZERO, combine op 0 = ADD.
    let pass_through = state.blend_src == 1 && state.blend_dst == 0 && state.blend_op == 0;
    if depth != 0 || !pass_through || color != alpha || blend & !0x1F1F_1FFF != 0 {
        return Err(RtDrawError::UnsupportedPipelineState { depth, blend });
    }
    Ok(state)
}

/// The render target and raster state the snapshot's registers describe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuestRtState {
    pub width: u32,
    pub height: u32,
    pub target: EdramColorTarget,
    pub raster: SupportedRasterSubset,
    pub pipeline: GuestPipelineState,
    /// Xenos viewport transform `screen = clip * scale + offset` (x, y).
    pub scale: (f32, f32),
    pub offset: (f32, f32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum RtDrawError {
    Raster(RasterStateError),
    UnsupportedColorMask(u8),
    UnsupportedPipelineState {
        depth: u32,
        blend: u32,
    },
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
    /// The Vulkan device is a physical GPU (not a CPU/software rasterizer).
    pub physical_device: bool,
    pub scissor: (u32, u32, u32, u32),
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
        pipeline: decode_pipeline_state(&registers)?,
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
    vertex_slot: u32,
) -> Result<Reference, RtDrawError> {
    // The buffer the vertex shader actually fetches from; other fetch constants
    // may hold stale values from earlier draws.
    let base = snapshot
        .evidence
        .vertex_buffers
        .iter()
        .find(|buffer| buffer.slot == vertex_slot)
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
    let vertex_slot = translated
        .vertex
        .fetches
        .first()
        .map(|fetch| fetch.fetch_constant_slot)
        .ok_or(RtDrawError::MissingVertexData)?;
    if translated
        .vertex
        .fetches
        .iter()
        .any(|fetch| fetch.fetch_constant_slot != vertex_slot)
    {
        return Err(RtDrawError::MissingVertexData);
    }
    let reference = reference_triangle(snapshot, &state, vertex_slot)?;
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
            let r = state.raster;
            let in_scissor = x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
            if in_scissor && weights.iter().all(|w| *w > EDGE_MARGIN) {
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
            } else if !in_scissor || weights.iter().any(|w| *w < -EDGE_MARGIN) {
                // Outside the scissor or not covered: the previous EDRAM content must be untouched.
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
        physical_device: backend.device_info().device_type != crate::vk::PhysicalDeviceType::CPU,
        scissor: (
            state.raster.x,
            state.raster.y,
            state.raster.width,
            state.raster.height,
        ),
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
        let reference = reference_triangle(&snapshot, &state, 95).unwrap();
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
        assert!(edram.sample_at_offset(1440 * 5120).is_none());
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
        let reference = reference_triangle(&second, &state, 95).unwrap();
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

    fn run(snapshot: &GuestDrawSnapshot) -> Option<(RtDrawReport, Vec<u8>, GuestRtState)> {
        let mut backend = device()?;
        let (state, draw) = translated(snapshot);
        let mut edram = PersistentEdramRgba8::default();
        let report = draw_triangle_through_edram(&mut backend, &mut edram, snapshot, &draw)
            .expect("draw through EDRAM");
        println!("pipeline report: {report:?}");
        let pixels = edram.read_visible_rgba8(state.target, 1280, 720).unwrap();
        Some((report, pixels, state))
    }

    #[test]
    fn authentic_pipeline_state_is_decoded_from_registers_and_reports_the_device() {
        let snapshot = authentic_snapshot(&[]);
        let (state, _) = translated(&snapshot);
        assert_eq!(
            state.pipeline,
            GuestPipelineState {
                depth_test: false,
                blend_src: 1,
                blend_dst: 0,
                blend_op: 0
            }
        );
        let Some((report, _, _)) = run(&snapshot) else {
            return;
        };
        assert_eq!(report.scissor, (0, 0, 1280, 720));
        assert!(report.physical_device, "needs a physical GPU: {report:?}");
    }

    #[test]
    fn guest_depth_and_blend_state_outside_the_supported_mapping_is_rejected() {
        let mut depth = authentic_snapshot(&[]);
        depth.registers.insert(RB_DEPTHCONTROL, 0x701);
        assert!(decode_guest_rt_state(&depth).is_err());
        // SRC_ALPHA / INV_SRC_ALPHA blending.
        let mut blend = authentic_snapshot(&[]);
        blend.registers.insert(RB_BLENDCONTROL0, 0x0605_0405);
        assert!(decode_guest_rt_state(&blend).is_err());
        // Differing color and alpha halves.
        let mut split = authentic_snapshot(&[]);
        split.registers.insert(RB_BLENDCONTROL0, 0x0000_0001);
        assert!(decode_guest_rt_state(&split).is_err());
    }

    #[test]
    fn guest_scissor_restricts_the_real_vulkan_draw() {
        let mut snapshot = authentic_snapshot(&[]);
        // Scissor x 320..960, y 100..500.
        snapshot.registers.insert(
            crate::pm4_raster_state::PA_SC_WINDOW_SCISSOR_TL,
            (100 << 16) | 320,
        );
        snapshot.registers.insert(
            crate::pm4_raster_state::PA_SC_WINDOW_SCISSOR_BR,
            (500 << 16) | 960,
        );
        let Some((report, pixels, _)) = run(&snapshot) else {
            return;
        };
        assert_eq!(report.scissor, (320, 100, 640, 400));
        // Verified in the draw: everything outside the scissor equals the zero
        // EDRAM, everything covered inside it is the triangle.
        let at = |x: usize, y: usize| (y * 1280 + x) * 4;
        assert_eq!(pixels[at(100, 360)..at(100, 360) + 4], [0, 0, 0, 0]);
        assert_eq!(pixels[at(640, 650)..at(640, 650) + 4], [0, 0, 0, 0]);
        assert_eq!(pixels[at(640, 300) + 3], 255);
        assert!(report.inside_checked > 10_000 && report.outside_checked > 100_000);
    }

    #[test]
    fn guest_viewport_scale_and_offset_change_the_real_vulkan_geometry() {
        let mut snapshot = authentic_snapshot(&[]);
        // Quarter-area viewport in the upper-left: scale (320,-180) offset (320,180).
        snapshot
            .registers
            .insert(PA_CL_VPORT_XSCALE, 320.0_f32.to_bits());
        snapshot
            .registers
            .insert(PA_CL_VPORT_XOFFSET, 320.0_f32.to_bits());
        snapshot
            .registers
            .insert(PA_CL_VPORT_YSCALE, (-180.0_f32).to_bits());
        snapshot
            .registers
            .insert(PA_CL_VPORT_YOFFSET, 180.0_f32.to_bits());
        let Some((report, pixels, state)) = run(&snapshot) else {
            return;
        };
        assert_eq!(
            (state.raster.viewport_width, state.raster.viewport_height),
            (640, 360)
        );
        let at = |x: usize, y: usize| (y * 1280 + x) * 4;
        // The triangle's lower-right half of the framebuffer stays untouched.
        assert_eq!(pixels[at(900, 500)..at(900, 500) + 4], [0, 0, 0, 0]);
        assert_eq!(pixels[at(320, 150) + 3], 255);
        assert!(report.inside_checked > 20_000 && report.inside_checked < 80_000);
    }

    #[test]
    fn next_frame_loads_the_resolve_time_clear_and_resolves_again() {
        let Some(mut backend) = device() else { return };
        let snapshot = authentic_snapshot(&[]);
        let (state, draw) = translated(&snapshot);
        let mut edram = PersistentEdramRgba8::default();
        draw_triangle_through_edram(&mut backend, &mut edram, &snapshot, &draw).unwrap();
        let plan = crate::guest_resolve::decode_resolve_plan(
            &crate::guest_resolve::tests::resolve_registers(),
            1280,
            720,
        )
        .unwrap();
        let frame1 = plan.stage(&edram, state.target).unwrap();
        // Frame 2 starts from the cleared EDRAM the first resolve left behind.
        edram = frame1.next_edram;
        let report = draw_triangle_through_edram(&mut backend, &mut edram, &snapshot, &draw)
            .expect("second frame");
        assert!(report.loaded_from_guest_edram);
        let pixels = edram.read_visible_rgba8(state.target, 1280, 720).unwrap();
        let at = |x: usize, y: usize| (y * 1280 + x) * 4;
        // Uncovered pixels now hold the guest's clear color, not zero.
        assert_eq!(pixels[at(5, 5)..at(5, 5) + 4], [0x20, 0x20, 0x20, 0xFF]);
        assert_eq!(
            pixels[at(1270, 700)..at(1270, 700) + 4],
            [0x20, 0x20, 0x20, 0xFF]
        );
        // Covered pixels are the triangle again.
        assert_ne!(pixels[at(640, 300)..at(640, 300) + 3], [0x20, 0x20, 0x20]);
        let frame2 = plan.stage(&edram, state.target).unwrap();
        assert_ne!(
            frame1.destination_hash, frame2.destination_hash,
            "frame 2 differs from frame 1 only where the background was cleared"
        );
        // Frame 2's covered pixels equal frame 1's (same triangle).
        let first: std::collections::BTreeMap<u32, u32> = frame1.writes.iter().copied().collect();
        let second: std::collections::BTreeMap<u32, u32> = frame2.writes.iter().copied().collect();
        let tiled = |x: u32, y: u32| {
            0x440000 + crate::guest_resolve::tests::reference_tiled_offset(x, y, 1280)
        };
        assert_eq!(first[&tiled(640, 300)], second[&tiled(640, 300)]);
        assert_ne!(first[&tiled(5, 5)], second[&tiled(5, 5)]);
    }
}
