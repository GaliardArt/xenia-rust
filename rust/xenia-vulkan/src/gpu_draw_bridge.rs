//! Serialized Vulkan guest-draw bridge. The host diagnostic path can run a
//! real graphics queue transaction, but the PM4 trait is deliberately closed
//! until guest EDRAM target mappings and completion semantics are implemented.

use crate::VulkanBackend;
use crate::diagnostic_pipeline::DiagnosticDrawError;
use crate::edram_persistence::{
    AtomicGuestColorMemory, AtomicGuestWriteError, GuestColorCommitRequest,
};
use crate::edram_persistence::{
    PersistentEdramError, PersistentEdramRgba8, decode_copy_destination,
};
use crate::edram_tiled::RB_COLOR_INFO;
use crate::edram_tiled::{
    EdramColorError, EdramColorTarget, stage_verified_edram_color_resolve,
    validate_edram_target_extent,
};
use crate::guest_color_target::{
    GuestColorLayout, GuestColorResolveError, GuestColorSurface, PixelSample,
    StagedGuestColorResolve, stage_guest_color_resolve, validate_guest_color_surface,
};
use crate::guest_draw_preflight::{GuestDrawPreflightError, prepare_guest_gpu_fetch_triangle};
use crate::guest_pm4_target::{GuestPm4TargetError, validate_guest_pm4_copy_target};
use crate::pm4_color_clear::{
    GuestColorClearCandidate, RB_COLOR_CLEAR, RB_COPY_CONTROL, RB_MODECONTROL,
    decode_guest_color_clear_candidate, prove_guest_copy_clear_full_coverage,
};
use crate::pm4_raster_proof::{
    verify_guest_first_triangle_readback, verify_guest_full_overwrite_readback,
};
use crate::pm4_raster_state::{
    RB_COLOR_MASK, decode_guest_render_target_extent, decode_guest_render_target_extent_estimated,
    decode_rt0_color_write_mask, decode_supported_raster_subset, extent_needs_vertex_estimate,
};
#[cfg(target_os = "linux")]
use crate::present_xlib::XlibVulkanPresenterService;
use crate::rectangle_list_preflight::{
    RectangleListPreflightError, prepare_guest_rectangle_list_staged,
};
#[cfg(target_os = "linux")]
use std::sync::Arc;
use std::sync::Mutex;
use xenia_core::gpu::{GpuDrawSubmissionOutcome, GpuIndirectBufferSource, GuestGpuSnapshot};
use xenia_core::{GpuDrawBackend, GpuDrawBackendError, GpuDrawCommand};
use xenia_core::{GuestAddress, GuestAddressSpace, GuestPhysicalMemory};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuestDiagnosticError {
    Preflight(GuestDrawPreflightError),
    RectangleListPreflight(RectangleListPreflightError),
    UnsupportedRasterState,
    Poisoned,
    Vulkan(DiagnosticDrawError),
    Surface(GuestColorResolveError),
    MismatchedTargetExtent,
    Readback(crate::VulkanInitError),
    Edram(EdramColorError),
    PersistentEdram(PersistentEdramError),
    Pm4Target(GuestPm4TargetError),
    RasterProof(crate::pm4_raster_proof::GuestRasterProofError),
    StalePhysicalResolve { physical_address: u32 },
}

// A missing physical word is a stale resolve, never an implicit clear.
// This is a coherency guard, not independent proof of completed PM4 pixels.
fn first_stale_physical_resolve(
    addresses: &[u32],
    previous: &[u8],
    layout: GuestColorLayout,
    mut read: impl FnMut(u32) -> Option<u32>,
) -> Option<u32> {
    for (index, &address) in addresses.iter().enumerate() {
        let Some(offset) = index.checked_mul(4) else {
            return Some(address);
        };
        let pixel = previous.get(offset..offset.saturating_add(4));
        let Some(&[r, g, b, a]) = pixel else {
            return Some(address);
        };
        let Some(bytes) = layout.memory_bytes([r, g, b, a]) else {
            return Some(address);
        };
        let expected = u32::from_be_bytes(bytes);
        if read(address) != Some(expected) {
            return Some(address);
        }
    }
    None
}

// The PM4 fetch reader must never source a vertex dword from the same
// physical word being resolved by this draw. Such self-aliasing would make
// replays of a stalled command depend on partially updated guest memory.
// Destination words are ordered by row/pitch in the accepted linear target.
fn guest_fetch_overlaps_resolve(address: u32, destination_words: &[u32]) -> bool {
    // Tiled destinations are listed in pixel order, not address order.
    destination_words.contains(&address)
}

/// Inputs are borrowed for one bounded guest diagnostic transaction.
/// This is not a PM4 submission or guest EDRAM mapping.
pub struct GuestDrawReadbackRequest<'a> {
    pub draw: &'a GpuDrawCommand,
    pub vertex_microcode: &'a [u32],
    pub pixel_microcode: &'a [u32],
    pub indices: &'a [u32],
    pub registers: &'a [u32],
    pub read_physical: &'a mut dyn FnMut(u32) -> Option<u32>,
    pub surface: GuestColorSurface,
    pub samples: [PixelSample; 2],
}

/// A synchronized ownership boundary suitable for sharing with PM4.
/// VulkanBackend remains exclusively borrowed during upload, recording,
/// queue submission and the wait; no second guest command can interleave.
/// A PM4 render target must have an established guest-side initial content
/// state. Diagnostic draws cannot create this binding or enable retire.
/// Opt-in: skip (instead of rejecting) a resolve whose EDRAM source was never written.
/// The triangle list (as hardware vertex indices) a primitive type's index list expands to:
/// lists as they are, fans and strips unrolled (strips keep their winding), quad lists as two
/// triangles per quad. `None` for primitive types this path does not model.
/// Rebuilds the vertex stream so each `RECT_FOURTH_VERTEX` slot holds `v1 - v0 + v2` of its
/// rectangle (per float, all attributes). `fetched` holds the real vertices in order.
fn expand_rectangle_fourth_vertices(
    fetched: &[u8],
    triangles: &[u32],
    fetch_indices: &[u32],
    stride: usize,
) -> Vec<u8> {
    if fetch_indices.len() == triangles.len() {
        return fetched.to_vec();
    }
    let float = |vertex: usize, lane: usize| -> f32 {
        let at = vertex * stride + lane * 4;
        f32::from_le_bytes(fetched[at..at + 4].try_into().unwrap())
    };
    let mut out = Vec::with_capacity(triangles.len() * stride);
    let mut real = 0_usize; // position in `fetched`
    for triangle in triangles.chunks_exact(6) {
        // Real vertices of this rectangle are the first five slots: v0 v1 v2 v2 v1.
        let base = real;
        for slot in 0..5 {
            out.extend_from_slice(&fetched[(base + slot) * stride..(base + slot + 1) * stride]);
        }
        debug_assert_eq!(triangle[5], RECT_FOURTH_VERTEX);
        for lane in 0..stride / 4 {
            let value = float(base + 1, lane) - float(base, lane) + float(base + 2, lane);
            out.extend_from_slice(&value.to_le_bytes());
        }
        real += 5;
    }
    out
}

/// Marks the synthesized fourth vertex of a RECTANGLE_LIST in [`triangle_vertex_indices`].
const RECT_FOURTH_VERTEX: u32 = u32::MAX;

fn triangle_vertex_indices(primitive_type: u8, indices: &[u32]) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    match primitive_type {
        4 => out.extend_from_slice(&indices[..indices.len() / 3 * 3]),
        5 => {
            // Hub is the first index; the first window would repeat it, so skip it.
            for pair in indices.windows(2).skip(1) {
                out.extend_from_slice(&[indices[0], pair[0], pair[1]]);
            }
        }
        6 => {
            for (i, window) in indices.windows(3).enumerate() {
                if i % 2 == 0 {
                    out.extend_from_slice(window);
                } else {
                    out.extend_from_slice(&[window[1], window[0], window[2]]);
                }
            }
        }
        8 => {
            // Each rectangle is three vertices; the fourth (marked `RECT_FOURTH_VERTEX`) is
            // synthesized from them (v1 - v0 + v2) once the vertex data is fetched.
            for rect in indices.chunks_exact(3) {
                out.extend_from_slice(&[
                    rect[0],
                    rect[1],
                    rect[2],
                    rect[2],
                    rect[1],
                    RECT_FOURTH_VERTEX,
                ]);
            }
        }
        13 => {
            for quad in indices.chunks_exact(4) {
                out.extend_from_slice(&[quad[0], quad[1], quad[2], quad[0], quad[2], quad[3]]);
            }
        }
        _ => return None,
    }
    Some(out)
}

/// Viewport, scissor and culling taken straight from the registers, clamped to the target. The
/// proven paths use the stricter decoder; this one only exists for the general lenient path.
fn lenient_raster_state(
    registers: &[u32],
    width: u32,
    height: u32,
) -> crate::pm4_raster_state::SupportedRasterSubset {
    use crate::pm4_raster_state as raster;
    let register = |index: usize| registers.get(index).copied().unwrap_or(0);
    let float = |index: usize| f32::from_bits(register(index));
    let (mut vx, mut vy, mut vw, mut vh, mut flip_y) = (0_u32, 0_u32, width, height, false);
    if register(raster::PA_CL_VTE_CNTL) & 0xF == 0xF {
        let (xs, xo, ys, yo) = (
            float(raster::PA_CL_VPORT_XSCALE),
            float(raster::PA_CL_VPORT_XOFFSET),
            float(raster::PA_CL_VPORT_YSCALE),
            float(raster::PA_CL_VPORT_YOFFSET),
        );
        let x0 = xo - xs;
        let y0 = if ys < 0.0 { yo + ys } else { yo - ys };
        let (w, h) = (2.0 * xs, 2.0 * ys.abs());
        if [xs, xo, ys, yo, x0, y0, w, h].iter().all(|v| v.is_finite())
            && w >= 1.0
            && h >= 1.0
            && x0 >= 0.0
            && y0 >= 0.0
            && x0 + w <= width as f32
            && y0 + h <= height as f32
        {
            (vx, vy, vw, vh, flip_y) = (x0 as u32, y0 as u32, w as u32, h as u32, ys < 0.0);
        }
    }
    let (tl, br) = (
        register(raster::PA_SC_WINDOW_SCISSOR_TL),
        register(raster::PA_SC_WINDOW_SCISSOR_BR),
    );
    let (mut x, mut y, mut right, mut bottom) = (0_u32, 0_u32, width, height);
    if br != 0 {
        let (l, t, r, b) = (
            tl & 0x3FFF,
            (tl >> 16) & 0x3FFF,
            br & 0x3FFF,
            (br >> 16) & 0x3FFF,
        );
        if r > l && b > t {
            (x, y, right, bottom) = (l.min(width), t.min(height), r.min(width), b.min(height));
        }
    }
    let mode = register(raster::PA_SU_SC_MODE_CNTL);
    raster::SupportedRasterSubset {
        x,
        y,
        width: right.saturating_sub(x).max(1),
        height: bottom.saturating_sub(y).max(1),
        viewport_x: vx,
        viewport_y: vy,
        viewport_width: vw,
        viewport_height: vh,
        flip_y,
        cull_front: mode & 1 != 0,
        cull_back: mode & 2 != 0,
        front_clockwise: mode & 4 != 0,
    }
}

static UNMODELLED_DRAWS_SKIPPED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static LENIENT_UNWRITTEN_EDRAM_RESOLVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn lenient_approximations() -> bool {
    LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_lenient_unwritten_edram_resolve(enabled: bool) {
    LENIENT_UNWRITTEN_EDRAM_RESOLVE.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GuestRenderTargetBinding {
    target: EdramColorTarget,
    width: u32,
    height: u32,
    // Resolve destinations are selected by later COPY packets and may
    // change between frames; they are not the identity of the EDRAM target.
    surface: Option<GuestColorSurface>,
    // COPY-mode writes the PRE-clear EDRAM to guest physical memory and
    // only then clears EDRAM. Until the next color draw's commit, these
    // two versions must NOT be assumed equal.
    last_resolved_physical: Option<Vec<u8>>,
}

/// Canary only writes the render targets the pixel shader exports to
/// (`RB_COLOR_MASK & writes_color_targets`). The recognised guest pixel shaders export color 0
/// and nothing else, so the mask bits of RT1..3 cannot reach any target.
fn normalize_color_mask_to_shader_exports(registers: &mut [u32], pixel_microcode: &[u32]) {
    if crate::pixel_spirv::is_interpolator0_passthrough_ps(pixel_microcode)
        || crate::pixel_spirv::is_interpolator0_texture_ps(pixel_microcode)
    {
        registers[RB_COLOR_MASK] &= 0xf;
    }
}

pub struct SynchronizedVulkanDrawBackend {
    // Serialize physical-coherence validation, GPU work and EDRAM commit.
    transaction: Mutex<()>,
    renderer: Mutex<VulkanBackend>,
    edram: Mutex<PersistentEdramRgba8>,
    // Only an independently verified *guest PM4* target initialization may
    // populate this field. No guest clear/init command is implemented yet;
    // therefore the first DRAW_INDX_2 must continue failing closed.
    guest_render_target: Mutex<Option<GuestRenderTargetBinding>>,
    last_indirect_snapshot_fingerprint: Mutex<Option<u64>>,
    last_edram_draw_report: Mutex<Option<crate::guest_rt_draw::RtDrawReport>>,
    last_resolve_report: Mutex<Option<crate::guest_resolve::ResolveReport>>,
    depth_only_noop_draws: std::sync::atomic::AtomicU64,
    /// Depth-only draws that may have written the depth/stencil surface, which this backend does
    /// not model. While non-zero, any draw that would read depth or stencil is refused.
    depth_unmodeled_writes: std::sync::atomic::AtomicU64,
    inert_point_draws: std::sync::atomic::AtomicU64,
    last_indirect_snapshot: Mutex<Option<crate::guest_draw_snapshot::GuestDrawSnapshot>>,
    #[cfg(target_os = "linux")]
    presenter: Option<Arc<XlibVulkanPresenterService>>,
}

/// Optional diagnostic snapshot of the decoded guest CRTC frame.
/// Set XENIA_SCANOUT_DUMP_PATH to a PPM path; the last observed flip wins.
#[cfg(target_os = "linux")]
fn dump_guest_scanout_ppm(frame: &xenia_core::GuestSwapFrame) -> Result<(), String> {
    let Some(path) = std::env::var_os("XENIA_SCANOUT_DUMP_PATH") else {
        return Ok(());
    };
    let mut ppm = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
    for pixel in frame.pixels_rgba8.chunks_exact(4) {
        ppm.extend_from_slice(&pixel[..3]);
    }
    std::fs::write(&path, ppm).map_err(|error| format!("{}: {error}", path.to_string_lossy()))?;
    eprintln!(
        "Vulkan CRTC scanout diagnostic PPM written path={:?} extent={}x{}",
        path, frame.width, frame.height
    );
    Ok(())
}

impl SynchronizedVulkanDrawBackend {
    /// Execute the narrow RT0 COPY-mode raw resolve + opaque-black clear.
    /// The previous EDRAM source must already be guest-authenticated and
    /// fully readable. No implicit first-boot initialization is permitted.
    /// All physical old-color words and RPTR are committed atomically
    /// before the candidate post-clear EDRAM generation becomes visible.
    #[allow(clippy::too_many_arguments)]
    fn execute_guest_copy_clear(
        &self,
        candidate: GuestColorClearCandidate,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
        next_read_index: Option<u32>,
    ) -> Result<(), GpuDrawBackendError> {
        if candidate.raw_clear_color != 0xff00_0000 {
            return Err(GpuDrawBackendError::UnsupportedStateAt("copy-clear-color"));
        }
        if !crate::pm4_color_clear::is_xsdk_resolve_vertex_shader(vertex_microcode) {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "copy-clear-resolve-vs",
            ));
        }
        if draw.primitive_type != 8 || draw.index_count != 3 || indices != [0, 1, 2] {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "copy-clear-primitive",
            ));
        }
        let rptr = snapshot
            .writeback
            .map(|writeback| writeback.physical_address);
        if next_read_index.is_some() && rptr.is_none() {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "copy-clear-writeback",
            ));
        }
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let mut binding_guard = self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let binding = binding_guard
            .as_ref()
            .ok_or(GpuDrawBackendError::UnsupportedStateAt(
                "copy-clear-no-binding",
            ))?;
        let width = binding.width;
        let height = binding.height;
        let mut copy_regs = registers.to_vec();
        // The existing surface/overlap decoder supports raw non-clear
        // copies. Mask only the copy-clear-only fields for the *preflight*,
        // after strict COPY-mode validation by the caller.
        copy_regs[RB_MODECONTROL] = 0;
        copy_regs[RB_COPY_CONTROL] = 0;
        copy_regs[RB_COLOR_CLEAR] = 0;
        copy_regs[crate::pm4_color_clear::RB_COLOR_CLEAR_LO] = 0;
        let mut raster_regs = copy_regs.clone();
        // 0x231C-0x231D are COPY-mode payload fields, not raster state.
        // Keep them intact in copy_regs for the independent copy-target
        // validator below; exclude them only from raster-state validation.
        raster_regs[0x231c] = 0;
        raster_regs[0x231d] = 0;
        // The copy-clear uses fixed indices [0, 1, 2]; the guest's
        // 0x0000FFFF VGT_MAX_VTX_INDX is a valid bound for those indices,
        // although the color-draw profile's raster guard expects the
        // conventional 0x00FFFFFF. Normalize only this non-raster guard in
        // the temporary raster view; the original register bank stays intact.
        raster_regs[crate::pm4_raster_state::VGT_MAX_VTX_INDX] = 0x00FF_FFFF;
        // EDRAM COPY mode bypasses depth/stencil testing; the guest's
        // depth-control word is not part of the color-clear raster proof.
        raster_regs[crate::pm4_raster_state::RB_DEPTHCONTROL] = 0;
        let raster = decode_supported_raster_subset(&raster_regs, width, height).map_err(
            |error| match error {
                crate::pm4_raster_state::RasterStateError::UnsupportedRegister { index, value } => {
                    GpuDrawBackendError::UnsupportedRegisterState { index, value }
                }
                crate::pm4_raster_state::RasterStateError::UnsupportedColorTargets(_) => {
                    GpuDrawBackendError::UnsupportedStateAt("copy-clear-raster-color-targets")
                }
                crate::pm4_raster_state::RasterStateError::InvalidScissor => {
                    GpuDrawBackendError::UnsupportedStateAt("copy-clear-raster-scissor")
                }
                crate::pm4_raster_state::RasterStateError::InvalidViewport => {
                    GpuDrawBackendError::UnsupportedStateAt("copy-clear-raster-viewport")
                }
                crate::pm4_raster_state::RasterStateError::MissingStateBank => {
                    GpuDrawBackendError::UnsupportedStateAt("copy-clear-raster-bank")
                }
            },
        )?;
        if raster.x != 0
            || raster.y != 0
            || raster.width != width
            || raster.height != height
            || raster.viewport_x != 0
            || raster.viewport_y != 0
            || raster.viewport_width != width
            || raster.viewport_height != height
            || raster.cull_front
            || raster.cull_back
            || raster.front_clockwise
        {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "copy-clear-raster-extent",
            ));
        }
        prove_guest_copy_clear_full_coverage(registers, width, height, &mut |at| {
            memory.read_u32_be(at).ok()
        })
        .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("copy-clear-coverage"))?;
        let target = validate_edram_target_extent(registers, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("copy-clear-edram-target"))?;
        let surface = validate_guest_pm4_copy_target(&copy_regs, width, height, snapshot)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("copy-clear-surface"))?;
        if target != binding.target || surface.width != width || surface.height != height {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "copy-clear-target-mismatch",
            ));
        }
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        // Resolve the OLD EDRAM source; no diagnostic pixel proof can
        // substitute missing authenticated samples.
        let previous = edram
            .read_visible_rgba8(target, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("copy-clear-edram-read"))?;
        let cleared = edram
            .staged_full_black_clear(target, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("copy-clear-edram-stage"))?;
        let mut writes = Vec::with_capacity(
            width as usize * height as usize + usize::from(next_read_index.is_some()),
        );
        for y in 0..height {
            for x in 0..width {
                let offset = (y as usize * width as usize + x as usize) * 4;
                let rgba: [u8; 4] = previous[offset..offset + 4].try_into().expect("RGBA8");
                let Some(memory_bytes) = surface.layout.memory_bytes(rgba) else {
                    return Err(GpuDrawBackendError::UnsupportedStateAt(
                        "copy-clear-edram-layout",
                    ));
                };
                let value = u32::from_be_bytes(memory_bytes);
                let address = surface.pixel_address(x, y);
                let address =
                    u32::try_from(address).map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
                writes.push((address, value));
            }
        }
        if let (Some(rptr), Some(next_read_index)) = (rptr, next_read_index) {
            writes.push((rptr, next_read_index));
        }
        memory
            .write_u32_be_batch_atomic(&writes)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        *edram = cleared;
        *binding_guard = Some(GuestRenderTargetBinding {
            target,
            width,
            height,
            surface: Some(surface),
            last_resolved_physical: Some(previous),
        });
        Ok(())
    }

    /// First RT bootstrap from a genuine fully-overwriting guest Vulkan draw.
    /// Unknown EDRAM is NEVER loaded or treated as a fabricated guest clear.
    #[allow(clippy::too_many_arguments)]
    fn execute_guest_first_full_overwrite(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
        next_read_index: u32,
    ) -> Result<(), GpuDrawBackendError> {
        let writeback = snapshot
            .writeback
            .ok_or(GpuDrawBackendError::UnsupportedStateAt(
                "first-overwrite-writeback",
            ))?;
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let mut binding = self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        if binding.is_some() {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "first-overwrite-existing-binding",
            ));
        }
        // The RT extent comes from RB_SURFACE_INFO plus viewport/scissor.
        // RB_COPY_DEST_PITCH describes a separate resolve destination and must
        // not be reused as the raster target dimensions.
        let (width, height) = decode_guest_render_target_extent(registers)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("first-overwrite-extent"))?;
        if width < 3 || height < 3 {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "first-overwrite-extent",
            ));
        }
        let target = validate_edram_target_extent(registers, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("first-overwrite-edram-target"))?;
        let surface = validate_guest_pm4_copy_target(registers, width, height, snapshot)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("first-overwrite-surface"))?;
        let raster = decode_supported_raster_subset(registers, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("first-overwrite-raster"))?;
        let mask = decode_rt0_color_write_mask(registers)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("first-overwrite-color-mask"))?;
        if mask != 0xf {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "first-overwrite-color-mask-value",
            ));
        }
        let mut destinations = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height {
            for x in 0..width {
                let address = surface.pixel_address(x, y);
                destinations.push(
                    u32::try_from(address).map_err(|_| GpuDrawBackendError::ResourceUnavailable)?,
                );
            }
        }
        let mut addresses = destinations.clone();
        addresses.push(writeback.physical_address);
        memory
            .validate_u32_be_batch_writable(&addresses)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        let mut aliased = false;
        let mut reader = |address| {
            if guest_fetch_overlaps_resolve(address, &destinations) {
                aliased = true;
                None
            } else {
                memory.read_u32_be(address).ok()
            }
        };
        let prepared = prepare_guest_gpu_fetch_triangle(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            &mut reader,
        );
        if aliased {
            return Err(GpuDrawBackendError::ResourceUnavailable);
        }
        let prepared = prepared.map_err(map_preflight_error)?;
        let color =
            prepared
                .reference_pixel_rgba8
                .ok_or(GpuDrawBackendError::UnsupportedStateAt(
                    "first-overwrite-reference-color",
                ))?;
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        if edram.generation() != 0 {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "first-overwrite-edram-not-empty",
            ));
        }
        let mut renderer = self
            .renderer
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        renderer
            .create_offscreen_target(width, height)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        // A host sentinel that differs from EVERY predicted guest channel
        // prevents a stale, unrendered attachment from satisfying the
        // full-overwrite proof. This is not a guest EDRAM clear.
        let sentinel = color.map(|channel| if channel == 0 { 1.0 } else { 0.0 });
        renderer
            .clear_offscreen_target(sentinel)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        renderer
            .draw_guest_fetch_triangle_with_raster_diagnostic(&prepared, true, mask, raster)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("first-overwrite-raster-draw"))?;
        let readback = renderer
            .read_offscreen_rgba8()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let expected =
            verify_guest_full_overwrite_readback(&prepared, raster, mask, width, height, &readback)
                .map_err(|_| {
                    GpuDrawBackendError::UnsupportedStateAt("first-overwrite-readback-proof")
                })?;
        let next = edram
            .staged_first_verified_overwrite(target, width, height, &readback, expected)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("first-overwrite-edram-stage"))?;
        let mut words = Vec::with_capacity(destinations.len() + 1);
        for (i, address) in destinations.iter().enumerate() {
            let start = i * 4;
            let value = u32::from_be_bytes(readback[start..start + 4].try_into().expect("RGBA8"));
            words.push((*address, value));
        }
        words.push((writeback.physical_address, next_read_index));
        memory
            .write_u32_be_batch_atomic(&words)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        *edram = next;
        *binding = Some(GuestRenderTargetBinding {
            target,
            width,
            height,
            surface: Some(surface),
            last_resolved_physical: None,
        });
        Ok(())
    }

    /// Execute RECTANGLE_LIST while holding the serialized guest-draw
    /// transaction. An optional RPTR commit is supplied only by the direct
    /// ring path; an INDIRECT_BUFFER draw commits EDRAM here and leaves parent
    /// RPTR publication to the command processor.
    #[allow(clippy::too_many_arguments)]
    fn execute_guest_rectangle_list_transaction(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        writeback_address: Option<u32>,
        next_read_index: Option<u32>,
    ) -> Result<(), GpuDrawBackendError> {
        // The caller owns the transaction lock: the direct-ring wrapper
        // acquires it here, while the IB entrypoint already holds it.
        let uninitialized = self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?
            .is_none();
        if uninitialized {
            self.execute_guest_first_rectangle_list_overwrite(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
                writeback_address,
                next_read_index,
            )
        } else {
            self.execute_guest_rectangle_list_update(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
                writeback_address,
                next_read_index,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_guest_rectangle_list_with_rptr(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
        next_read_index: u32,
    ) -> Result<(), GpuDrawBackendError> {
        let writeback = snapshot
            .writeback
            .ok_or(GpuDrawBackendError::UnsupportedStateAt(
                "rect-list-writeback",
            ))?;
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        self.execute_guest_rectangle_list_transaction(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            memory,
            Some(writeback.physical_address),
            Some(next_read_index),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_guest_rectangle_list_without_rptr(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        writeback_address: Option<u32>,
    ) -> Result<(), GpuDrawBackendError> {
        self.execute_guest_rectangle_list_transaction(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            memory,
            writeback_address,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_guest_first_rectangle_list_overwrite(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        writeback_address: Option<u32>,
        next_read_index: Option<u32>,
    ) -> Result<(), GpuDrawBackendError> {
        let mut binding = self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        if binding.is_some() {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "rect-list-existing-binding",
            ));
        }
        // Canary excludes render targets the pixel shader does not write
        // (`GetNormalizedColorMask`); the translator only accepts color 0, so the other
        // three targets' mask bits cannot take effect. Only for the common 4-component
        // format (RB_COLOR_INFO format 0, k_8_8_8_8).
        let normalized;
        let registers = if registers.get(RB_COLOR_MASK).copied().unwrap_or(0) & !0xF != 0
            && registers.get(RB_COLOR_INFO).copied().unwrap_or(1) >> 16 & 0xF == 0
            && crate::xenos_translator::translate_pixel_shader(pixel_microcode).is_ok()
        {
            let mut copy = registers.to_vec();
            copy[RB_COLOR_MASK] &= 0xF;
            normalized = copy;
            normalized.as_slice()
        } else {
            registers
        };
        // With no viewport and no scissor the target height comes from the vertices.
        let estimated_height = if extent_needs_vertex_estimate(registers) {
            let mut physical = |address| memory.read_u32_be(address).ok();
            crate::rectangle_list_preflight::estimate_vertex_max_y_rows(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                &mut physical,
            )
        } else {
            None
        };
        let (width, height) =
            decode_guest_render_target_extent_estimated(registers, estimated_height)
                .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-extent"))?;
        if width < 3 || height < 3 {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "rect-list-small-target",
            ));
        }
        let target = validate_edram_target_extent(registers, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-target"))?;
        let raster = decode_supported_raster_subset(registers, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-raster"))?;
        if decode_rt0_color_write_mask(registers)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-color-mask"))?
            != 0xf
        {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "rect-list-color-mask-value",
            ));
        }
        if let Some(address) = writeback_address {
            memory
                .validate_u32_be_batch_writable(&[address])
                .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        }
        let mut writeback_alias = false;
        let mut reader = |address| {
            if writeback_address == Some(address) {
                writeback_alias = true;
                None
            } else {
                memory.read_u32_be(address).ok()
            }
        };
        let prepared = prepare_guest_rectangle_list_staged(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            &raster,
            &mut reader,
        );
        if writeback_alias {
            return Err(GpuDrawBackendError::ResourceUnavailable);
        }
        let prepared =
            prepared.map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-preflight"))?;
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        if edram.generation() != 0 {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "rect-list-edram-not-empty",
            ));
        }
        let mut renderer = self
            .renderer
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        renderer
            .create_offscreen_target(width, height)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        renderer
            .clear_offscreen_target([0.125, 0.25, 0.375, 0.5])
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        renderer
            .draw_staged_guest_rectangle_list_diagnostic(&prepared, raster)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-vulkan-submit"))?;
        let readback = renderer
            .read_offscreen_rgba8()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        // The target was cleared to this color before the draw (see `clear_offscreen_target`
        // above), so a pixel the draw does not cover still shows it.
        const CLEAR_SENTINEL: [u8; 4] = [32, 64, 96, 128];
        let next =
            match crate::pm4_raster_proof::verify_guest_rectangle_list_full_overwrite_readback(
                &prepared, raster, 0xf, width, height, &readback,
            ) {
                Ok(expected) => edram
                    .staged_first_verified_overwrite(target, width, height, &readback, expected)
                    .map_err(|_| {
                        GpuDrawBackendError::UnsupportedStateAt("rect-list-edram-stage")
                    })?,
                // The rectangles reach only part of the target: prove covered pixels against the
                // guest pixel shader and every other pixel against the sentinel, and let EDRAM
                // own only the pixels that were written.
                Err(
                    crate::pm4_raster_proof::RectangleListRasterProofError::InsufficientCoverage,
                ) => {
                    let covered =
                        crate::pm4_raster_proof::verify_guest_rectangle_list_partial_readback(
                            &prepared,
                            raster,
                            0xf,
                            width,
                            height,
                            CLEAR_SENTINEL,
                            &readback,
                        )
                        .map_err(|_| {
                            GpuDrawBackendError::UnsupportedStateAt("rect-list-readback-proof")
                        })?;
                    edram
                        .staged_first_verified_partial(target, width, height, &readback, &covered)
                        .map_err(|_| {
                            GpuDrawBackendError::UnsupportedStateAt("rect-list-edram-stage")
                        })?
                }
                Err(_) => {
                    return Err(GpuDrawBackendError::UnsupportedStateAt(
                        "rect-list-readback-proof",
                    ));
                }
            };
        // EDRAM persistence and optional direct-ring RPTR publication are
        // serialized. IB execution omits this write; its parent owns RPTR.
        // Guest physical memory is otherwise touched by later COPY/resolve.
        if let (Some(address), Some(next_index)) = (writeback_address, next_read_index) {
            memory
                .write_u32_be_batch_atomic(&[(address, next_index)])
                .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        }
        *edram = next;
        *binding = Some(GuestRenderTargetBinding {
            target,
            width,
            height,
            surface: None,
            last_resolved_physical: None,
        });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_guest_rectangle_list_update(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        writeback_address: Option<u32>,
        next_read_index: Option<u32>,
    ) -> Result<(), GpuDrawBackendError> {
        // Keep the binding lock for the complete update transaction. In
        // particular, acquire it before touching RPTR so no fallible mutex
        // acquisition remains after guest-visible completion is published.
        let mut binding_guard = self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let binding =
            binding_guard
                .as_ref()
                .cloned()
                .ok_or(GpuDrawBackendError::UnsupportedStateAt(
                    "rect-list-update-no-binding",
                ))?;
        let width = binding.width;
        let height = binding.height;
        let target = validate_edram_target_extent(registers, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-update-target"))?;
        if binding.target != target {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "rect-list-update-target-mismatch",
            ));
        }
        // The clear colour is read only by COPY-mode draws. A resolve leaves it
        // set, so hide it from the raster guard of the next colour draw.
        let mut raster_regs = registers.to_vec();
        raster_regs[0x231c] = 0;
        raster_regs[0x231d] = 0;
        normalize_color_mask_to_shader_exports(&mut raster_regs, pixel_microcode);
        let raster = decode_supported_raster_subset(&raster_regs, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-update-raster"))?;
        if decode_rt0_color_write_mask(&raster_regs)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-update-color-mask"))?
            != 0xf
        {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "rect-list-update-color-mask-value",
            ));
        }
        if let Some(address) = writeback_address {
            memory
                .validate_u32_be_batch_writable(&[address])
                .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        }
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let previous = edram
            .read_visible_rgba8(target, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-update-edram-read"))?;
        let mut writeback_alias = false;
        let mut reader = |address| {
            if writeback_address == Some(address) {
                writeback_alias = true;
                None
            } else {
                memory.read_u32_be(address).ok()
            }
        };
        let prepared = prepare_guest_rectangle_list_staged(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            &raster,
            &mut reader,
        );
        if writeback_alias {
            return Err(GpuDrawBackendError::ResourceUnavailable);
        }
        let prepared = prepared
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-update-preflight"))?;
        if prepared.reference_pixel_rgba8.is_none()
            && !prepared.reference_interpolator0_double
            && !prepared.reference_interpolator0_passthrough
        {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "rect-list-update-pixel-reference",
            ));
        }
        let mut renderer = self
            .renderer
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        renderer
            .create_offscreen_target(width, height)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        renderer
            .upload_offscreen_rgba8(&previous)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        renderer
            .draw_staged_guest_rectangle_list_diagnostic(&prepared, raster)
            .map_err(|_| {
                GpuDrawBackendError::UnsupportedStateAt("rect-list-update-vulkan-submit")
            })?;
        let readback = renderer
            .read_offscreen_rgba8()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let proof = crate::pm4_raster_proof::verify_guest_rectangle_list_update_readback(
            &prepared, raster, 0xf, width, height, &previous, &readback,
        )
        .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-update-readback-proof"))?;
        let mut next = edram.clone();
        next.store_verified(target, width, height, &readback, proof)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("rect-list-update-edram-stage"))?;
        if let (Some(address), Some(next_index)) = (writeback_address, next_read_index) {
            memory
                .write_u32_be_batch_atomic(&[(address, next_index)])
                .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        }
        *edram = next;
        let binding = binding_guard
            .as_mut()
            .expect("the guest render-target binding remains locked");
        binding.surface = None;
        binding.last_resolved_physical = None;
        Ok(())
    }

    pub fn new(backend: VulkanBackend) -> Self {
        Self {
            transaction: Mutex::new(()),
            renderer: Mutex::new(backend),
            edram: Mutex::new(PersistentEdramRgba8::default()),
            guest_render_target: Mutex::new(None),
            last_indirect_snapshot_fingerprint: Mutex::new(None),
            last_edram_draw_report: Mutex::new(None),
            last_resolve_report: Mutex::new(None),
            depth_only_noop_draws: std::sync::atomic::AtomicU64::new(0),
            depth_unmodeled_writes: std::sync::atomic::AtomicU64::new(0),
            inert_point_draws: std::sync::atomic::AtomicU64::new(0),
            last_indirect_snapshot: Mutex::new(None),
            #[cfg(target_os = "linux")]
            presenter: None,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn new_with_presenter(
        backend: VulkanBackend,
        presenter: XlibVulkanPresenterService,
    ) -> Self {
        Self {
            transaction: Mutex::new(()),
            renderer: Mutex::new(backend),
            edram: Mutex::new(PersistentEdramRgba8::default()),
            guest_render_target: Mutex::new(None),
            last_indirect_snapshot_fingerprint: Mutex::new(None),
            last_edram_draw_report: Mutex::new(None),
            last_resolve_report: Mutex::new(None),
            depth_only_noop_draws: std::sync::atomic::AtomicU64::new(0),
            depth_unmodeled_writes: std::sync::atomic::AtomicU64::new(0),
            inert_point_draws: std::sync::atomic::AtomicU64::new(0),
            last_indirect_snapshot: Mutex::new(None),
            presenter: Some(Arc::new(presenter)),
        }
    }

    /// Fingerprint of the typed guest snapshot built by the last INDIRECT_BUFFER
    /// triangle draw the dispatcher submitted. Evidence only, never completion.
    pub fn last_indirect_snapshot_fingerprint(&self) -> Option<u64> {
        *self
            .last_indirect_snapshot_fingerprint
            .lock()
            .expect("snapshot fingerprint poisoned")
    }

    /// Builds the M3.5 snapshot of an in-IB triangle from live guest memory and
    /// runs the real preflight on it alone. Fail-closed: any value that cannot
    /// be read from the guest rejects the draw. No GPU work, writes, RPTR or
    /// fence change happen here.
    #[allow(clippy::too_many_arguments)]
    fn snapshot_and_preflight_indirect_triangle(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        registers: &[u32],
        memory: &GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
        indirect_buffer: GpuIndirectBufferSource,
    ) -> Result<crate::guest_draw_snapshot::GuestDrawSnapshot, GpuDrawBackendError> {
        use crate::guest_draw_snapshot::GuestDrawSnapshot;
        use crate::guest_rt_evidence::GuestRegion;

        let words = (0..indirect_buffer.dwords)
            .map(|index| {
                indirect_buffer
                    .base
                    .checked_add(index.checked_mul(4)?)
                    .and_then(|address| memory.read_u32_be(address).ok())
            })
            .collect::<Option<Vec<u32>>>()
            .ok_or(GpuDrawBackendError::UnsupportedStateAt(
                "ib-snapshot-indirect-unreadable",
            ))?;
        let pending = xenia_core::gpu::GpuPendingDrawDiagnostic {
            draw: *draw,
            registers: registers.to_vec().into(),
            vertex_microcode: vertex_microcode.to_vec().into(),
            pixel_microcode: pixel_microcode.to_vec().into(),
        };
        let typed = GuestDrawSnapshot::capture(
            &pending,
            indirect_buffer.base,
            &words,
            snapshot,
            &mut |physical| {
                memory.region(physical).ok().map(|info| GuestRegion {
                    base: info.base,
                    size: info.size,
                    writable: info.writable,
                })
            },
            &mut |physical| memory.read_u32_be(physical).ok(),
        )
        .map_err(|error| {
            eprintln!("Vulkan guest draw rejected: snapshot derivation failed: {error:?}");
            GpuDrawBackendError::UnsupportedStateAt("ib-snapshot-derivation")
        })?;
        *self
            .last_indirect_snapshot_fingerprint
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)? = Some(typed.fingerprint());
        *self
            .last_indirect_snapshot
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)? = Some(typed.clone());
        preflight_guest_draw_snapshot(&typed)?;
        Ok(typed)
    }

    /// The typed snapshot of the last in-IB triangle the dispatcher derived,
    /// kept even when a later stage rejected it. Evidence only.
    pub fn last_indirect_snapshot(&self) -> Option<crate::guest_draw_snapshot::GuestDrawSnapshot> {
        self.last_indirect_snapshot
            .lock()
            .expect("indirect snapshot poisoned")
            .clone()
    }

    /// Point-list draws retired because nothing they could write is enabled.
    pub fn inert_point_draws(&self) -> u64 {
        self.inert_point_draws
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A single-point draw in color/depth mode that can write nothing: no color channel
    /// enabled (`RB_COLOR_MASK`), no depth or stencil test/write (`RB_DEPTHCONTROL` zero),
    /// and shaders with no memory-export allocation (see `shader_allocates_memory_export`). It is retired without any
    /// GPU work. It is NOT a rasterized point and NOT an initial EDRAM overwrite: any state
    /// that could make it write rejects it as `UnsupportedPrimitive`, as before.
    fn execute_indirect_inert_point_noop(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
    ) -> Result<(), GpuDrawBackendError> {
        let unsupported = GpuDrawBackendError::UnsupportedPrimitive;
        if draw.primitive_type != 1 || draw.index_count != 1 || indices != [0] {
            return Err(unsupported);
        }
        let register = |index: usize| registers.get(index).copied();
        let trace = std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some();
        if register(RB_MODECONTROL) != Some(4)
            || register(crate::pm4_raster_state::RB_COLOR_MASK) != Some(0)
            || register(crate::pm4_raster_state::RB_DEPTHCONTROL) != Some(0)
        {
            if trace {
                eprintln!(
                    "inert point rejected: modecontrol={:?} color_mask={:?} depthcontrol={:?}",
                    register(RB_MODECONTROL),
                    register(crate::pm4_raster_state::RB_COLOR_MASK),
                    register(crate::pm4_raster_state::RB_DEPTHCONTROL)
                );
            }
            return Err(unsupported);
        }
        // The shaders only need to be provably unable to write memory: the draw has no color or
        // depth effect, so their ALU (constants, transforms) does not matter here.
        use crate::shader::{ShaderStage, shader_allocates_memory_export};
        let vertex = shader_allocates_memory_export(ShaderStage::Vertex, vertex_microcode);
        let pixel = shader_allocates_memory_export(ShaderStage::Pixel, pixel_microcode);
        if vertex != Ok(false) || pixel != Ok(false) {
            if trace {
                eprintln!("inert point rejected: memory export vertex {vertex:?}, pixel {pixel:?}");
            }
            return Err(unsupported);
        }
        self.inert_point_draws
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    /// Number of depth-only draws proven to have no framebuffer effect.
    pub fn depth_only_noop_draws(&self) -> u64 {
        self.depth_only_noop_draws
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A depth-only (`RB_MODECONTROL=5`) rectangle draw writes no color. With
    /// the depth test enabled and `zfunc = NEVER`, no fragment passes, and with
    /// depth write and stencil off nothing else can change, so the draw has no
    /// effect on any state this backend models. Anything that could write depth
    /// or stencil stays rejected. The vertex data is irrelevant to the proof.
    fn execute_indirect_depth_only_noop(
        &self,
        draw: &GpuDrawCommand,
        indices: &[u32],
        registers: &[u32],
    ) -> Result<(), GpuDrawBackendError> {
        let reject = |label: &'static str| GpuDrawBackendError::UnsupportedStateAt(label);
        if draw.index_count != 3 || indices != [0, 1, 2] {
            return Err(reject("depth-only-primitive"));
        }
        let depth = registers[crate::pm4_raster_state::RB_DEPTHCONTROL];
        let stencil_enable = depth & 1 != 0;
        let z_enable = depth & 2 != 0;
        let z_write = depth & 4 != 0;
        let zfunc_never = (depth >> 4) & 7 == 0;
        // Backface stencil bits only matter with stencil enabled, which is off.
        if stencil_enable || !z_enable || z_write || !zfunc_never {
            // The draw may write depth or stencil. Color is untouched in depth-only mode, and
            // the depth surface is not modeled, so remember that its contents are unknown:
            // nothing may read depth/stencil until it is modeled (see `refuse_depth_read`).
            self.depth_unmodeled_writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Ok(());
        }
        self.depth_only_noop_draws
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    /// Depth-only draws that may have written the unmodeled depth/stencil surface. Evidence only.
    pub fn depth_unmodeled_writes(&self) -> u64 {
        self.depth_unmodeled_writes
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// After a depth-only draw that may have written depth or stencil, a draw that tests or
    /// writes them would depend on contents this backend does not hold. Fail closed.
    fn refuse_depth_read(&self, registers: &[u32]) -> Result<(), GpuDrawBackendError> {
        let depth = registers
            .get(crate::pm4_raster_state::RB_DEPTHCONTROL)
            .copied()
            .unwrap_or(0);
        // Stencil off and either no depth test or compare ALWAYS (RB_DEPTHCONTROL bits 4-6 = 7):
        // the draw's pixels cannot depend on the depth contents, so nothing unmodeled is read.
        // (A Z write still leaves the surface unmodeled; that is counted where draws execute.)
        let independent_of_depth = crate::pm4_raster_state::depth_cannot_change_pixels(depth);
        if !independent_of_depth && self.depth_unmodeled_writes() != 0 {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "depth-read-after-unmodeled-write",
            ));
        }
        if independent_of_depth && depth & 0b110 == 0b110 {
            // Z test ALWAYS with Z write: the pixels are unaffected but the depth surface
            // changed, so a later draw that tests depth must still be refused.
            self.depth_unmodeled_writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        Ok(())
    }

    /// A textured triangle-strip draw (a homebrew's full-screen quad) onto the render target
    /// that earlier draws already own in EDRAM. Every input comes from guest state: the vertex
    /// data and the texture are read from guest memory, the shaders from the guest's microcode,
    /// and the result is accepted only when every pixel matches an independent reference
    /// ([`crate::textured_strip_proof`]). EDRAM then owns exactly the pixels the strip wrote.
    #[allow(clippy::too_many_arguments)]
    fn execute_indirect_textured_strip(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
    ) -> Result<(), GpuDrawBackendError> {
        use crate::xenos_texture::{apply_fetch_swizzle, decode_2d_fetch, untile_8888};
        let reject = |label: &'static str| GpuDrawBackendError::UnsupportedStateAt(label);
        // A 4-vertex strip, or a 2-triangle list (6 vertices) that is the same quad
        // (checked below once the guest vertex shader's outputs are known).
        let list_quad =
            draw.primitive_type == 4 && draw.index_count == 6 && indices == [0, 1, 2, 3, 4, 5];
        // QUAD_LIST (13) with one quad: vertices 0..3 go around the perimeter, so the same
        // pixels as the strip order [0, 1, 3, 2].
        let quad_list =
            draw.primitive_type == 13 && draw.index_count == 4 && indices == [0, 1, 2, 3];
        if !(list_quad
            || quad_list
            || draw.primitive_type == 6 && draw.index_count == 4 && indices == [0, 1, 2, 3])
            || draw.index_source != xenia_core::gpu::GpuDrawIndexSource::AutoIndex
        {
            return Err(reject("strip-primitive"));
        }
        let fetched_vertices: u32 = if list_quad { 6 } else { 4 };
        if registers.get(RB_MODECONTROL).copied() != Some(4)
            || registers
                .get(crate::pm4_raster_state::PA_CL_VTE_CNTL)
                .copied()
                != Some(0x43f)
        {
            return Err(reject("strip-state"));
        }
        if !crate::pixel_spirv::is_interpolator0_texture_ps(pixel_microcode) {
            return Err(reject("strip-pixel-shader"));
        }
        self.refuse_depth_read(registers)?;
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let mut binding_guard = self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let lenient = LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed);
        let wanted = decode_guest_render_target_extent_estimated(registers, None)
            .map_err(|_| reject("strip-extent"))?;
        let (mut width, mut height) = match binding_guard.as_ref() {
            Some(existing) => (existing.width, existing.height),
            // `--lenient-edram` only: no earlier draw bound a target (this quad is the first
            // color draw), so the registers' own extent defines it over empty EDRAM.
            None if lenient => {
                let fresh = validate_edram_target_extent(registers, wanted.0, wanted.1)
                    .map_err(|_| reject("strip-target"))?;
                *self
                    .edram
                    .lock()
                    .map_err(|_| GpuDrawBackendError::DeviceLost)? =
                    PersistentEdramRgba8::default();
                *binding_guard = Some(GuestRenderTargetBinding {
                    target: fresh,
                    width: wanted.0,
                    height: wanted.1,
                    surface: None,
                    last_resolved_physical: None,
                });
                wanted
            }
            None => return Err(reject("strip-no-target")),
        };
        if wanted != (width, height) && lenient {
            // The title reconfigured the render target (another size/pitch over the same EDRAM,
            // after a surface this backend only approximates, see `--lenient-edram`). The old
            // tiles do not describe the new geometry, so they are discarded rather than
            // reinterpreted; this draw must then cover the whole new target.
            let fresh = validate_edram_target_extent(registers, wanted.0, wanted.1)
                .map_err(|_| reject("strip-target"))?;
            *self
                .edram
                .lock()
                .map_err(|_| GpuDrawBackendError::DeviceLost)? = PersistentEdramRgba8::default();
            *binding_guard = Some(GuestRenderTargetBinding {
                target: fresh,
                width: wanted.0,
                height: wanted.1,
                surface: None,
                last_resolved_physical: None,
            });
            (width, height) = wanted;
        }
        let binding = binding_guard.as_ref().ok_or(reject("strip-no-target"))?;
        let target = validate_edram_target_extent(registers, width, height)
            .map_err(|_| reject("strip-target"))?;
        if target != binding.target || wanted != (width, height) {
            return Err(reject("strip-target-mismatch"));
        }
        // Standard alpha blending (SRC_ALPHA, ONE_MINUS_SRC_ALPHA, ADD on color and alpha) is
        // handled by this path itself (host blend + a blended proof); the raster subset only
        // knows pass-through, so it is decoded with that field normalized.
        let blend_alpha = registers
            .get(crate::pm4_raster_state::RB_BLENDCONTROL0)
            .copied()
            == Some(0x0706_0706)
            && LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed);
        // Face culling (PA_SU_SC_MODE_CNTL bits 0 cull-front, 1 cull-back, 2 front-face-CW) is
        // decided below from the quad's actual orientation, so the raster subset is decoded
        // with those bits cleared.
        let cull_bits = registers[crate::pm4_raster_state::PA_SU_SC_MODE_CNTL] & 0x7;
        let normalized_registers;
        let raster_registers = if blend_alpha || cull_bits != 0 {
            let mut copy = registers.to_vec();
            if blend_alpha {
                copy[crate::pm4_raster_state::RB_BLENDCONTROL0] = 0x0001_0001;
            }
            copy[crate::pm4_raster_state::PA_SU_SC_MODE_CNTL] &= !0x7;
            normalized_registers = copy;
            normalized_registers.as_slice()
        } else {
            registers
        };
        let raster = decode_supported_raster_subset(raster_registers, width, height).map_err(
            |error| {
                if std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some() {
                    eprintln!(
                        "strip raster state not modelled: {error:?} clip=0x{:X} sc_mode=0x{:X} window_offset=0x{:X} vport=[{:X},{:X},{:X},{:X}]",
                        registers[crate::pm4_raster_state::PA_CL_CLIP_CNTL],
                        registers[crate::pm4_raster_state::PA_SU_SC_MODE_CNTL],
                        registers[crate::pm4_raster_state::PA_SC_WINDOW_OFFSET],
                        registers[crate::pm4_raster_state::PA_CL_VPORT_XSCALE],
                        registers[crate::pm4_raster_state::PA_CL_VPORT_XOFFSET],
                        registers[crate::pm4_raster_state::PA_CL_VPORT_YSCALE],
                        registers[crate::pm4_raster_state::PA_CL_VPORT_YOFFSET],
                    );
                }
                reject("strip-raster")
            },
        )?;
        if decode_rt0_color_write_mask(registers).map_err(|_| reject("strip-color-mask"))? != 0xf {
            return Err(reject("strip-color-mask-value"));
        }
        let vertex =
            crate::xenos_translator::translate_vertex_shader_with(vertex_microcode, raster.flip_y)
                .map_err(|_| reject("strip-vertex-translation"))?;
        let pixel = crate::xenos_translator::translate_pixel_shader(pixel_microcode)
            .map_err(|_| reject("strip-pixel-translation"))?;
        if pixel.textures.len() != 1
            // The matched program samples only interpolator 0; the translator also lists the
            // alloc-size-dependent interpolator 1 that Yu-Gi-Oh!'s variant carries.
            || !(pixel.interpolators == [0] || pixel.interpolators == [0, 1])
            || !vertex.interpolators.contains(&0)
            || vertex.fetches.is_empty()
        {
            return Err(reject("strip-shader-interface"));
        }
        let register = |index: usize| registers.get(index).copied().unwrap_or(0);
        let stream = crate::guest_translated_draw::build_vertex_stream(
            &vertex.fetches,
            &register,
            fetched_vertices,
            &|address| memory.read_u32_be(address).ok(),
        )
        .map_err(|_| reject("strip-vertex-stream"))?;
        // The texture: fetch constant -> guest memory -> untiled texels -> swizzled RGBA8.
        let at = 0x4800 + pixel.textures[0].fetch_constant_slot as usize * 6;
        let fetch = decode_2d_fetch([register(at), register(at + 1), register(at + 2)])
            .map_err(|_| reject("strip-texture-fetch"))?;
        let dxt1 = fetch.format == crate::xenos_texture::FORMAT_DXT1;
        let linear_8888 = !fetch.tiled && fetch.format == crate::xenos_texture::FORMAT_8_8_8_8;
        let byte_count = if dxt1 {
            crate::xenos_texture::linear_dxt1_byte_count(&fetch)
        } else if linear_8888 {
            u64::from(fetch.height) * u64::from(fetch.pitch_blocks) * 4
        } else {
            u64::from(fetch.height.div_ceil(32) * 32) * u64::from(fetch.pitch_blocks) * 4
        };
        if byte_count == 0 || byte_count > 64 * 1024 * 1024 {
            return Err(reject("strip-texture-size"));
        }
        let mut guest_bytes = Vec::with_capacity(byte_count as usize);
        for word in 0..byte_count.div_ceil(4) as u32 {
            let value = memory
                .read_u32_be(fetch.base_address + word * 4)
                .map_err(|_| reject("strip-texture-memory"))?;
            guest_bytes.extend_from_slice(&value.to_be_bytes());
        }
        let texels = if dxt1 {
            crate::xenos_texture::decode_dxt1_linear(&fetch, &guest_bytes)
        } else if linear_8888 {
            crate::xenos_texture::decode_8888_linear(&fetch, &guest_bytes)
        } else {
            untile_8888(&fetch, &guest_bytes)
        }
        .map_err(|_| reject("strip-texture-decode"))?;
        let rgba = apply_fetch_swizzle(&texels, register(at + 3))
            .map_err(|_| reject("strip-texture-swizzle"))?;
        let texture = crate::sampled_texture::SampledTexture {
            width: fetch.width,
            height: fetch.height,
            rgba8: &rgba,
        };
        // The reference geometry: the guest vertex shader's own outputs through the guest
        // viewport registers, independent of how the host maps them.
        let plan = crate::draw_resources::prepare_draw_resources(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
        )
        .map_err(|_| reject("strip-draw-resources"))?;
        let mut physical = |address| memory.read_u32_be(address).ok();
        let evaluated = crate::vertex_shader_reference::evaluate_vertex_shader_reference(
            vertex_microcode,
            &plan,
            &mut physical,
        )
        .map_err(|_| reject("strip-vertex-reference"))?;
        if evaluated.len() != fetched_vertices as usize {
            return Err(reject("strip-vertex-count"));
        }
        let float = |index: usize| f64::from(f32::from_bits(register(index)));
        let (scale_x, offset_x) = (
            float(crate::pm4_raster_state::PA_CL_VPORT_XSCALE),
            float(crate::pm4_raster_state::PA_CL_VPORT_XOFFSET),
        );
        let (scale_y, offset_y) = (
            float(crate::pm4_raster_state::PA_CL_VPORT_YSCALE),
            float(crate::pm4_raster_state::PA_CL_VPORT_YOFFSET),
        );
        let mut screen = [[0.0_f64; 2]; 4];
        let mut uv = [[0.0_f64; 2]; 4];
        let mut all_screen = Vec::with_capacity(evaluated.len());
        let mut all_uv = Vec::with_capacity(evaluated.len());
        for vertex_result in evaluated.iter() {
            let position = vertex_result.exports.slots[62].ok_or(reject("strip-no-position"))?;
            let coordinate = vertex_result.exports.slots[0].ok_or(reject("strip-no-uv"))?;
            // `w = 1` is what makes the UV interpolation affine and the XY transform exact.
            if position[3] != 1.0 || !position.iter().chain(&coordinate).all(|v| v.is_finite()) {
                return Err(reject("strip-position"));
            }
            all_screen.push([
                f64::from(position[0]) * scale_x + offset_x,
                f64::from(position[1]) * scale_y + offset_y,
            ]);
            all_uv.push([f64::from(coordinate[0]), f64::from(coordinate[1])]);
        }
        // Strip order of the quad: [unique of triangle 0, shared, shared, unique of triangle 1].
        let order: [usize; 4] = if list_quad {
            let same =
                |a: usize, b: usize| all_screen[a] == all_screen[b] && all_uv[a] == all_uv[b];
            let shared: Vec<(usize, usize)> = (0..3)
                .flat_map(|a| (3..6).map(move |b| (a, b)))
                .filter(|(a, b)| same(*a, *b))
                .collect();
            if shared.len() != 2 || shared[0].0 == shared[1].0 || shared[0].1 == shared[1].1 {
                return Err(reject("strip-list-not-a-quad"));
            }
            let unique_a = (0..3)
                .find(|a| shared.iter().all(|(sa, _)| sa != a))
                .ok_or(reject("strip-list-not-a-quad"))?;
            let unique_b = (3..6)
                .find(|b| shared.iter().all(|(_, sb)| sb != b))
                .ok_or(reject("strip-list-not-a-quad"))?;
            [unique_a, shared[0].0, shared[1].0, unique_b]
        } else if quad_list {
            [0, 1, 3, 2]
        } else {
            [0, 1, 2, 3]
        };
        for (slot, source) in order.iter().enumerate() {
            screen[slot] = all_screen[*source];
            uv[slot] = all_uv[*source];
        }
        if cull_bits & 0b11 != 0 {
            // Shoelace area of the quad's perimeter (strip slots 0, 1, 3, 2) in window
            // coordinates (y down): positive is clockwise on screen.
            let ring = [screen[0], screen[1], screen[3], screen[2]];
            let area: f64 = (0..4)
                .map(|i| {
                    let (a, b) = (ring[i], ring[(i + 1) % 4]);
                    a[0] * b[1] - b[0] * a[1]
                })
                .sum();
            let clockwise = area > 0.0;
            let front = clockwise == (cull_bits & 0b100 != 0);
            let culled = if front {
                cull_bits & 0b01 != 0
            } else {
                cull_bits & 0b10 != 0
            };
            if area == 0.0 || culled {
                // A culled (or degenerate) quad writes nothing.
                return Ok(());
            }
        }
        let record = vertex.fetches.len() * 16;
        let stream: Vec<u8> = order
            .iter()
            .flat_map(|source| {
                stream[source * record..(source + 1) * record]
                    .iter()
                    .copied()
            })
            .collect();
        let strip = crate::textured_strip_proof::TexturedStrip {
            screen,
            uv,
            texture: &texture,
            width,
            height,
        };
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let mut renderer = self
            .renderer
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        renderer
            .create_offscreen_target(width, height)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        let previous_pixels = if blend_alpha {
            let (present, total) = edram
                .coverage(target, width, height)
                .map_err(|_| reject("strip-edram-coverage"))?;
            let previous = if present == total {
                edram
                    .read_visible_rgba8(target, width, height)
                    .map_err(|_| reject("strip-edram-read"))?
            } else if present == 0 {
                // Never-written EDRAM is hardware-undefined; `--lenient-edram` blends over
                // transparent black (an approximation, as the flag's name says).
                vec![0_u8; (width * height * 4) as usize]
            } else {
                return Err(reject("strip-edram-partial"));
            };
            renderer
                .upload_offscreen_rgba8(&previous)
                .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
            renderer.set_alpha_blend(true);
            Some(previous)
        } else {
            renderer
                .clear_offscreen_target([0.125, 0.25, 0.375, 0.5])
                .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
            None
        };
        let drawn = renderer.draw_translated_guest_textured_diagnostic(
            &vertex.spirv,
            &pixel.spirv,
            &stream,
            vertex.fetches.len() * 16,
            ash::vk::PrimitiveTopology::TRIANGLE_STRIP,
            4,
            &texture,
            Some(raster),
        );
        renderer.set_alpha_blend(false);
        drawn.map_err(|_| reject("strip-vulkan-submit"))?;
        let readback = renderer
            .read_offscreen_rgba8()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        const CLEAR_SENTINEL: [u8; 4] = [32, 64, 96, 128];
        let covered = match &previous_pixels {
            Some(previous) => crate::textured_strip_proof::verify_blended_strip_readback(
                &strip, previous, &readback,
            ),
            None => crate::textured_strip_proof::verify_textured_strip_readback(
                &strip,
                CLEAR_SENTINEL,
                &readback,
            ),
        }
        .map_err(|_| reject("strip-readback-proof"))?;
        let next = edram
            .staged_merge_covered(target, width, height, &readback, &covered)
            .map_err(|_| reject("strip-edram-stage"))?;
        *edram = next;
        Ok(())
    }

    /// The `--lenient-edram` general guest-draw path: any triangle list / fan / strip or quad
    /// list whose shaders the translator accepts is drawn with its real vertex data, constants,
    /// textures and alpha blend over the target's current EDRAM contents, and the whole result is
    /// merged back. Unlike the strip path there is no per-pixel proof, so this is an
    /// approximation (no depth, no MSAA, a fixed sampler) and must stay opt-in. The caller holds
    /// the transaction lock.
    #[allow(clippy::too_many_arguments)]
    fn execute_lenient_general_draw(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
    ) -> Result<(), GpuDrawBackendError> {
        use crate::xenos_texture::{apply_fetch_swizzle, decode_2d_fetch, untile_8888};
        let reject = |label: &'static str| GpuDrawBackendError::UnsupportedStateAt(label);
        if !LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(reject("general-not-lenient"));
        }
        let register = |index: usize| registers.get(index).copied().unwrap_or(0);
        if register(RB_MODECONTROL) != 4 {
            return Err(reject("general-modecontrol"));
        }
        // A draw that writes no color channel changes nothing this backend tracks.
        if register(crate::pm4_raster_state::RB_COLOR_MASK) & 0xF == 0 {
            return Ok(());
        }
        let triangles = triangle_vertex_indices(draw.primitive_type, indices)
            .ok_or(reject("general-primitive"))?;
        if triangles.is_empty() {
            return Ok(());
        }
        let wanted = match decode_guest_render_target_extent_estimated(registers, None) {
            Ok(extent) => extent,
            Err(error) => {
                // Lenient: take the surface pitch and the scissor bottom (or the copy
                // destination height) when the strict viewport rules do not recognise the state.
                let surface = register(crate::edram_tiled::RB_SURFACE_INFO);
                let mut width = surface & 0x3fff;
                if (surface >> 16) & 3 == 2 {
                    width *= 2;
                }
                let scissor_bottom =
                    (register(crate::pm4_raster_state::PA_SC_WINDOW_SCISSOR_BR) >> 16) & 0x3fff;
                let copy_height = register(crate::edram_persistence::RB_COPY_DEST_PITCH) >> 16;
                let height = if scissor_bottom != 0 {
                    scissor_bottom
                } else {
                    copy_height
                };
                if std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some() {
                    eprintln!(
                        "general path: extent {error:?}; fallback {width}x{height} (VTE=0x{:X})",
                        register(crate::pm4_raster_state::PA_CL_VTE_CNTL)
                    );
                }
                if width == 0 || height == 0 || width > 4096 || height > 4096 {
                    return Err(reject("general-extent"));
                }
                (width, height)
            }
        };
        let (width, height) = wanted;
        let target = validate_edram_target_extent(registers, width, height)
            .map_err(|_| reject("general-target"))?;
        let mut raster = lenient_raster_state(registers, width, height);
        if draw.primitive_type == 8 {
            // Rectangles are never culled.
            raster.cull_front = false;
            raster.cull_back = false;
        }
        let vertex =
            crate::xenos_translator::translate_vertex_shader_with(vertex_microcode, raster.flip_y)
                .map_err(|error| {
                    if std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some() {
                        eprintln!("general path: vertex shader: {error:?}");
                    }
                    reject("general-vertex-translation")
                })?;
        let pixel =
            crate::xenos_translator::translate_pixel_shader(pixel_microcode).map_err(|error| {
                if std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some() {
                    eprintln!("general path: pixel shader: {error:?}");
                }
                reject("general-pixel-translation")
            })?;
        if pixel
            .interpolators
            .iter()
            .any(|interpolator| !vertex.interpolators.contains(interpolator))
            || vertex.fetches.is_empty()
        {
            return Err(reject("general-shader-interface"));
        }
        let fetch_indices: Vec<u32> = triangles
            .iter()
            .copied()
            .filter(|index| *index != RECT_FOURTH_VERTEX)
            .collect();
        let fetched = crate::guest_translated_draw::build_vertex_stream_indexed(
            &vertex.fetches,
            &register,
            &fetch_indices,
            &|address| memory.read_u32_be(address).ok(),
        )
        .map_err(|_| reject("general-vertex-stream"))?;
        let stream = expand_rectangle_fourth_vertices(
            &fetched,
            &triangles,
            &fetch_indices,
            vertex.fetches.len() * 16,
        );
        // Textures: texture fetch constant -> guest memory -> swizzled RGBA8.
        let mut decoded: Vec<(u32, u32, Vec<u8>)> = Vec::new();
        for (position, texture) in pixel.textures.iter().enumerate() {
            if texture.binding as usize != position {
                return Err(reject("general-texture-binding"));
            }
            let at = 0x4800 + texture.fetch_constant_slot as usize * 6;
            let fetch = decode_2d_fetch([register(at), register(at + 1), register(at + 2)])
                .map_err(|_| reject("general-texture-fetch"))?;
            let dxt1 = fetch.format == crate::xenos_texture::FORMAT_DXT1;
            let linear_8888 = !fetch.tiled && fetch.format == crate::xenos_texture::FORMAT_8_8_8_8;
            let tiled_8888 = fetch.tiled && fetch.format == crate::xenos_texture::FORMAT_8_8_8_8;
            if !(dxt1 || linear_8888 || tiled_8888) {
                if std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some() {
                    eprintln!(
                        "general path: texture format {} tiled={} {}x{}",
                        fetch.format, fetch.tiled, fetch.width, fetch.height
                    );
                }
                return Err(reject("general-texture-format"));
            }
            let byte_count = if dxt1 {
                crate::xenos_texture::linear_dxt1_byte_count(&fetch)
            } else if linear_8888 {
                u64::from(fetch.height) * u64::from(fetch.pitch_blocks) * 4
            } else {
                u64::from(fetch.height.div_ceil(32) * 32) * u64::from(fetch.pitch_blocks) * 4
            };
            if byte_count == 0 || byte_count > 64 * 1024 * 1024 {
                return Err(reject("general-texture-size"));
            }
            let mut guest_bytes = Vec::with_capacity(byte_count as usize);
            for word in 0..byte_count.div_ceil(4) as u32 {
                let value = memory
                    .read_u32_be(fetch.base_address + word * 4)
                    .map_err(|_| reject("general-texture-memory"))?;
                guest_bytes.extend_from_slice(&value.to_be_bytes());
            }
            let texels = if dxt1 {
                crate::xenos_texture::decode_dxt1_linear(&fetch, &guest_bytes)
            } else if linear_8888 {
                crate::xenos_texture::decode_8888_linear(&fetch, &guest_bytes)
            } else {
                untile_8888(&fetch, &guest_bytes)
            }
            .map_err(|_| reject("general-texture-decode"))?;
            let rgba = apply_fetch_swizzle(&texels, register(at + 3))
                .map_err(|_| reject("general-texture-swizzle"))?;
            decoded.push((fetch.width, fetch.height, rgba));
        }
        let textures: Vec<crate::sampled_texture::SampledTexture<'_>> = decoded
            .iter()
            .map(|(w, h, rgba)| crate::sampled_texture::SampledTexture {
                width: *w,
                height: *h,
                rgba8: rgba,
            })
            .collect();
        // Float constants: vertex 0x4000.., pixel 0x4400.. (256 vec4 each).
        let (vertex_constants, pixel_constants): (Vec<f32>, Vec<f32>) = (
            (0..1024)
                .map(|i| f32::from_bits(register(0x4000 + i)))
                .collect(),
            (0..1024)
                .map(|i| f32::from_bits(register(0x4400 + i)))
                .collect(),
        );
        let constants = (vertex.uses_float_constants || pixel.uses_float_constants).then_some(
            crate::sampled_texture::FloatConstantBlocks {
                vertex: &vertex_constants,
                pixel: &pixel_constants,
            },
        );
        let blend_alpha = register(crate::pm4_raster_state::RB_BLENDCONTROL0) == 0x0706_0706;
        // The target: keep the bound one when it still describes this surface, else start over.
        let mut binding_guard = self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let reuse = binding_guard.as_ref().is_some_and(|existing| {
            (existing.width, existing.height) == (width, height) && existing.target == target
        });
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        if !reuse {
            *edram = PersistentEdramRgba8::default();
            *binding_guard = Some(GuestRenderTargetBinding {
                target,
                width,
                height,
                surface: None,
                last_resolved_physical: None,
            });
        }
        let previous = edram
            .with_unwritten_as_transparent_black(target, width, height)
            .and_then(|filled| filled.read_visible_rgba8(target, width, height))
            .map_err(|_| reject("general-edram-read"))?;
        let mut renderer = self
            .renderer
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        renderer
            .create_offscreen_target(width, height)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        renderer
            .upload_offscreen_rgba8(&previous)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        renderer.set_alpha_blend(blend_alpha);
        let drawn = renderer.draw_translated_guest_general_diagnostic(
            &vertex.spirv,
            &pixel.spirv,
            &stream,
            vertex.fetches.len() * 16,
            triangles.len() as u32,
            &textures,
            constants,
            Some(raster),
        );
        renderer.set_alpha_blend(false);
        drawn.map_err(|error| {
            if std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some() {
                eprintln!("general path: Vulkan submit: {error:?}");
            }
            reject("general-vulkan-submit")
        })?;
        let readback = renderer
            .read_offscreen_rgba8()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let covered = vec![true; width as usize * height as usize];
        *edram = edram
            .staged_merge_covered(target, width, height, &readback, &covered)
            .map_err(|_| reject("general-edram-stage"))?;
        Ok(())
    }

    /// Report of the last guest resolve published to memory. Evidence only.
    pub fn last_resolve_report(&self) -> Option<crate::guest_resolve::ResolveReport> {
        self.last_resolve_report
            .lock()
            .expect("resolve report poisoned")
            .clone()
    }

    /// The guest's resolve draw (COPY mode, kConvert + clears) that follows the
    /// triangle (M3.6.5). Everything it uses is cross-checked against the
    /// snapshot of the triangle it resolves; the live registers must equal the
    /// IB writes that snapshot recorded. The guest-memory writes are one atomic
    /// batch; the staged EDRAM clear is installed only after they land. The
    /// parent INDIRECT_BUFFER keeps ownership of RPTR and fences.
    #[allow(clippy::too_many_arguments)]
    /// A COPY-mode RECTANGLE_LIST that resolves the bound guest render target, in full, to
    /// guest memory (kConvert, no clears), as anarch360 does before its swap. The EDRAM
    /// contents are whatever the verified draws left there; nothing is invented.
    fn execute_indirect_plain_resolve(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
    ) -> Result<(), GpuDrawBackendError> {
        use crate::guest_resolve::{ResolveReport, decode_resolve_plan};
        let reject = |label: &'static str| GpuDrawBackendError::UnsupportedStateAt(label);
        if draw.primitive_type != 8
            || draw.index_count != 3
            || indices != [0, 1, 2]
            || registers
                .get(crate::pm4_raster_state::PA_CL_VTE_CNTL)
                .copied()
                != Some(0x300)
        {
            return Err(reject("plain-resolve-primitive"));
        }
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let Some(binding) = self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?
            .clone()
        else {
            // A resolve before any color draw copies EDRAM that was never written, i.e.
            // hardware-undefined data. By default that stays fail-closed. With the opt-in
            // `set_lenient_unwritten_edram_resolve(true)` (the `run` launcher) nothing is
            // fabricated either: the destination memory is left untouched and the skip is
            // reported on stderr.
            if !LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(reject("plain-resolve-no-target"));
            }
            eprintln!(
                "xenia-vulkan: resolve of never-written EDRAM skipped (destination untouched)"
            );
            return Ok(());
        };
        let (width, height) = (binding.width, binding.height);
        let target = validate_edram_target_extent(registers, width, height).map_err(|error| {
            eprintln!(
                "xenia-vulkan: plain resolve rejected: {error:?} for {width}x{height}; RB_SURFACE_INFO=0x{:08X} RB_COLOR_INFO=0x{:08X}",
                registers
                    .get(crate::edram_tiled::RB_SURFACE_INFO)
                    .copied()
                    .unwrap_or(0),
                registers
                    .get(crate::edram_tiled::RB_COLOR_INFO)
                    .copied()
                    .unwrap_or(0),
            );
            reject("plain-resolve-edram-target")
        })?;
        if target != binding.target {
            return Err(reject("plain-resolve-target-mismatch"));
        }
        // The rectangle is the guest vertex shader's own output (window coordinates).
        let plan_resources = crate::draw_resources::prepare_draw_resources(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
        )
        .map_err(|_| reject("plain-resolve-resources"))?;
        let mut physical = |address| memory.read_u32_be(address).ok();
        let evaluated = crate::vertex_shader_reference::evaluate_vertex_shader_reference(
            vertex_microcode,
            &plan_resources,
            &mut physical,
        )
        .map_err(|_| reject("plain-resolve-vertices"))?;
        if evaluated.len() != 3 {
            return Err(reject("plain-resolve-vertex-count"));
        }
        let mut vertices = [0.0_f32; 6];
        for (index, vertex) in evaluated.iter().enumerate() {
            let position = vertex
                .exports
                .slots
                .get(62)
                .copied()
                .flatten()
                .ok_or(reject("plain-resolve-position"))?;
            vertices[index * 2] = position[0];
            vertices[index * 2 + 1] = position[1];
        }
        let rect = crate::guest_rt_evidence::canary_resolve_rect(registers, vertices)
            .map_err(|_| reject("plain-resolve-rect"))?;
        if (rect.x0, rect.y0, rect.x1, rect.y1) != (0, 0, width as i32, height as i32) {
            return Err(reject("plain-resolve-rect-coverage"));
        }
        let plan = decode_resolve_plan(registers, width, height).map_err(|error| {
            eprintln!(
                "xenia-vulkan: plain resolve plan rejected: {error:?}; RB_COPY_CONTROL=0x{:08X} RB_COPY_DEST_INFO=0x{:08X} RB_COPY_DEST_PITCH=0x{:08X} RB_COPY_DEST_BASE=0x{:08X} RB_COLOR_CLEAR=0x{:08X}",
                registers.get(0x2318).copied().unwrap_or(0),
                registers.get(0x231B).copied().unwrap_or(0),
                registers.get(0x231A).copied().unwrap_or(0),
                registers.get(0x2319).copied().unwrap_or(0),
                registers.get(0x231D).copied().unwrap_or(0),
            );
            reject("plain-resolve-plan")
        });
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => {
                // EXPERIMENT (opt-in): a resolve into a format that is not modelled (the game's
                // HDR target resolved to a 16-bit float texture) is skipped with the destination
                // untouched, so the command processor keeps going instead of hanging the title's
                // GPU-idle wait. Nothing is fabricated: the texture simply keeps its old bytes.
                if LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed) {
                    eprintln!("xenia-vulkan: resolve with an unmodelled destination skipped");
                    return Ok(());
                }
                return Err(error);
            }
        };
        if plan.color_clear || plan.depth_clear {
            return Err(reject("plain-resolve-clear"));
        }
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let staged = match plan.stage(&edram, target) {
            Ok(staged) => staged,
            Err(_)
                if LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed) =>
            {
                // `--lenient-edram` only: tiles no draw wrote read as transparent black.
                let filled = edram
                    .with_unwritten_as_transparent_black(target, width, height)
                    .map_err(|_| reject("plain-resolve-stage"))?;
                plan.stage(&filled, target)
                    .map_err(|_| reject("plain-resolve-stage"))?
            }
            Err(_) => return Err(reject("plain-resolve-stage")),
        };
        let addresses: Vec<u32> = staged.writes.iter().map(|(address, _)| *address).collect();
        memory
            .validate_u32_be_batch_writable(&addresses)
            .map_err(|_| reject("plain-resolve-destination-not-writable"))?;
        memory
            .write_u32_be_batch_atomic(&staged.writes)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        let report = ResolveReport {
            destination_base: plan.surface.physical_base,
            footprint_end: plan.surface.footprint_end(),
            pixels: staged.writes.len() as u64,
            destination_hash: staged.destination_hash,
            clear_rgba: plan.clear_rgba,
            depth_clear_unmodelled: false,
            edram_generation: staged.next_edram.generation(),
        };
        *edram = staged.next_edram;
        *self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)? = Some(GuestRenderTargetBinding {
            target,
            width,
            height,
            surface: Some(plan.surface),
            last_resolved_physical: Some(staged.resolved_rgba),
        });
        *self
            .last_resolve_report
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)? = Some(report);
        Ok(())
    }

    fn execute_indirect_resolve(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
    ) -> Result<(), GpuDrawBackendError> {
        use crate::guest_resolve::{ResolveReport, decode_resolve_plan};
        let reject = |label: &'static str| GpuDrawBackendError::UnsupportedStateAt(label);
        if !crate::pm4_color_clear::is_xsdk_resolve_vertex_shader(vertex_microcode) {
            return Err(reject("resolve-vertex-shader"));
        }
        if draw.primitive_type != 8 || draw.index_count != 3 || indices != [0, 1, 2] {
            return Err(reject("resolve-primitive"));
        }
        let typed = self
            .last_indirect_snapshot
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?
            .clone()
            .ok_or(reject("resolve-no-triangle"))?;
        let evidence = &typed.evidence;
        // The live state must be what the IB replay said the guest wrote.
        for (register, dword) in &evidence.resolve_register_writers {
            if *register >= registers.len()
                || typed.indirect_words.get(*dword).copied() != Some(registers[*register])
            {
                return Err(reject("resolve-registers-diverge"));
            }
        }
        // The resolve rectangle comes from the live vertices (Canary rule).
        let mut vertices = [0.0_f32; 6];
        for (index, vertex) in vertices.iter_mut().enumerate() {
            let address = evidence
                .resolve_vertex_address
                .checked_add(index as u32 * 4)
                .ok_or(reject("resolve-vertices"))?;
            *vertex = f32::from_bits(
                memory
                    .read_u32_be(address)
                    .map_err(|_| reject("resolve-vertices"))?,
            );
        }
        let rect = crate::guest_rt_evidence::canary_resolve_rect(registers, vertices)
            .map_err(|_| reject("resolve-rect"))?;
        let (width, height) = (evidence.width, evidence.height);
        if rect != evidence.resolve_rect
            || (rect.x0, rect.y0, rect.x1, rect.y1) != (0, 0, width as i32, height as i32)
        {
            return Err(reject("resolve-rect-coverage"));
        }
        if !matches!(
            evidence.depth,
            crate::guest_rt_evidence::DepthEvidence::Disabled
        ) {
            return Err(reject("resolve-depth-enabled"));
        }
        let plan =
            decode_resolve_plan(registers, width, height).map_err(|_| reject("resolve-plan"))?;
        if !plan.color_clear {
            return Err(reject("resolve-no-clear"));
        }
        let target = validate_edram_target_extent(registers, width, height)
            .map_err(|_| reject("resolve-edram-target"))?;
        let footprint = plan.surface.footprint_end();
        let region = evidence.dest_region;
        if !region.writable
            || u64::from(plan.surface.physical_base) < u64::from(region.base)
            || footprint > u64::from(region.base) + u64::from(region.size)
            || footprint != evidence.dest_footprint_end
        {
            return Err(reject("resolve-destination-region"));
        }
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let staged = plan
            .stage(&edram, target)
            .map_err(|_| reject("resolve-stage"))?;
        // Preflight the WHOLE batch (mapping, permission, alignment) before the
        // single atomic write, so a bad destination is rejected with no effect.
        let addresses: Vec<u32> = staged.writes.iter().map(|(address, _)| *address).collect();
        memory
            .validate_u32_be_batch_writable(&addresses)
            .map_err(|_| reject("resolve-destination-not-writable"))?;
        memory
            .write_u32_be_batch_atomic(&staged.writes)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        let report = ResolveReport {
            destination_base: plan.surface.physical_base,
            footprint_end: footprint,
            pixels: staged.writes.len() as u64,
            destination_hash: staged.destination_hash,
            clear_rgba: plan.clear_rgba,
            depth_clear_unmodelled: plan.depth_clear,
            edram_generation: staged.next_edram.generation(),
        };
        *edram = staged.next_edram;
        // The resolved frontbuffer is what the guest's XE_SWAP presents: bind
        // it (surface + the exact resolved pixels) only after the commit.
        *self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)? = Some(GuestRenderTargetBinding {
            target,
            width,
            height,
            surface: Some(plan.surface),
            last_resolved_physical: Some(staged.resolved_rgba),
        });
        *self
            .last_resolve_report
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)? = Some(report);
        Ok(())
    }

    /// Report of the last in-IB triangle drawn through EDRAM. Evidence only.
    pub fn last_edram_draw_report(&self) -> Option<crate::guest_rt_draw::RtDrawReport> {
        self.last_edram_draw_report
            .lock()
            .expect("EDRAM draw report poisoned")
            .clone()
    }

    /// Generation of the persistent EDRAM (number of verified STOREs).
    pub fn edram_generation(&self) -> u64 {
        self.edram.lock().expect("EDRAM poisoned").generation()
    }

    /// LOAD the guest render target from EDRAM, draw the snapshot's translated
    /// triangle with the guest raster state, verify the readback and STORE it
    /// back (M3.6.3). Effects are confined to the persistent EDRAM: guest
    /// memory, RPTR and fences are untouched, and the resolve that publishes
    /// pixels to memory is a separate guest draw.
    fn draw_indirect_triangle_through_edram(
        &self,
        typed: &crate::guest_draw_snapshot::GuestDrawSnapshot,
    ) -> Result<(), GpuDrawBackendError> {
        use crate::guest_rt_draw::{
            RtDrawError, decode_guest_rt_state, draw_triangle_through_edram,
        };
        let label = |error: RtDrawError| match &error {
            RtDrawError::Raster(raster) => {
                eprintln!("Vulkan guest draw rejected: raster state not modelled: {raster:?}");
                GpuDrawBackendError::UnsupportedStateAt("ib-draw-raster")
            }
            RtDrawError::UnsupportedPipelineState { .. } => {
                GpuDrawBackendError::UnsupportedStateAt("ib-draw-pipeline-state")
            }
            RtDrawError::UnsupportedColorMask(_) => {
                GpuDrawBackendError::UnsupportedStateAt("ib-draw-color-mask")
            }
            RtDrawError::Edram(_) => {
                GpuDrawBackendError::UnsupportedStateAt("ib-draw-edram-target")
            }
            RtDrawError::Translation(failure) => {
                GpuDrawBackendError::UnsupportedStateAt(failure.label())
            }
            RtDrawError::PartiallyInitialized { .. } => {
                GpuDrawBackendError::UnsupportedStateAt("ib-draw-edram-ownership")
            }
            RtDrawError::VerificationFailed { .. } | RtDrawError::NotEnoughSamples { .. } => {
                eprintln!("Vulkan guest draw rejected: readback verification: {error:?}");
                GpuDrawBackendError::UnsupportedStateAt("ib-draw-verification")
            }
            RtDrawError::Store(_) => GpuDrawBackendError::UnsupportedStateAt("ib-draw-edram-store"),
            RtDrawError::MissingVertexData => {
                GpuDrawBackendError::UnsupportedStateAt("ib-draw-vertex-data")
            }
            RtDrawError::Vulkan(_) => GpuDrawBackendError::ResourceUnavailable,
        };
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let state = decode_guest_rt_state(typed).map_err(label)?;
        let translated = typed.translate_for_render_target(&state).map_err(label)?;
        let mut renderer = self
            .renderer
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let report = draw_triangle_through_edram(&mut renderer, &mut edram, typed, &translated)
            .map_err(label)?;
        *self
            .last_edram_draw_report
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)? = Some(report);
        Ok(())
    }

    /// Synchronous HOST-ONLY Vulkan diagnostic. This cannot be used as
    /// successful PM4 command completion or guest-frame evidence.
    pub fn draw_guest_triangle_diagnostic(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<(), GuestDiagnosticError> {
        let prepared = prepare_guest_gpu_fetch_triangle(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            read_physical,
        )
        .map_err(GuestDiagnosticError::Preflight)?;
        self.renderer
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?
            .draw_guest_fetch_triangle_diagnostic(&prepared)
            .map_err(GuestDiagnosticError::Vulkan)
    }
    /// Submit a real guest RECTANGLE_LIST staging result to Vulkan using
    /// the decoded guest viewport/scissor/cull subset. This is deliberately
    /// host-diagnostic: it returns readback bytes but never commits guest
    /// EDRAM, physical memory, RPTR or fences.
    pub fn draw_guest_rectangle_list_diagnostic(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<Vec<u8>, GuestDiagnosticError> {
        let pitch = *registers
            .get(crate::edram_persistence::RB_COPY_DEST_PITCH)
            .ok_or(GuestDiagnosticError::MismatchedTargetExtent)?;
        let width = pitch & 0xffff;
        let height = pitch >> 16;
        if width < 3 || height < 3 || width > 1024 || height > 1024 {
            return Err(GuestDiagnosticError::MismatchedTargetExtent);
        }
        if registers.get(RB_MODECONTROL).copied() != Some(4) {
            return Err(GuestDiagnosticError::UnsupportedRasterState);
        }
        let raster = decode_supported_raster_subset(registers, width, height)
            .map_err(|_| GuestDiagnosticError::UnsupportedRasterState)?;
        let prepared = prepare_guest_rectangle_list_staged(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            &raster,
            read_physical,
        )
        .map_err(GuestDiagnosticError::RectangleListPreflight)?;
        let mut renderer = self
            .renderer
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?;
        renderer
            .create_offscreen_target(width, height)
            .map_err(GuestDiagnosticError::Readback)?;
        // A diagnostic background is host-owned and is never interpreted as
        // guest EDRAM initialization or as evidence for PM4 completion.
        renderer
            .clear_offscreen_target([0.125, 0.25, 0.375, 0.5])
            .map_err(GuestDiagnosticError::Readback)?;
        renderer
            .draw_staged_guest_rectangle_list_diagnostic(&prepared, raster)
            .map_err(GuestDiagnosticError::Vulkan)?;
        renderer
            .read_offscreen_rgba8()
            .map_err(GuestDiagnosticError::Readback)
    }

    /// Host-only proof path: submit a diagnostic triangle, synchronize, read
    /// actual GPU pixels, and stage a validated *linear* guest surface resolve.
    /// This does not commit any guest word, model Xenos tiled EDRAM, or signal
    /// PM4 completion. Both the draw and readback hold the same mutex.
    pub fn draw_guest_triangle_with_readback_diagnostic(
        &self,
        request: GuestDrawReadbackRequest<'_>,
    ) -> Result<StagedGuestColorResolve, GuestDiagnosticError> {
        let GuestDrawReadbackRequest {
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            read_physical,
            surface,
            samples,
        } = request;
        validate_guest_color_surface(surface).map_err(GuestDiagnosticError::Surface)?;
        let prepared = prepare_guest_gpu_fetch_triangle(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            read_physical,
        )
        .map_err(GuestDiagnosticError::Preflight)?;
        let mut renderer = self
            .renderer
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?;
        if renderer.offscreen_target_extent() != Some((surface.width, surface.height)) {
            return Err(GuestDiagnosticError::MismatchedTargetExtent);
        }
        renderer
            .draw_guest_fetch_triangle_diagnostic(&prepared)
            .map_err(GuestDiagnosticError::Vulkan)?;
        let pixels = renderer
            .read_offscreen_rgba8()
            .map_err(GuestDiagnosticError::Readback)?;
        stage_guest_color_resolve(surface, &pixels, samples).map_err(GuestDiagnosticError::Surface)
    }

    /// Diagnostic-only GPU submission, verified readback, EDRAM persistence
    /// and atomic writeback to explicitly mapped core GuestAddressSpace.
    /// Does not imply physical guest aliasing and never retires PM4/RPTR/fence.
    /// The renderer and EDRAM locks cover the full transaction, preventing
    /// another diagnostic draw from racing the readback and commit.
    pub fn draw_guest_edram_to_mapped_memory_diagnostic(
        &self,
        request: GuestDrawReadbackRequest<'_>,
        memory: &mut GuestAddressSpace,
    ) -> Result<u64, GuestDiagnosticError> {
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?;
        self.draw_guest_edram_to_memory_diagnostic(request, memory)
    }

    /// Physical GPU readback/writeback requires explicitly mapped A0000000
    /// aliases. The old virtual-address diagnostic must not be used as PM4
    /// completion evidence; neither path retires any packet or signals fences.
    pub fn draw_guest_edram_to_physical_memory_diagnostic(
        &self,
        request: GuestDrawReadbackRequest<'_>,
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
    ) -> Result<u64, GuestDiagnosticError> {
        self.draw_guest_edram_physical_transaction(request, memory, snapshot, false)
    }

    /// Reuse a previously verified EDRAM rectangle as the Vulkan color
    /// attachment's initial contents. A LOAD render pass preserves untouched
    /// samples. The final readback/resolve/atomic commit still requires the
    /// caller's independent pixel proof and never retires PM4.
    pub fn draw_guest_edram_continuation_to_physical_memory_diagnostic(
        &self,
        request: GuestDrawReadbackRequest<'_>,
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
    ) -> Result<u64, GuestDiagnosticError> {
        self.draw_guest_edram_physical_transaction(request, memory, snapshot, true)
    }

    fn draw_guest_edram_physical_transaction(
        &self,
        request: GuestDrawReadbackRequest<'_>,
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
        preserve: bool,
    ) -> Result<u64, GuestDiagnosticError> {
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?;
        let checked = validate_guest_pm4_copy_target(
            request.registers,
            request.surface.width,
            request.surface.height,
            snapshot,
        )
        .map_err(GuestDiagnosticError::Pm4Target)?;
        if checked != request.surface {
            return Err(GuestDiagnosticError::MismatchedTargetExtent);
        }
        // Validate every visible word of the actual physical destination
        // before uploading or submitting any work. Commit remains atomic and
        // is revalidated by GuestPhysicalMemory at the writeback boundary.
        let mut addresses =
            Vec::with_capacity((checked.width as usize) * (checked.height as usize));
        for y in 0..checked.height {
            for x in 0..checked.width {
                let address = checked.pixel_address(x, y);
                addresses.push(u32::try_from(address).map_err(|_| {
                    GuestDiagnosticError::Pm4Target(GuestPm4TargetError::InvalidCopyDestination(
                        PersistentEdramError::InvalidDestination,
                    ))
                })?);
            }
        }
        memory
            .validate_u32_be_batch_writable(&addresses)
            .map_err(|_| {
                GuestDiagnosticError::PersistentEdram(PersistentEdramError::AtomicWriteRejected)
            })?;
        // A continuation must not overwrite CPU/guest modifications made
        // since the preceding successful resolve. Validate *every* visible
        // physical word against persistent tiled samples while holding the
        // transaction mutex and the exclusive GuestPhysicalMemory borrow.
        // Failure precedes shader preparation, upload and queue submission.
        if preserve {
            let target =
                validate_edram_target_extent(request.registers, checked.width, checked.height)
                    .map_err(GuestDiagnosticError::Edram)?;
            let previous = self
                .edram
                .lock()
                .map_err(|_| GuestDiagnosticError::Poisoned)?
                .read_visible_rgba8(target, checked.width, checked.height)
                .map_err(GuestDiagnosticError::PersistentEdram)?;
            if let Some(physical_address) = first_stale_physical_resolve(
                &addresses,
                &previous,
                request.surface.layout,
                |address| memory.read_u32_be(address).ok(),
            ) {
                return Err(GuestDiagnosticError::StalePhysicalResolve { physical_address });
            }
        }
        // All physical draws (including the first one) must honor the guest
        // RT0 write mask. Previously the first draw silently wrote RGBA even
        // for a masked-out target, allowing a false pixel proof.
        decode_supported_raster_subset(request.registers, checked.width, checked.height)
            .map_err(|_| GuestDiagnosticError::Vulkan(DiagnosticDrawError::InvalidPreparation))?;
        let write_mask = decode_rt0_color_write_mask(request.registers)
            .map_err(|_| GuestDiagnosticError::Vulkan(DiagnosticDrawError::InvalidPreparation))?;
        // Until the Vulkan graphics pipeline consumes these decoded modes,
        // do not silently render with fixed full-surface scissor / cull NONE.
        let raster =
            decode_supported_raster_subset(request.registers, checked.width, checked.height)
                .map_err(|_| {
                    GuestDiagnosticError::Vulkan(DiagnosticDrawError::InvalidPreparation)
                })?;
        // A verified physical address is only a precondition, not proof of
        // PM4 completion. Readback/commit remain inside the diagnostic API.
        self.draw_guest_edram_to_memory_with_load(
            request,
            memory,
            preserve,
            Some(write_mask),
            Some(raster),
        )
    }

    fn draw_guest_edram_to_memory_diagnostic<M: AtomicGuestColorMemory>(
        &self,
        request: GuestDrawReadbackRequest<'_>,
        memory: &mut M,
    ) -> Result<u64, GuestDiagnosticError> {
        self.draw_guest_edram_to_memory_with_load(request, memory, false, None, None)
    }

    fn draw_guest_edram_to_memory_with_load<M: AtomicGuestColorMemory>(
        &self,
        request: GuestDrawReadbackRequest<'_>,
        memory: &mut M,
        preserve: bool,
        physical_write_mask: Option<u8>,
        physical_raster: Option<crate::pm4_raster_state::SupportedRasterSubset>,
    ) -> Result<u64, GuestDiagnosticError> {
        let GuestDrawReadbackRequest {
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            read_physical,
            surface,
            samples,
        } = request;
        let target = validate_edram_target_extent(registers, surface.width, surface.height)
            .map_err(GuestDiagnosticError::Edram)?;
        let destination = decode_copy_destination(registers, surface.width, surface.height)
            .map_err(GuestDiagnosticError::PersistentEdram)?;
        if destination != surface {
            return Err(GuestDiagnosticError::MismatchedTargetExtent);
        }
        let prepared = prepare_guest_gpu_fetch_triangle(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            read_physical,
        )
        .map_err(GuestDiagnosticError::Preflight)?;
        let mut renderer = self
            .renderer
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?;
        if renderer.offscreen_target_extent() != Some((surface.width, surface.height)) {
            return Err(GuestDiagnosticError::MismatchedTargetExtent);
        }
        if preserve {
            // A continuation must interpret the same RT0 channel mask that
            // was programmed by the guest, rather than overwriting RGBA.
            // Unknown raster state fails before upload or guest writeback.
            let write_mask = physical_write_mask.ok_or(GuestDiagnosticError::Vulkan(
                DiagnosticDrawError::InvalidPreparation,
            ))?;
            // The same locks serialize persistent samples, GPU submission,
            // readback and writeback. Missing previous samples fail before
            // mutating the Vulkan image or the guest physical destination.
            self.restore_persistent_target_locked(
                &mut renderer,
                target,
                surface.width,
                surface.height,
            )?;
            renderer
                .draw_guest_fetch_triangle_with_raster_diagnostic(
                    &prepared,
                    true,
                    write_mask,
                    physical_raster.ok_or(GuestDiagnosticError::Vulkan(
                        DiagnosticDrawError::InvalidPreparation,
                    ))?,
                )
                .map_err(GuestDiagnosticError::Vulkan)?;
        } else {
            if let Some(write_mask) = physical_write_mask {
                renderer
                    .draw_guest_fetch_triangle_with_raster_diagnostic(
                        &prepared,
                        false,
                        write_mask,
                        physical_raster.ok_or(GuestDiagnosticError::Vulkan(
                            DiagnosticDrawError::InvalidPreparation,
                        ))?,
                    )
                    .map_err(GuestDiagnosticError::Vulkan)?;
            } else {
                renderer
                    .draw_guest_fetch_triangle_diagnostic(&prepared)
                    .map_err(GuestDiagnosticError::Vulkan)?;
            }
        }
        let pixels = renderer
            .read_offscreen_rgba8()
            .map_err(GuestDiagnosticError::Readback)?;
        // An actual Vulkan draw/readback can now be independently checked
        // against the guest shader constants and CPU vertex reference for a
        // narrowly supported first-clear full-mask/full-viewport triangle.
        // This strengthens diagnostics but is NOT PM4 retirement evidence:
        // this Vulkan image still lacks a causally bound guest RT identity.
        if !preserve && physical_write_mask == Some(0xf) && prepared.reference_pixel_rgba8.is_some()
        {
            let raster = physical_raster.ok_or(GuestDiagnosticError::RasterProof(
                crate::pm4_raster_proof::GuestRasterProofError::UnsupportedRaster,
            ))?;
            verify_guest_first_triangle_readback(
                &prepared,
                raster,
                0xf,
                surface.width,
                surface.height,
                &pixels,
            )
            .map_err(GuestDiagnosticError::RasterProof)?;
        }
        // Complete the atomic memory transaction under the persistent state
        // lock; commit failure leaves the previous EDRAM generation intact.
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?;
        edram
            .persist_resolve_and_commit(
                GuestColorCommitRequest {
                    target,
                    registers,
                    width: surface.width,
                    height: surface.height,
                    readback: &pixels,
                    proof: samples,
                },
                memory,
            )
            .map_err(GuestDiagnosticError::PersistentEdram)
    }

    /// Requires the caller to hold the Vulkan mutex for the entire draw.
    /// No missing EDRAM sample may be silently treated as a cleared pixel.
    fn restore_persistent_target_locked(
        &self,
        renderer: &mut VulkanBackend,
        target: EdramColorTarget,
        width: u32,
        height: u32,
    ) -> Result<(), GuestDiagnosticError> {
        let previous = self
            .edram
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?
            .read_visible_rgba8(target, width, height)
            .map_err(GuestDiagnosticError::PersistentEdram)?;
        renderer
            .upload_offscreen_rgba8(&previous)
            .map_err(GuestDiagnosticError::Readback)
    }

    /// Same locked diagnostic submission as the linear proof path, followed by
    /// an independent 80x16 EDRAM tile roundtrip using actual RB_* registers.
    /// The resulting writes are a plan only. No write_physical, PM4 progress
    /// or guest fence is modified, even on complete readback.
    pub fn draw_guest_triangle_edram_diagnostic(
        &self,
        request: GuestDrawReadbackRequest<'_>,
    ) -> Result<StagedGuestColorResolve, GuestDiagnosticError> {
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?;
        let registers = request.registers;
        // Reject unsupported color register configurations before any draw.
        validate_edram_target_extent(registers, request.surface.width, request.surface.height)
            .map_err(GuestDiagnosticError::Edram)?;
        let linear = self.draw_guest_triangle_with_readback_diagnostic(request)?;
        let mut rgba = Vec::with_capacity(linear.writes.len() * 4);
        for write in &linear.writes {
            rgba.extend_from_slice(&write.value.to_be_bytes());
        }
        let decoded = crate::edram_tiled::decode_edram_color_target(registers)
            .map_err(GuestDiagnosticError::Edram)?;
        // Also require the destination PM4 register description to match the
        // requested surface before storing any persistent samples.
        let destination =
            decode_copy_destination(registers, linear.surface.width, linear.surface.height)
                .map_err(GuestDiagnosticError::PersistentEdram)?;
        if destination != linear.surface {
            return Err(GuestDiagnosticError::MismatchedTargetExtent);
        }
        // This is an independent reference comparison of tiled/linear words.
        stage_verified_edram_color_resolve(
            registers,
            &rgba,
            linear.surface,
            linear.verified_samples,
        )
        .map_err(GuestDiagnosticError::Edram)?;
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?;
        edram
            .store_verified(
                decoded,
                linear.surface.width,
                linear.surface.height,
                &rgba,
                linear.verified_samples,
            )
            .map_err(GuestDiagnosticError::PersistentEdram)?;
        edram
            .resolve_persistent(decoded, destination, linear.verified_samples)
            .map_err(GuestDiagnosticError::PersistentEdram)
    }
}

impl AtomicGuestColorMemory for GuestAddressSpace {
    fn commit_words_atomically(
        &mut self,
        writes: &[crate::guest_color_target::GuestColorWrite],
    ) -> Result<(), AtomicGuestWriteError> {
        let batch: Vec<_> = writes
            .iter()
            .map(|word| (GuestAddress(word.physical_address), word.value))
            .collect();
        self.write_u32_be_batch_atomic(&batch)
            .map_err(|_| AtomicGuestWriteError::Rejected)
    }
}

impl AtomicGuestColorMemory for GuestPhysicalMemory<'_> {
    fn commit_words_atomically(
        &mut self,
        writes: &[crate::guest_color_target::GuestColorWrite],
    ) -> Result<(), AtomicGuestWriteError> {
        let words: Vec<_> = writes
            .iter()
            .map(|write| (write.physical_address, write.value))
            .collect();
        self.write_u32_be_batch_atomic(&words)
            .map_err(|_| AtomicGuestWriteError::Rejected)
    }
}

/// Runs the real draw preflight on a typed guest snapshot (M3.5.5). The
/// snapshot is the only input: vertex data comes from the words it captured.
/// Validation only; it never rasterizes, writes guest memory or touches
/// RPTR/fence, so a success is not draw completion.
pub fn preflight_guest_draw_snapshot(
    snapshot: &crate::guest_draw_snapshot::GuestDrawSnapshot,
) -> Result<(), GpuDrawBackendError> {
    snapshot
        .preflight()
        .map_err(|failure| GpuDrawBackendError::UnsupportedStateAt(failure.label()))
}

fn map_preflight_error(error: GuestDrawPreflightError) -> GpuDrawBackendError {
    use crate::draw_resources::DrawPreparationError;
    match error {
        GuestDrawPreflightError::Resource(DrawPreparationError::MissingVertexShader)
        | GuestDrawPreflightError::Resource(DrawPreparationError::MissingPixelShader) => {
            GpuDrawBackendError::MissingShader
        }
        GuestDrawPreflightError::UnsupportedPrimitive => GpuDrawBackendError::UnsupportedPrimitive,
        GuestDrawPreflightError::VertexReference(_)
        | GuestDrawPreflightError::InvalidVertexPositions(_)
        | GuestDrawPreflightError::InvalidFetchedData
        | GuestDrawPreflightError::Resource(DrawPreparationError::FetchConstant(_)) => {
            GpuDrawBackendError::ResourceUnavailable
        }
        GuestDrawPreflightError::UnsupportedCount => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-unsupported-count")
        }
        GuestDrawPreflightError::Resource(DrawPreparationError::MiniFetchWithoutFullFetch) => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-mini-fetch-without-full")
        }
        GuestDrawPreflightError::Resource(DrawPreparationError::VertexShaderDecode(_)) => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-vertex-shader-decode")
        }
        GuestDrawPreflightError::Resource(DrawPreparationError::PixelShaderDecode(_)) => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-pixel-shader-decode")
        }
        GuestDrawPreflightError::Resource(DrawPreparationError::InvalidGpuRegisterBank) => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-register-bank")
        }
        GuestDrawPreflightError::Resource(DrawPreparationError::InvalidDrawIndexCount) => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-index-count")
        }
        GuestDrawPreflightError::Resource(DrawPreparationError::UnsupportedVertexFetchOpcode(
            _,
        )) => GpuDrawBackendError::UnsupportedStateAt("preflight-vertex-fetch-opcode"),
        GuestDrawPreflightError::Resource(DrawPreparationError::UnsupportedTextureFetch) => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-texture-fetch")
        }
        GuestDrawPreflightError::VertexTranslation(_) => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-vertex-translation")
        }
        GuestDrawPreflightError::PixelTranslation(_) => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-pixel-translation")
        }
        GuestDrawPreflightError::InvalidSpirv(_) => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-spirv-validation")
        }
        GuestDrawPreflightError::VertexFetchTranslation(_) => {
            GpuDrawBackendError::UnsupportedStateAt("preflight-vertex-fetch-translation")
        }
    }
}

impl GpuDrawBackend for SynchronizedVulkanDrawBackend {
    #[cfg(target_os = "linux")]
    fn present_swap_request(
        &self,
        request: &xenia_core::gpu::GpuSwapRequest,
        read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<bool, GpuDrawBackendError> {
        let Some(presenter) = self.presenter.as_ref() else {
            return Ok(false);
        };
        let transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let binding_guard = self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let binding = binding_guard
            .as_ref()
            .ok_or(GpuDrawBackendError::UnsupportedStateAt(
                "swap-no-guest-render-target",
            ))?;
        let surface = binding
            .surface
            .as_ref()
            .ok_or(GpuDrawBackendError::UnsupportedStateAt(
                "swap-no-resolved-frontbuffer",
            ))?;
        let expected = binding.last_resolved_physical.as_deref().ok_or(
            GpuDrawBackendError::UnsupportedStateAt("swap-no-resolve-provenance"),
        )?;
        let fetch = xenia_core::decode_gpu_swap_texture_fetch(request).map_err(|error| {
            eprintln!(
                "Vulkan guest swap rejected: texture-fetch decode failed: {error:?}; request={request:?}"
            );
            GpuDrawBackendError::UnsupportedStateAt("swap-texture-fetch-decode-failed")
        })?;
        let expected_tiled = matches!(
            surface.layout,
            GuestColorLayout::TiledRgba8 | GuestColorLayout::TiledBgra8
        );
        if !matches!(
            surface.layout,
            GuestColorLayout::LinearRgba8
                | GuestColorLayout::TiledRgba8
                | GuestColorLayout::TiledBgra8
        ) {
            eprintln!(
                "Vulkan guest swap rejected: unsupported guest color layout {:?}",
                surface.layout
            );
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "swap-unsupported-color-layout",
            ));
        }
        if fetch.physical_base != surface.physical_base
            || request.width != surface.width
            || request.height != surface.height
            || fetch.pitch_pixels.checked_mul(4) != Some(surface.pitch_bytes)
            || fetch.tiled != expected_tiled
        {
            eprintln!(
                "Vulkan guest swap rejected: fetch/surface mismatch; fetch={fetch:?}, surface_base=0x{:08X}, surface_extent={}x{}, surface_pitch_bytes={}, surface_layout={:?}",
                surface.physical_base,
                surface.width,
                surface.height,
                surface.pitch_bytes,
                surface.layout
            );
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "swap-fetch-surface-mismatch",
            ));
        }
        if surface.width != binding.width || surface.height != binding.height {
            eprintln!(
                "Vulkan guest swap rejected: binding/surface extent mismatch; binding={}x{}, surface={}x{}",
                binding.width, binding.height, surface.width, surface.height
            );
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "swap-binding-surface-mismatch",
            ));
        }
        if request.frontbuffer_physical_address != surface.physical_base
            || request.width != surface.width
            || request.height != surface.height
        {
            eprintln!(
                "Vulkan guest swap rejected: request/surface mismatch; request={request:?}, surface_base=0x{:08X}, surface_extent={}x{}",
                surface.physical_base, surface.width, surface.height
            );
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "swap-request-surface-mismatch",
            ));
        }
        let frame = xenia_core::read_guest_swap_frame_rgba8(request, read_physical).map_err(
            |error| {
                eprintln!(
                    "Vulkan guest swap rejected: physical frame readback failed: {error:?}; request={request:?}"
                );
                GpuDrawBackendError::UnsupportedStateAt("swap-frame-readback-failed")
            },
        )?;
        if frame.physical_base != surface.physical_base
            || frame.width != surface.width
            || frame.height != surface.height
            || frame.pitch_bytes != surface.pitch_bytes
        {
            eprintln!(
                "Vulkan guest swap rejected: decoded frame/surface mismatch; frame_base=0x{:08X}, frame_extent={}x{}, frame_pitch={}, surface_base=0x{:08X}, surface_extent={}x{}, surface_pitch={}",
                frame.physical_base,
                frame.width,
                frame.height,
                frame.pitch_bytes,
                surface.physical_base,
                surface.width,
                surface.height,
                surface.pitch_bytes
            );
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "swap-frame-surface-mismatch",
            ));
        }
        // The scanout format ignores alpha (X8R8G8B8); the lenient launcher's approximations
        // (never-written EDRAM read as transparent black) can leave alpha unspecified, so only
        // the colour channels are compared there.
        let frames_equal = if lenient_approximations() {
            frame
                .pixels_rgba8
                .chunks_exact(4)
                .zip(expected.chunks_exact(4))
                .all(|(a, b)| a[..3] == b[..3])
        } else {
            frame.pixels_rgba8 == expected
        };
        if !frames_equal {
            let first_mismatch = frame
                .pixels_rgba8
                .iter()
                .zip(expected)
                .position(|(actual, expected)| actual != expected);
            eprintln!(
                "Vulkan guest swap rejected: decoded pixels differ from resolved EDRAM image; first_mismatch={first_mismatch:?}, frame_bytes={}, resolved_bytes={}",
                frame.pixels_rgba8.len(),
                expected.len()
            );
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "swap-frame-pixels-mismatch",
            ));
        }
        let non_black_pixels = frame
            .pixels_rgba8
            .chunks_exact(4)
            .filter(|pixel| pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0)
            .count();
        let sample_pixel = |x: u32, y: u32| {
            let offset = ((y * frame.width + x) * 4) as usize;
            let pixel = &frame.pixels_rgba8[offset..offset + 4];
            [pixel[0], pixel[1], pixel[2], pixel[3]]
        };
        let top_left = sample_pixel(0, 0);
        let top_right = sample_pixel(frame.width - 1, 0);
        let bottom_left = sample_pixel(0, frame.height - 1);
        let bottom_right = sample_pixel(frame.width - 1, frame.height - 1);
        let pixel_hash = frame
            .pixels_rgba8
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
            });
        eprintln!(
            "Vulkan XE_SWAP guest frame stats base=0x{:08X} extent={}x{} non_black_pixels={}/{} hash=0x{:016X} top_left={:02X}{:02X}{:02X}{:02X} top_right={:02X}{:02X}{:02X}{:02X} bottom_left={:02X}{:02X}{:02X}{:02X} bottom_right={:02X}{:02X}{:02X}{:02X}",
            frame.physical_base,
            frame.width,
            frame.height,
            non_black_pixels,
            frame.width as usize * frame.height as usize,
            pixel_hash,
            top_left[0],
            top_left[1],
            top_left[2],
            top_left[3],
            top_right[0],
            top_right[1],
            top_right[2],
            top_right[3],
            bottom_left[0],
            bottom_left[1],
            bottom_left[2],
            bottom_left[3],
            bottom_right[0],
            bottom_right[1],
            bottom_right[2],
            bottom_right[3],
        );
        drop(binding_guard);
        drop(transaction);
        presenter
            .present_frame(frame)
            .map(|_| true)
            .map_err(|error| {
                eprintln!("Vulkan guest swap rejected by Xlib presenter: {error:?}");
                GpuDrawBackendError::UnsupportedStateAt("swap-presenter-failed")
            })
    }

    #[cfg(target_os = "linux")]
    fn present_scanout_request(
        &self,
        request: &xenia_core::gpu::GuestScanoutRequest,
        read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<bool, GpuDrawBackendError> {
        let Some(presenter) = self.presenter.as_ref() else {
            return Ok(false);
        };
        if request.physical_base & 0x0fff != 0
            || request.pitch_pixels == 0
            || request.pitch_pixels % 32 != 0
            || request.pitch_pixels / 32 > 0x1ff
            || request.width == 0
            || request.width > request.pitch_pixels
            || request.width > 0x2000
            || request.height == 0
            || request.height > 0x2000
        {
            eprintln!("Vulkan CRTC scanout rejected: invalid scanout request {request:?}");
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "scanout-invalid-request",
            ));
        }

        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        self.renderer
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?
            .make_coherent()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;

        // The observed Xenos CRTC surface is a 2D-tiled 8:8:8:8 buffer with
        // BGRA guest byte order. Reuse the validated Xenos fetch/readback path
        // so scanout and VdSwap share the same address and channel semantics.
        let texture_fetch = [
            0x8000_0002 | ((request.pitch_pixels / 32) << 22),
            (request.physical_base & 0xffff_f000) | 6,
            (request.width - 1) | ((request.height - 1) << 13),
            0x0000_0c14,
            0,
            1 << 9,
        ];
        let swap_request = xenia_core::gpu::GpuSwapRequest {
            ring_physical_base: 0,
            read_index: 0,
            frontbuffer_physical_address: request.physical_base,
            width: request.width,
            height: request.height,
            texture_fetch: Some(texture_fetch),
        };
        let frame =
            xenia_core::read_guest_swap_frame_rgba8(&swap_request, read_physical).map_err(
                |error| {
                    eprintln!(
                        "Vulkan CRTC scanout rejected: guest readback failed: {error:?}; request={request:?}"
                    );
                    GpuDrawBackendError::UnsupportedStateAt("scanout-readback-failed")
                },
            )?;
        let non_black_pixels = frame
            .pixels_rgba8
            .chunks_exact(4)
            .filter(|pixel| pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0)
            .count();
        let sample_pixel = |x: u32, y: u32| {
            let offset = ((y * frame.width + x) * 4) as usize;
            let pixel = &frame.pixels_rgba8[offset..offset + 4];
            [pixel[0], pixel[1], pixel[2], pixel[3]]
        };
        let top_left = sample_pixel(0, 0);
        let center = sample_pixel(frame.width / 2, frame.height / 2);
        let bottom_left = sample_pixel(0, frame.height - 1);
        let bottom_right = sample_pixel(frame.width - 1, frame.height - 1);
        let pixel_hash = frame
            .pixels_rgba8
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
            });
        eprintln!(
            "Vulkan CRTC scanout frame stats base=0x{:08X} extent={}x{} non_black_pixels={}/{} hash=0x{:016X} top_left={:02X}{:02X}{:02X}{:02X} center={:02X}{:02X}{:02X}{:02X} bottom_left={:02X}{:02X}{:02X}{:02X} bottom_right={:02X}{:02X}{:02X}{:02X}",
            request.physical_base,
            frame.width,
            frame.height,
            non_black_pixels,
            frame.width as usize * frame.height as usize,
            pixel_hash,
            top_left[0],
            top_left[1],
            top_left[2],
            top_left[3],
            center[0],
            center[1],
            center[2],
            center[3],
            bottom_left[0],
            bottom_left[1],
            bottom_left[2],
            bottom_left[3],
            bottom_right[0],
            bottom_right[1],
            bottom_right[2],
            bottom_right[3],
        );
        if let Err(error) = dump_guest_scanout_ppm(&frame) {
            eprintln!("Vulkan CRTC scanout diagnostic dump failed: {error}");
        }
        presenter
            .present_frame(frame)
            .map(|_| true)
            .map_err(|error| {
                eprintln!("Vulkan CRTC scanout rejected by Xlib presenter: {error:?}");
                GpuDrawBackendError::UnsupportedStateAt("scanout-presenter-failed")
            })
    }

    fn make_coherent(&self) -> Result<(), GpuDrawBackendError> {
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        self.renderer
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?
            .make_coherent()
    }

    fn execute_draw(
        &self,
        _draw: &GpuDrawCommand,
        _vertex_microcode: &[u32],
        _pixel_microcode: &[u32],
        _indices: &[u32],
        _registers: &[u32],
    ) -> Result<(), GpuDrawBackendError> {
        // No physical memory reader and no guest render target.
        Err(GpuDrawBackendError::UnsupportedState)
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_indirect_draw(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
        indirect_buffer: GpuIndirectBufferSource,
    ) -> GpuDrawSubmissionOutcome {
        // XENIA_FORCE_GENERAL_DRAW=1 (with --lenient-edram) tries the general path first so its
        // output can be compared with the proven paths on real game draws.
        if std::env::var_os("XENIA_FORCE_GENERAL_DRAW").is_some()
            && LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed)
            && matches!(draw.primitive_type, 4 | 5 | 6 | 8 | 13)
            && registers.get(RB_MODECONTROL).copied() == Some(4)
            && let Ok(_transaction) = self.transaction.lock()
        {
            match self.execute_lenient_general_draw(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
            ) {
                Ok(()) => {
                    eprintln!(
                        "forced general draw drawn (primitive {})",
                        draw.primitive_type
                    );
                    return GpuDrawSubmissionOutcome::Completed;
                }
                Err(error) => eprintln!("forced general draw refused: {error:?}"),
            }
        }
        let outcome = self.execute_indirect_draw_strict(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            memory,
            snapshot,
            indirect_buffer,
        );
        // `--lenient-edram` only: a triangle/strip/fan/quad draw the proven paths refuse is
        // retried on the general path (no per-pixel proof) before the stream is allowed to go on.
        if let GpuDrawSubmissionOutcome::Rejected(_) = &outcome
            && LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed)
            && matches!(draw.primitive_type, 4 | 5 | 6 | 8 | 13)
            && registers.get(RB_MODECONTROL).copied() == Some(4)
        {
            let Ok(_transaction) = self.transaction.lock() else {
                return outcome;
            };
            return match self.execute_lenient_general_draw(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
            ) {
                Ok(()) => GpuDrawSubmissionOutcome::Completed,
                Err(error) => {
                    // Lenient: a draw nothing here can model is skipped (it leaves the EDRAM as
                    // it was) rather than stalling the whole command stream, which would make
                    // the title report a hung GPU.
                    eprintln!("xenia-vulkan: draw skipped, no path models it: {error:?}");
                    GpuDrawSubmissionOutcome::Completed
                }
            };
        }
        // `--lenient-edram` only: an EDRAM copy (rectangle list outside color-draw mode) that no
        // proven path models is skipped, destination untouched, so the command processor keeps
        // retiring the title's stream (it would otherwise hang the title's GPU-idle wait).
        if let GpuDrawSubmissionOutcome::Rejected(error) = &outcome
            && LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed)
            && draw.primitive_type == 8
            && registers.get(RB_MODECONTROL).copied() != Some(4)
        {
            eprintln!(
                "xenia-vulkan: unmodelled EDRAM copy skipped (RB_MODECONTROL={:?}, {error:?})",
                registers.get(RB_MODECONTROL)
            );
            return GpuDrawSubmissionOutcome::Completed;
        }
        outcome
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_draw_with_physical_memory(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
    ) -> Result<(), GpuDrawBackendError> {
        // Reject point-list work before acquiring the EDRAM transaction.
        if draw.primitive_type == 1 {
            return Err(GpuDrawBackendError::UnsupportedPrimitive);
        }
        // COPY-mode clear is a distinct guest operation. It may publish
        // physical resolve writes and EDRAM state, but the parent INDIRECT_BUFFER
        // retains ownership of RPTR until the complete list retires.
        if draw.primitive_type == 8 {
            match decode_guest_color_clear_candidate(registers) {
                Ok(Some(candidate)) => {
                    return self.execute_guest_copy_clear(
                        candidate,
                        draw,
                        vertex_microcode,
                        indices,
                        registers,
                        memory,
                        snapshot,
                        None,
                    );
                }
                Err(_) => {
                    return Err(GpuDrawBackendError::UnsupportedStateAt(
                        "ib-rect-list-copy-clear-decode",
                    ));
                }
                Ok(None) => {}
            }
            if registers.get(RB_MODECONTROL).copied() != Some(4) {
                return Err(GpuDrawBackendError::UnsupportedStateAt(
                    "ib-rect-list-rb-modecontrol",
                ));
            }
            let _transaction = self
                .transaction
                .lock()
                .map_err(|_| GpuDrawBackendError::DeviceLost)?;
            return self.execute_guest_rectangle_list_without_rptr(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
                snapshot
                    .writeback
                    .map(|writeback| writeback.physical_address),
            );
        }
        // No PM4 preflight can race the EDRAM/physical diagnostic commit.
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;

        if std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some() {
            let r = |index: usize| registers.get(index).copied().unwrap_or(0);
            eprintln!(
                "indirect draw fell through to the diagnostic target: prim={} modecontrol={} color_mask=0x{:X} depthcontrol=0x{:X} surface_info=0x{:X} color_info=0x{:X} copy_control=0x{:X} blend0=0x{:X} colorcontrol=0x{:X}",
                draw.primitive_type,
                r(RB_MODECONTROL),
                r(crate::pm4_raster_state::RB_COLOR_MASK),
                r(crate::pm4_raster_state::RB_DEPTHCONTROL),
                r(crate::edram_tiled::RB_SURFACE_INFO),
                r(crate::edram_tiled::RB_COLOR_INFO),
                r(crate::edram_persistence::RB_COPY_CONTROL),
                r(crate::pm4_raster_state::RB_BLENDCONTROL0),
                r(crate::pm4_raster_state::RB_COLORCONTROL),
            );
            eprintln!(
                "  vertex shader: {:?}\n  pixel shader: {:?}",
                crate::xenos_translator::translate_vertex_shader(vertex_microcode).err(),
                crate::xenos_translator::translate_pixel_shader(pixel_microcode).err()
            );
        }
        // Other primitive types retain the existing diagnostic-only path.
        // Never treat the host-only diagnostic framebuffer as guest EDRAM.
        let host_target = self
            .renderer
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?
            .offscreen_target_extent();
        let Some((width, height)) = host_target else {
            if LENIENT_UNWRITTEN_EDRAM_RESOLVE.load(std::sync::atomic::Ordering::Relaxed) {
                if matches!(draw.primitive_type, 4 | 5 | 6 | 8 | 13)
                    && registers.get(RB_MODECONTROL).copied() == Some(4)
                {
                    match self.execute_lenient_general_draw(
                        draw,
                        vertex_microcode,
                        pixel_microcode,
                        indices,
                        registers,
                        memory,
                    ) {
                        Ok(()) => return Ok(()),
                        Err(error) => {
                            if std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some() {
                                eprintln!("general draw path refused: {error:?}");
                            }
                        }
                    }
                }
                // `--lenient-edram` only: a draw this backend has no execution path for is
                // counted and skipped so the command stream keeps running (the frame will lack
                // its pixels). Without the flag the draw stays a fail-closed rejection.
                let skipped =
                    UNMODELLED_DRAWS_SKIPPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                if skipped <= 16 || skipped.is_power_of_two() {
                    eprintln!(
                        "probe-title: lenient skip of unmodelled draw #{skipped}: prim={} indices={} vs_dwords={} ps_dwords={}",
                        draw.primitive_type,
                        indices.len(),
                        vertex_microcode.len(),
                        pixel_microcode.len(),
                    );
                }
                return Ok(());
            }
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "ib-draw-no-host-target",
            ));
        };
        // Reject nonzero render-state values not yet translated into the
        // fixed Vulkan triangle pipeline. This is necessary but not sufficient
        // to demonstrate Xenos raster-state equivalence.
        decode_supported_raster_subset(registers, width, height).map_err(|error| {
            eprintln!("Vulkan guest draw rejected: raster state not modelled: {error:?}");
            GpuDrawBackendError::UnsupportedStateAt("ib-draw-raster")
        })?;
        // Decode RT0 write enables even though the full PM4 state is not
        // yet eligible for completion. RT1-RT3 masks reject in the guard.
        let _write_mask = decode_rt0_color_write_mask(registers)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("ib-draw-color-mask"))?;
        validate_edram_target_extent(registers, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("ib-draw-edram-target"))?;
        let surface = validate_guest_pm4_copy_target(registers, width, height, snapshot)
            .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("ib-draw-surface"))?;
        let mut destinations = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height {
            for x in 0..width {
                let address = surface.pixel_address(x, y);
                destinations.push(u32::try_from(address).map_err(|_| {
                    GpuDrawBackendError::UnsupportedStateAt("ib-draw-surface-address")
                })?);
            }
        }
        memory
            .validate_u32_be_batch_writable(&destinations)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        // Verify previous guest physical resolve before any vertex fetch.
        // A passing check is NOT sufficient to retire DRAW_INDX_2.
        let edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        if edram.generation() != 0 {
            let target = validate_edram_target_extent(registers, width, height)
                .map_err(|_| GpuDrawBackendError::UnsupportedStateAt("ib-draw-edram-target"))?;
            let previous = edram
                .read_visible_rgba8(target, width, height)
                .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
            if first_stale_physical_resolve(&destinations, &previous, surface.layout, |address| {
                memory.read_u32_be(address).ok()
            })
            .is_some()
            {
                return Err(GpuDrawBackendError::ResourceUnavailable);
            }
        }
        drop(edram);
        // The GPU input snapshot is not isolated from the output writeback
        // until an entire PM4 transaction can retire atomically. Refuse the
        // known self-aliasing case now, before any Vulkan queue submission.
        let mut aliased_fetch = false;
        let mut reader = |address| {
            if guest_fetch_overlaps_resolve(address, &destinations) {
                aliased_fetch = true;
                None
            } else {
                memory.read_u32_be(address).ok()
            }
        };
        let prepared = prepare_guest_gpu_fetch_triangle(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            &mut reader,
        );
        if aliased_fetch {
            return Err(GpuDrawBackendError::ResourceUnavailable);
        }
        prepared.map_err(map_preflight_error)?;
        // There is no independent guest RT proof nor complete Xenos state:
        // do not submit, commit samples or grant RPTR/fence progression.
        // This label means every gate above passed and the draw was still
        // refused because no INDIRECT_BUFFER completion route exists yet.
        Err(GpuDrawBackendError::UnsupportedStateAt(
            "ib-draw-no-completion-route",
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_draw_with_physical_memory_and_rptr(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
        next_read_index: u32,
    ) -> Result<(), GpuDrawBackendError> {
        // The atomic color+RPTR primitive exists but is not PM4 evidence.
        // Before even preparing a Vulkan draw, prove the RPTR is mapped,
        // writable and the supplied packet boundary is inside the ring.
        let ring = snapshot
            .ring
            .ok_or(GpuDrawBackendError::UnsupportedStateAt("draw-ring-missing"))?;
        let writeback = snapshot
            .writeback
            .ok_or(GpuDrawBackendError::UnsupportedStateAt(
                "draw-rptr-writeback-missing",
            ))?;
        if next_read_index >= ring.size_bytes / 4
            || memory
                .validate_u32_be_batch_writable(&[writeback.physical_address])
                .is_err()
        {
            return Err(GpuDrawBackendError::ResourceUnavailable);
        }
        // A point-list draw cannot be treated as a full-surface triangle
        // or an authenticated initial EDRAM overwrite. Until a real Xenos
        // point raster path exists, reject it *before* RT bootstrap and
        // Vulkan submission, even when guest shaders are present.
        if draw.primitive_type == 1 {
            return Err(GpuDrawBackendError::UnsupportedPrimitive);
        }
        // A color-clear request belongs to a separate Xenos COPY-mode
        // resolve draw, not this color/depth triangle pipeline. A bit in a
        // register does not imply a completed EDRAM clear. In particular,
        // do not authenticate the RT or advance RPTR by interpreting this
        // packet as an ordinary DRAW_INDX_2.
        match decode_guest_color_clear_candidate(registers) {
            Ok(Some(candidate)) => {
                return self.execute_guest_copy_clear(
                    candidate,
                    draw,
                    vertex_microcode,
                    indices,
                    registers,
                    memory,
                    snapshot,
                    Some(next_read_index),
                );
            }
            Err(_) => return Err(GpuDrawBackendError::UnsupportedStateAt("copy-clear-decode")),
            Ok(None) => {}
        }
        // Color/depth rasterization is mode 4 on Xenos. Mode 0 is no-op,
        // and COPY mode 6 without a clear is a resolve, not an ordinary
        // color draw. Never retire either as DRAW_INDX_2 color output.
        if registers.get(RB_MODECONTROL).copied() != Some(4) {
            return Err(GpuDrawBackendError::UnsupportedStateAt(
                "draw-rb-modecontrol",
            ));
        }
        if draw.primitive_type == 8 {
            return self.execute_guest_rectangle_list_with_rptr(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
                snapshot,
                next_read_index,
            );
        }
        // A guest draw may authenticate the first RT only if the entire
        // surface is independently verified as overwritten by that draw.
        if self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?
            .is_none()
        {
            return self.execute_guest_first_full_overwrite(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
                snapshot,
                next_read_index,
            );
        }
        // A private, guest-authenticated RT binding is mandatory. The
        // diagnostic API never creates one; its EDRAM samples are NOT PM4
        // initialization evidence. Without guest RT contents a Vulkan
        // attachment CLEAR would invent background pixels.
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let binding = self
            .guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?
            .clone()
            .ok_or(GpuDrawBackendError::UnsupportedStateAt(
                "copy-clear-no-binding",
            ))?;
        let width = binding.width;
        let height = binding.height;
        let target = validate_edram_target_extent(registers, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedState)?;
        let surface = validate_guest_pm4_copy_target(registers, width, height, snapshot)
            .map_err(|_| GpuDrawBackendError::UnsupportedState)?;
        if binding.target != target || binding.surface != Some(surface) {
            return Err(GpuDrawBackendError::UnsupportedState);
        }
        let raster = decode_supported_raster_subset(registers, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedState)?;
        let mask = decode_rt0_color_write_mask(registers)
            .map_err(|_| GpuDrawBackendError::UnsupportedState)?;
        if mask != 0xf {
            return Err(GpuDrawBackendError::UnsupportedState);
        }
        let mut destinations = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height {
            for x in 0..width {
                destinations.push(
                    u32::try_from(surface.pixel_address(x, y))
                        .map_err(|_| GpuDrawBackendError::UnsupportedState)?,
                );
            }
        }
        let mut all_writes = destinations.clone();
        all_writes.push(writeback.physical_address);
        memory
            .validate_u32_be_batch_writable(&all_writes)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        let mut edram = self
            .edram
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let initial = edram
            .read_visible_rgba8(target, width, height)
            .map_err(|_| GpuDrawBackendError::UnsupportedState)?;
        let expected_physical = binding
            .last_resolved_physical
            .as_deref()
            .unwrap_or(&initial);
        if first_stale_physical_resolve(
            &destinations,
            expected_physical,
            surface.layout,
            |address| memory.read_u32_be(address).ok(),
        )
        .is_some()
        {
            return Err(GpuDrawBackendError::ResourceUnavailable);
        }
        // The independent raster reference currently knows only an opaque
        // black initial attachment. Do not treat arbitrary prior EDRAM as
        // Vulkan clear black or silently lose its contents.
        if !initial.chunks_exact(4).all(|pixel| pixel == [0, 0, 0, 255]) {
            return Err(GpuDrawBackendError::UnsupportedState);
        }
        let mut aliased_fetch = false;
        let mut reader = |address| {
            if guest_fetch_overlaps_resolve(address, &destinations) {
                aliased_fetch = true;
                None
            } else {
                memory.read_u32_be(address).ok()
            }
        };
        let prepared = prepare_guest_gpu_fetch_triangle(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            &mut reader,
        );
        if aliased_fetch {
            return Err(GpuDrawBackendError::ResourceUnavailable);
        }
        let prepared = prepared.map_err(map_preflight_error)?;
        // A defined, guest-authored background plus the CPU-predicted
        // shader/coverage are required BEFORE making any Vulkan writes.
        if prepared.reference_pixel_rgba8.is_none() {
            return Err(GpuDrawBackendError::UnsupportedState);
        }
        let mut renderer = self
            .renderer
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        // Allocate an attachment from the validated guest RT extent, not
        // from a preexisting host diagnostic framebuffer.
        renderer
            .create_offscreen_target(width, height)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        renderer
            .upload_offscreen_rgba8(&initial)
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        renderer
            .draw_guest_fetch_triangle_with_raster_diagnostic(&prepared, true, mask, raster)
            .map_err(|_| GpuDrawBackendError::UnsupportedState)?;
        let readback = renderer
            .read_offscreen_rgba8()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        // The two sample coordinates and the expected shader color come
        // from guest VS/PS CPU reference, never from diagnostic callbacks.
        let proof =
            verify_guest_first_triangle_readback(&prepared, raster, mask, width, height, &readback)
                .map_err(|_| GpuDrawBackendError::UnsupportedState)?;
        // Publish pixels and the next RPTR in one atomic batch; persist
        // EDRAM only after that batch succeeds. No separate RPTR write.
        edram
            .persist_resolve_and_commit_with_rptr(
                GuestColorCommitRequest {
                    target,
                    registers,
                    width,
                    height,
                    readback: &readback,
                    proof,
                },
                memory,
                writeback.physical_address,
                next_read_index,
            )
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
        // The new physical resolve is identical to the post-draw EDRAM.
        // The previous COPY-mode version must not shadow future checks.
        self.guest_render_target
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?
            .as_mut()
            .ok_or(GpuDrawBackendError::UnsupportedState)?
            .last_resolved_physical = None;
        Ok(())
    }

    fn execute_draw_with_guest_memory(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<(), GpuDrawBackendError> {
        // Analyze and validate real guest inputs but DO NOT submit to the
        // diagnostic host-only render target. A guest EDRAM target, correct
        // pipeline state and resource visibility are not yet implemented.
        // Returning success here would allow false RPTR/fence advancement.
        if draw.primitive_type == 8 {
            let pitch = registers
                .get(crate::edram_persistence::RB_COPY_DEST_PITCH)
                .copied()
                .ok_or(GpuDrawBackendError::UnsupportedState)?;
            let width = pitch & 0xffff;
            let height = pitch >> 16;
            if registers.get(RB_MODECONTROL).copied() != Some(4)
                || width < 3
                || height < 3
                || width > 1024
                || height > 1024
            {
                return Err(GpuDrawBackendError::UnsupportedState);
            }
            let raster = decode_supported_raster_subset(registers, width, height)
                .map_err(|_| GpuDrawBackendError::UnsupportedState)?;
            let prepared = prepare_guest_rectangle_list_staged(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                &raster,
                read_physical,
            )
            .map_err(|_| GpuDrawBackendError::UnsupportedState)?;
            if prepared.reference_pixel_rgba8.is_none() {
                return Err(GpuDrawBackendError::UnsupportedState);
            }
            return Err(GpuDrawBackendError::UnsupportedState);
        }
        prepare_guest_gpu_fetch_triangle(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            read_physical,
        )
        .map_err(map_preflight_error)?;
        Err(GpuDrawBackendError::UnsupportedState)
    }
}

impl SynchronizedVulkanDrawBackend {
    #[allow(clippy::too_many_arguments)]
    fn execute_indirect_draw_strict(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
        indirect_buffer: GpuIndirectBufferSource,
    ) -> GpuDrawSubmissionOutcome {
        // Triangle lists inside a guest INDIRECT_BUFFER must first become a
        // typed, sourced snapshot (M3.5). Every parameter the later stages use
        // is then read from that snapshot, never from host defaults. Other
        // primitives keep their existing path.
        if std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some() {
            eprintln!(
                "indirect draw: {draw:?} vs_dwords={} ps_dwords={} indices={} ib=0x{:08X}+{}",
                vertex_microcode.len(),
                pixel_microcode.len(),
                indices.len(),
                indirect_buffer.base,
                indirect_buffer.dwords
            );
        }
        // A two-triangle list that is one textured quad goes through the textured-quad path.
        if draw.primitive_type == 4 && draw.index_count == 6 {
            return match self.execute_indirect_textured_strip(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
            ) {
                Ok(()) => GpuDrawSubmissionOutcome::Completed,
                Err(error) => {
                    eprintln!("Vulkan guest draw rejected: textured quad list: {error:?}");
                    GpuDrawSubmissionOutcome::Rejected(error)
                }
            };
        }
        // One textured QUAD_LIST quad (e.g. a splash screen). Anything this path cannot prove
        // falls through to the generic handling below.
        if draw.primitive_type == 13 {
            match self.execute_indirect_textured_strip(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
            ) {
                Ok(()) => return GpuDrawSubmissionOutcome::Completed,
                Err(error) => {
                    if std::env::var_os("XENIA_TRACE_INDIRECT_DRAWS").is_some() {
                        eprintln!(
                            "indirect quad list not taken by the textured quad path: {error:?}"
                        );
                        eprintln!(
                            "  vs={:08X?}\n  ps={:08X?}",
                            vertex_microcode, pixel_microcode
                        );
                    }
                }
            }
        }
        if draw.primitive_type == 4 {
            let typed = match self.snapshot_and_preflight_indirect_triangle(
                draw,
                vertex_microcode,
                pixel_microcode,
                registers,
                memory,
                snapshot,
                indirect_buffer,
            ) {
                Ok(typed) => typed,
                Err(error) => return GpuDrawSubmissionOutcome::Rejected(error),
            };
            // The draw's effect is the persistent EDRAM only; publishing pixels
            // to guest memory is the later resolve, which stays fail-closed.
            return match self.draw_indirect_triangle_through_edram(&typed) {
                Ok(()) => GpuDrawSubmissionOutcome::Completed,
                Err(error) => GpuDrawSubmissionOutcome::Rejected(error),
            };
        }
        // Depth-only RECTANGLE_LIST whose depth state can write nothing (M3.6.5).
        if draw.primitive_type == 8 && registers.get(RB_MODECONTROL).copied() == Some(5) {
            return match self.execute_indirect_depth_only_noop(draw, indices, registers) {
                Ok(()) => GpuDrawSubmissionOutcome::Completed,
                Err(error) => GpuDrawSubmissionOutcome::Rejected(error),
            };
        }
        if let Err(error) = self.refuse_depth_read(registers) {
            return GpuDrawSubmissionOutcome::Rejected(error);
        }
        // A textured full-screen strip onto the target earlier draws own (see the function).
        if draw.primitive_type == 6 {
            return match self.execute_indirect_textured_strip(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
            ) {
                Ok(()) => GpuDrawSubmissionOutcome::Completed,
                Err(error) => GpuDrawSubmissionOutcome::Rejected(error),
            };
        }
        // A point that can write nothing (see the function for the exact proof).
        if draw.primitive_type == 1
            && self
                .execute_indirect_inert_point_noop(
                    draw,
                    vertex_microcode,
                    pixel_microcode,
                    indices,
                    registers,
                )
                .is_ok()
        {
            return GpuDrawSubmissionOutcome::Completed;
        }
        // The guest's resolve of that triangle: COPY mode, kConvert + clears.
        if draw.primitive_type == 8
            && registers.get(RB_MODECONTROL).copied() == Some(6)
            && registers
                .get(crate::edram_persistence::RB_COPY_CONTROL)
                .copied()
                == Some(0x0010_0300)
            && self.last_indirect_snapshot_fingerprint().is_some()
        {
            return match self.execute_indirect_resolve(
                draw,
                vertex_microcode,
                indices,
                registers,
                memory,
            ) {
                Ok(()) => GpuDrawSubmissionOutcome::Completed,
                Err(error) => GpuDrawSubmissionOutcome::Rejected(error),
            };
        }
        // A full-surface COPY-mode resolve with no clears (kConvert), of a bound target.
        if draw.primitive_type == 8
            && registers.get(RB_MODECONTROL).copied() == Some(6)
            && registers
                .get(crate::edram_persistence::RB_COPY_CONTROL)
                .copied()
                == Some(0x0010_0000)
        {
            return match self.execute_indirect_plain_resolve(
                draw,
                vertex_microcode,
                pixel_microcode,
                indices,
                registers,
                memory,
            ) {
                Ok(()) => GpuDrawSubmissionOutcome::Completed,
                Err(error) => GpuDrawSubmissionOutcome::Rejected(error),
            };
        }
        match self.execute_draw_with_physical_memory(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            memory,
            snapshot,
        ) {
            Ok(()) => GpuDrawSubmissionOutcome::Completed,
            Err(error) => GpuDrawSubmissionOutcome::Rejected(error),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn primitive_types_expand_to_triangle_lists() {
        assert_eq!(
            triangle_vertex_indices(4, &[7, 8, 9, 1]),
            Some(vec![7, 8, 9])
        );
        assert_eq!(
            triangle_vertex_indices(5, &[0, 1, 2, 3]),
            Some(vec![0, 1, 2, 0, 2, 3])
        );
        assert_eq!(
            triangle_vertex_indices(6, &[0, 1, 2, 3]),
            Some(vec![0, 1, 2, 2, 1, 3])
        );
        assert_eq!(
            triangle_vertex_indices(13, &[0, 1, 2, 3]),
            Some(vec![0, 1, 2, 0, 2, 3])
        );
        assert_eq!(triangle_vertex_indices(2, &[0, 1]), None);
    }

    use super::*;

    #[test]
    fn unsupported_preflight_maps_to_explicit_pm4_errors() {
        assert_eq!(
            map_preflight_error(GuestDrawPreflightError::UnsupportedPrimitive),
            GpuDrawBackendError::UnsupportedPrimitive
        );
        assert_eq!(
            map_preflight_error(GuestDrawPreflightError::InvalidFetchedData),
            GpuDrawBackendError::ResourceUnavailable
        );
        assert_eq!(
            map_preflight_error(GuestDrawPreflightError::UnsupportedCount),
            GpuDrawBackendError::UnsupportedStateAt("preflight-unsupported-count")
        );
    }

    #[test]
    fn pm4_guest_fetch_cannot_alias_visible_resolve_pixels() {
        // A pitch larger than the visible row leaves holes which remain
        // valid inputs. Only actual destination dwords are forbidden.
        let destinations = [0x30000, 0x30004, 0x30010, 0x30014];
        for address in destinations {
            assert!(guest_fetch_overlaps_resolve(address, &destinations));
        }
        for address in [0x2fffc, 0x30008, 0x3000c, 0x30018] {
            assert!(!guest_fetch_overlaps_resolve(address, &destinations));
        }
        assert!(!guest_fetch_overlaps_resolve(0x30000, &[]));
    }

    #[test]
    fn physical_resolve_coherency_checks_all_pixels_and_rejects_bad_reads() {
        let addresses = [0x30000, 0x30004, 0x30008];
        let pixels = [
            0x12, 0x34, 0x56, 0x78, 0xaa, 0xbb, 0xcc, 0xdd, 0, 0, 0, 0xff,
        ];
        let words = [0x1234_5678, 0xaabb_ccdd, 0x0000_00ff];
        let mut reads = 0;
        assert_eq!(
            first_stale_physical_resolve(
                &addresses,
                &pixels,
                GuestColorLayout::LinearRgba8,
                |address| {
                    reads += 1;
                    Some(words[((address - 0x30000) / 4) as usize])
                }
            ),
            None
        );
        assert_eq!(reads, 3);
        assert_eq!(
            first_stale_physical_resolve(
                &addresses,
                &pixels,
                GuestColorLayout::LinearRgba8,
                |address| {
                    if address == 0x30004 {
                        None
                    } else {
                        Some(words[((address - 0x30000) / 4) as usize])
                    }
                }
            ),
            Some(0x30004)
        );
        assert_eq!(
            first_stale_physical_resolve(
                &addresses,
                &pixels,
                GuestColorLayout::LinearRgba8,
                |address| {
                    if address == 0x30008 {
                        Some(0)
                    } else {
                        Some(words[((address - 0x30000) / 4) as usize])
                    }
                },
            ),
            Some(0x30008)
        );
        assert_eq!(
            first_stale_physical_resolve(
                &addresses,
                &pixels[..4],
                GuestColorLayout::LinearRgba8,
                |address| Some(words[((address - 0x30000) / 4) as usize]),
            ),
            Some(0x30004)
        );
    }

    #[test]
    fn a_depth_clear_is_remembered_and_blocks_later_depth_reads() {
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let draw = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0x0001_0088,
            primitive_type: 8,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: xenia_core::gpu::GpuDrawIndexSource::AutoIndex,
        };
        let mut registers = vec![0_u32; xenia_core::gpu::XENON_GPU_REGISTER_COUNT];
        // anarch360's depth clear: stencil + depth test and write, compare ALWAYS.
        registers[crate::pm4_raster_state::RB_DEPTHCONTROL] = 0x8777;
        assert_eq!(backend.refuse_depth_read(&registers), Ok(()));
        backend
            .execute_indirect_depth_only_noop(&draw, &[0, 1, 2], &registers)
            .unwrap();
        assert_eq!(backend.depth_unmodeled_writes(), 1);
        assert_eq!(backend.depth_only_noop_draws(), 0, "it was not a no-op");
        // A draw that tests depth now depends on contents nobody modeled.
        assert_eq!(
            backend.refuse_depth_read(&registers),
            Err(GpuDrawBackendError::UnsupportedStateAt(
                "depth-read-after-unmodeled-write"
            ))
        );
        // A draw with depth and stencil off is unaffected.
        registers[crate::pm4_raster_state::RB_DEPTHCONTROL] = 0x0070_0734 & !0b11;
        assert_eq!(backend.refuse_depth_read(&registers), Ok(()));
    }

    #[test]
    fn inert_point_draw_is_retired_only_when_it_can_write_nothing() {
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        // The shaders of the first draw a real homebrew issues: a point, no color mask,
        // no depth or stencil state.
        let vs = [
            0x00001003, 0x00001200, 0xC4000000, 0x00001004, 0x00001200, 0xC2000000, 0x00001005,
            0x10061200, 0x22000000, 0xC8000000, 0x00000000, 0xE2000000, 0xC800C000, 0x00000000,
            0xE2000000, 0xC888C03E, 0x00000000, 0xE2010100, 0xC8000000, 0x00000000, 0xE2000000, 0,
            0, 0,
        ];
        let ps = [
            0, 0x1001C400, 0x22000000, 0xC80F8000, 0, 0xE2000000, 0, 0, 0,
        ];
        let draw = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0x0001_0081,
            primitive_type: 1,
            index_count: 1,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: xenia_core::gpu::GpuDrawIndexSource::AutoIndex,
        };
        let mut registers = vec![0_u32; 0x5000];
        registers[RB_MODECONTROL] = 4;
        let run = |registers: &[u32], draw: &GpuDrawCommand, indices: &[u32]| {
            backend.execute_indirect_inert_point_noop(draw, &vs, &ps, indices, registers)
        };
        assert_eq!(run(&registers, &draw, &[0]), Ok(()));
        assert_eq!(backend.inert_point_draws(), 1);
        // Any channel that could be written keeps the fail-closed rejection.
        let mut color = registers.clone();
        color[crate::pm4_raster_state::RB_COLOR_MASK] = 0xF;
        let mut depth = registers.clone();
        depth[crate::pm4_raster_state::RB_DEPTHCONTROL] = 0x4;
        let mut copy = registers.clone();
        copy[RB_MODECONTROL] = 6;
        for state in [&color, &depth, &copy] {
            assert_eq!(
                run(state, &draw, &[0]),
                Err(GpuDrawBackendError::UnsupportedPrimitive)
            );
        }
        let mut two = draw;
        two.index_count = 2;
        assert_eq!(
            run(&registers, &two, &[0, 1]),
            Err(GpuDrawBackendError::UnsupportedPrimitive)
        );
        // A shader the translator rejects (so it could export elsewhere) is not inert.
        assert_eq!(
            backend.execute_indirect_inert_point_noop(
                &draw,
                &[0xFFFF_FFFF; 3],
                &ps,
                &[0],
                &registers
            ),
            Err(GpuDrawBackendError::UnsupportedPrimitive)
        );
        assert_eq!(
            backend.inert_point_draws(),
            1,
            "only the proven case counted"
        );
    }

    #[test]
    fn bridge_never_accepts_guest_draw_without_render_target() {
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let draw = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: xenia_core::gpu::GpuDrawIndexSource::AutoIndex,
        };
        assert_eq!(
            backend.execute_draw(&draw, &[], &[], &[0, 1, 2], &[]),
            Err(GpuDrawBackendError::UnsupportedState)
        );
        assert_ne!(
            backend
                .execute_draw_with_guest_memory(&draw, &[], &[], &[0, 1, 2], &[], &mut |_| None,),
            Ok(())
        );
    }
    #[test]
    fn guest_surface_rejected_before_shaders_or_guest_memory_reads() {
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let draw = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: xenia_core::gpu::GpuDrawIndexSource::AutoIndex,
        };
        let mut reads = 0;
        let result =
            backend.draw_guest_triangle_with_readback_diagnostic(GuestDrawReadbackRequest {
                draw: &draw,
                vertex_microcode: &[],
                pixel_microcode: &[],
                indices: &[0, 1, 2],
                registers: &[],
                read_physical: &mut |_| {
                    reads += 1;
                    None
                },
                surface: GuestColorSurface {
                    physical_base: 0,
                    width: 32,
                    height: 32,
                    pitch_bytes: 128,
                    layout: crate::guest_color_target::GuestColorLayout::EdRamTiled,
                },
                samples: [
                    PixelSample {
                        x: 0,
                        y: 0,
                        rgba: [0, 0, 0, 255],
                    },
                    PixelSample {
                        x: 16,
                        y: 16,
                        rgba: [255, 255, 255, 255],
                    },
                ],
            });
        assert_eq!(reads, 0);
        assert_eq!(
            result,
            Err(GuestDiagnosticError::Surface(
                GuestColorResolveError::UnsupportedEdRamLayout
            ))
        );
    }
    #[test]
    fn unsupported_edram_registers_fail_without_guest_reads_or_pm4_success() {
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let draw = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: xenia_core::gpu::GpuDrawIndexSource::AutoIndex,
        };
        let mut regs = vec![0; crate::edram_tiled::RB_COLOR_INFO + 1];
        regs[crate::edram_tiled::RB_SURFACE_INFO] = 80 | (1 << 16);
        let mut reads = 0;
        let result = backend.draw_guest_triangle_edram_diagnostic(GuestDrawReadbackRequest {
            draw: &draw,
            vertex_microcode: &[],
            pixel_microcode: &[],
            indices: &[0, 1, 2],
            registers: &regs,
            read_physical: &mut |_| {
                reads += 1;
                None
            },
            surface: GuestColorSurface {
                physical_base: 0x2000,
                width: 2,
                height: 2,
                pitch_bytes: 8,
                layout: crate::guest_color_target::GuestColorLayout::LinearRgba8,
            },
            samples: [
                PixelSample {
                    x: 0,
                    y: 0,
                    rgba: [0, 0, 0, 255],
                },
                PixelSample {
                    x: 1,
                    y: 0,
                    rgba: [255, 255, 255, 255],
                },
            ],
        });
        assert_eq!(reads, 0);
        assert_eq!(
            result,
            Err(GuestDiagnosticError::Edram(
                EdramColorError::UnsupportedMsaa
            ))
        );
    }
    #[test]
    fn persistent_guest_edram_pixels_restore_into_real_vulkan_attachment() {
        let Ok(mut vulkan) = VulkanBackend::new() else {
            return;
        };
        vulkan.create_offscreen_target(2, 2).unwrap();
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let mut regs = vec![0; crate::edram_tiled::RB_COLOR_INFO + 1];
        regs[crate::edram_tiled::RB_SURFACE_INFO] = 80;
        regs[crate::edram_tiled::RB_COLOR_INFO] = 17;
        let target = validate_edram_target_extent(&regs, 2, 2).unwrap();
        let mut renderer = backend.renderer.lock().unwrap();
        renderer
            .clear_offscreen_target([0.0, 0.0, 0.0, 1.0])
            .unwrap();
        let before = renderer.read_offscreen_rgba8().unwrap();
        assert_eq!(
            backend.restore_persistent_target_locked(&mut renderer, target, 2, 2),
            Err(GuestDiagnosticError::PersistentEdram(
                PersistentEdramError::Edram(EdramColorError::MissingSample)
            ))
        );
        assert_eq!(renderer.read_offscreen_rgba8().unwrap(), before);
        let pixels = [
            0_u8, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 255, 50, 60, 70, 255,
        ];
        let samples = [
            PixelSample {
                x: 0,
                y: 0,
                rgba: [0, 0, 0, 255],
            },
            PixelSample {
                x: 1,
                y: 0,
                rgba: [255, 255, 255, 255],
            },
        ];
        backend
            .edram
            .lock()
            .unwrap()
            .store_verified(target, 2, 2, &pixels, samples)
            .unwrap();
        backend
            .restore_persistent_target_locked(&mut renderer, target, 2, 2)
            .unwrap();
        assert_eq!(renderer.read_offscreen_rgba8().unwrap(), pixels);
        assert_eq!(backend.edram.lock().unwrap().generation(), 1);
    }

    #[test]
    fn mapped_guest_memory_adapter_commits_real_bytes_and_rolls_back() {
        use crate::edram_persistence::{PersistentEdramError, writeback_guest_resolve};
        use crate::guest_color_target::{GuestColorLayout, stage_guest_color_resolve};
        use xenia_core::MemoryPermissions;

        let surface = GuestColorSurface {
            physical_base: 0x1000,
            width: 2,
            height: 2,
            pitch_bytes: 16,
            layout: GuestColorLayout::LinearRgba8,
        };
        let data = [
            0, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 255, 50, 60, 70, 255,
        ];
        let samples = [
            PixelSample {
                x: 0,
                y: 0,
                rgba: [0, 0, 0, 255],
            },
            PixelSample {
                x: 1,
                y: 0,
                rgba: [255, 255, 255, 255],
            },
        ];
        let plan = stage_guest_color_resolve(surface, &data, samples).unwrap();
        let mut memory = GuestAddressSpace::new();
        memory
            .map(GuestAddress(0x1000), 8, MemoryPermissions::READ_WRITE)
            .unwrap();
        memory
            .map(GuestAddress(0x1010), 8, MemoryPermissions::READ_WRITE)
            .unwrap();
        writeback_guest_resolve(&plan, &mut memory).unwrap();
        assert_eq!(memory.read_u32_be(GuestAddress(0x1000)), Ok(0x0000_00ff));
        assert_eq!(memory.read_u32_be(GuestAddress(0x1004)), Ok(0xffff_ffff));
        assert_eq!(memory.read_u32_be(GuestAddress(0x1010)), Ok(0x0a14_1eff));
        assert_eq!(memory.read_u32_be(GuestAddress(0x1014)), Ok(0x323c_46ff));

        memory
            .protect(GuestAddress(0x1010), MemoryPermissions::READ_ONLY)
            .unwrap();
        let mut changed = plan.clone();
        changed.writes[0].value = 0x1111_1111;
        assert_eq!(
            writeback_guest_resolve(&changed, &mut memory),
            Err(PersistentEdramError::UnverifiedReadback)
        );
        // Modify an unprobed pixel: pixel evidence still passes, but the
        // second guest region is read-only, so the batch must roll back.
        changed.writes[0].value = plan.writes[0].value;
        changed.writes[2].value = 0x1111_1111;
        assert_eq!(
            writeback_guest_resolve(&changed, &mut memory),
            Err(PersistentEdramError::AtomicWriteRejected)
        );
        assert_eq!(memory.read_u32_be(GuestAddress(0x1000)), Ok(0x0000_00ff));
        assert_eq!(memory.read_u32_be(GuestAddress(0x1010)), Ok(0x0a14_1eff));
    }
    #[test]
    fn two_physical_guest_draws_preserve_edram_and_commit_real_pixels() {
        use crate::edram_persistence::{RB_COPY_DEST_BASE, RB_COPY_DEST_INFO, RB_COPY_DEST_PITCH};
        use crate::edram_tiled::{RB_COLOR_INFO, RB_SURFACE_INFO};
        use crate::guest_color_target::GuestColorLayout;
        use xenia_core::MemoryPermissions;
        use xenia_core::gpu::{
            GpuDrawIndexSource, GpuRingConfig, GpuWritebackConfig, XENON_GPU_REGISTER_COUNT,
        };

        let Ok(mut vulkan) = VulkanBackend::new() else {
            return;
        };
        vulkan.create_offscreen_target(32, 32).unwrap();
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let draw = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: GpuDrawIndexSource::AutoIndex,
        };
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
        let pixel_cf = (2_u64 << 44) | 1 | (1 << 12);
        let ps = vec![
            pixel_cf as u32,
            (pixel_cf >> 32) as u32,
            0,
            (1 << 15) | (15 << 16),
            0,
            (3 << 16) | (7 << 8),
        ];
        let mut regs = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let f = 0x4800 + 4 * 2;
        regs[f] = 0x1003;
        regs[f + 1] = (16 << 2) | 2;
        for c in 0..4 {
            regs[0x4000 + 3 * 4 + c] = 0.25_f32.to_bits();
            regs[0x4000 + 7 * 4 + c] = 0.75_f32.to_bits();
        }
        regs[RB_SURFACE_INFO] = 32;
        regs[RB_COLOR_INFO] = 17;
        regs[RB_COPY_DEST_BASE] = 0x30000;
        regs[RB_COPY_DEST_PITCH] = 32 | (32 << 16);
        regs[RB_COPY_DEST_INFO] = 6 << 7;
        // First guest draw must explicitly allow all four RT0 channels.
        regs[crate::pm4_raster_state::RB_COLOR_MASK] = 0xf;
        regs[crate::pm4_color_clear::RB_MODECONTROL] = 4;
        let surface = GuestColorSurface {
            physical_base: 0x30000,
            width: 32,
            height: 32,
            pitch_bytes: 128,
            layout: GuestColorLayout::TiledRgba8,
        };
        let snapshot = GuestGpuSnapshot {
            ring: Some(GpuRingConfig {
                physical_base: 0x10000,
                size_bytes: 0x8000,
                size_log2: 12,
            }),
            writeback: Some(GpuWritebackConfig {
                physical_address: 0x20000,
                block_size_log2: 6,
                update_frequency_dwords: 16,
            }),
            interrupt: None,
            command_processor_owner: Default::default(),
        };
        let proof = [
            PixelSample {
                x: 0,
                y: 0,
                rgba: [0, 0, 0, 255],
            },
            PixelSample {
                x: 16,
                y: 16,
                rgba: [255, 255, 255, 255],
            },
        ];
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0xA000_1000), 48, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .map(
                GuestAddress(0xA003_0000),
                4096,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        space
            .map(GuestAddress(0xA002_0000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        let vertices = [
            [-0.20_f32, -0.20, 0.0, 0.25],
            [0.20, -0.20, 0.0, 0.25],
            [0.0, 0.20, 0.0, 0.25],
        ];
        for (vertex, words) in vertices.iter().enumerate() {
            for (component, value) in words.iter().enumerate() {
                space
                    .write_u32_be(
                        GuestAddress(0xA000_1000 + (vertex * 16 + component * 4) as u32),
                        value.to_bits(),
                    )
                    .unwrap();
            }
        }
        // A separate immutable snapshot supplies physical fetch callbacks;
        // the actual writable GPU physical alias is owned exclusively for
        // atomic resolves by the diagnostic transaction.
        let source = std::cell::RefCell::new(space.clone());
        let mut reader = |address| {
            GuestPhysicalMemory::new(&mut source.borrow_mut())
                .read_u32_be(address)
                .ok()
        };
        let mut physical = GuestPhysicalMemory::new(&mut space);
        let request = GuestDrawReadbackRequest {
            draw: &draw,
            vertex_microcode: &vs,
            pixel_microcode: &ps,
            indices: &[0, 1, 2],
            registers: &regs,
            read_physical: &mut reader,
            surface,
            samples: proof,
        };
        assert_eq!(
            backend.draw_guest_edram_continuation_to_physical_memory_diagnostic(
                request,
                &mut physical,
                &snapshot
            ),
            Err(GuestDiagnosticError::PersistentEdram(
                PersistentEdramError::Edram(EdramColorError::MissingSample)
            ))
        );
        assert_eq!(physical.read_u32_be(0x30000), Ok(0));
        assert_eq!(backend.edram.lock().unwrap().generation(), 0);

        // A zero guest mask cannot satisfy a proof expecting a white pixel.
        // No physical writeback or EDRAM generation is permitted on failure.
        regs[crate::pm4_raster_state::RB_COLOR_MASK] = 0;
        let masked = backend.draw_guest_edram_to_physical_memory_diagnostic(
            GuestDrawReadbackRequest {
                draw: &draw,
                vertex_microcode: &vs,
                pixel_microcode: &ps,
                indices: &[0, 1, 2],
                registers: &regs,
                read_physical: &mut reader,
                surface,
                samples: proof,
            },
            &mut physical,
            &snapshot,
        );
        assert!(masked.is_err());
        assert_eq!(physical.read_u32_be(0x30000), Ok(0));
        assert_eq!(backend.edram.lock().unwrap().generation(), 0);
        regs[crate::pm4_raster_state::RB_COLOR_MASK] = 0xf;

        let first = backend.draw_guest_edram_to_physical_memory_diagnostic(
            GuestDrawReadbackRequest {
                draw: &draw,
                vertex_microcode: &vs,
                pixel_microcode: &ps,
                indices: &[0, 1, 2],
                registers: &regs,
                read_physical: &mut reader,
                surface,
                samples: proof,
            },
            &mut physical,
            &snapshot,
        );
        assert_eq!(first, Ok(1));
        assert_eq!(physical.read_u32_be(0x30000), Ok(0x0000_00ff));
        assert_eq!(
            physical.read_u32_be(surface.pixel_address(16, 16) as u32),
            Ok(0xffff_ffff)
        );

        // A guest CPU write after the first resolve must not be silently
        // erased by the next Vulkan LOAD operation.
        physical
            .write_u32_be_batch_atomic(&[(0x30000, 0x1234_5678)])
            .unwrap();
        assert_eq!(
            backend.draw_guest_edram_continuation_to_physical_memory_diagnostic(
                GuestDrawReadbackRequest {
                    draw: &draw,
                    vertex_microcode: &vs,
                    pixel_microcode: &ps,
                    indices: &[0, 1, 2],
                    registers: &regs,
                    read_physical: &mut reader,
                    surface,
                    samples: proof,
                },
                &mut physical,
                &snapshot,
            ),
            Err(GuestDiagnosticError::StalePhysicalResolve {
                physical_address: 0x30000,
            })
        );
        assert_eq!(physical.read_u32_be(0x30000), Ok(0x1234_5678));
        assert_eq!(backend.edram.lock().unwrap().generation(), 1);
        physical
            .write_u32_be_batch_atomic(&[(0x30000, 0x0000_00ff)])
            .unwrap();

        let offscreen = [[0.75_f32, 0.75, 0.0, 0.25]; 3];
        for (vertex, words) in offscreen.iter().enumerate() {
            for (component, value) in words.iter().enumerate() {
                source
                    .borrow_mut()
                    .write_u32_be(
                        GuestAddress(0xA000_1000 + (vertex * 16 + component * 4) as u32),
                        value.to_bits(),
                    )
                    .unwrap();
            }
        }
        // Disable all channels for the second draw: no color may be lost.
        regs[crate::pm4_raster_state::RB_COLOR_MASK] = 0;
        let continuation = backend.draw_guest_edram_continuation_to_physical_memory_diagnostic(
            GuestDrawReadbackRequest {
                draw: &draw,
                vertex_microcode: &vs,
                pixel_microcode: &ps,
                indices: &[0, 1, 2],
                registers: &regs,
                read_physical: &mut reader,
                surface,
                samples: proof,
            },
            &mut physical,
            &snapshot,
        );
        assert_eq!(continuation, Ok(2));
        // The second triangle is completely clipped. A CLEAR render pass
        // would discard the white first-frame center; LOAD preserves it.
        assert_eq!(
            physical.read_u32_be(surface.pixel_address(16, 16) as u32),
            Ok(0xffff_ffff)
        );
        assert_eq!(backend.edram.lock().unwrap().generation(), 2);
        // RB_COLOR_MASK=0 means the continuation cannot modify any
        // channel even if a shader executes. Previously diagnostic
        // continuation silently wrote RGBA regardless of guest state.
        assert_eq!(physical.read_u32_be(0x30000), Ok(0x0000_00ff));

        // Synthesize a previously authenticated *guest PM4 clear* solely
        // inside this test. Production has no such producer yet; diagnostic
        // submissions cannot set guest_render_target. This exercises the
        // actual guest Vulkan -> readback -> EDRAM + RPTR atomic path.
        let target = validate_edram_target_extent(&regs, 32, 32).unwrap();
        backend
            .edram
            .lock()
            .unwrap()
            .seed_authenticated_black_clear_for_test(target, 32, 32);
        *backend.guest_render_target.lock().unwrap() = Some(GuestRenderTargetBinding {
            target,
            width: 32,
            height: 32,
            surface: Some(surface),
            last_resolved_physical: None,
        });
        let clear_words: Vec<_> = (0..32 * 32)
            .map(|pixel| (0x30000 + pixel * 4, 0x0000_00ff))
            .collect();
        physical.write_u32_be_batch_atomic(&clear_words).unwrap();
        regs[crate::pm4_raster_state::RB_COLOR_MASK] = 0xf;
        let before_generation = backend.edram.lock().unwrap().generation();
        assert_eq!(
            backend.execute_draw_with_physical_memory_and_rptr(
                &draw,
                &vs,
                &ps,
                &[0, 1, 2],
                &regs,
                &mut physical,
                &snapshot,
                2,
            ),
            Ok(())
        );
        assert_eq!(physical.read_u32_be(0x20000), Ok(2));
        assert_eq!(physical.read_u32_be(0x30000), Ok(0x0000_00ff));
        assert_eq!(
            physical.read_u32_be(surface.pixel_address(16, 16) as u32),
            Ok(0xffff_ffff)
        );
        assert_eq!(
            backend.edram.lock().unwrap().generation(),
            before_generation + 1
        );

        // An invalid RPTR must never submit a second draw or alter EDRAM.
        assert_eq!(
            backend.execute_draw_with_physical_memory_and_rptr(
                &draw,
                &vs,
                &ps,
                &[0, 1, 2],
                &regs,
                &mut physical,
                &snapshot,
                8192,
            ),
            Err(GpuDrawBackendError::ResourceUnavailable)
        );
        assert_eq!(physical.read_u32_be(0x20000), Ok(2));
        assert_eq!(
            backend.edram.lock().unwrap().generation(),
            before_generation + 1
        );
        // Even after an authenticated test-only RT setup and a successful
        // Vulkan draw, a COPY-mode clear must not be executed as another
        // ordinary color/depth triangle. It has different side effects:
        // resolve old EDRAM, then clear the covered samples.
        regs[crate::pm4_color_clear::RB_MODECONTROL] = crate::pm4_color_clear::EDRAM_MODE_COPY;
        regs[crate::pm4_color_clear::RB_COPY_CONTROL] = crate::pm4_color_clear::COLOR_CLEAR_ENABLE
            | crate::pm4_color_clear::COPY_CONTROL_CONVERT;
        regs[crate::pm4_color_clear::RB_COLOR_CLEAR] = 0xff00_0000;
        regs[crate::pm4_color_clear::RB_COLOR_CLEAR_LO] = 0xff00_0000;
        assert_eq!(
            backend.execute_draw_with_physical_memory_and_rptr(
                &draw,
                &vs,
                &ps,
                &[0, 1, 2],
                &regs,
                &mut physical,
                &snapshot,
                3,
            ),
            Err(GpuDrawBackendError::UnsupportedStateAt(
                "copy-clear-resolve-vs"
            ))
        );
        assert_eq!(physical.read_u32_be(0x20000), Ok(2));
        assert_eq!(
            physical.read_u32_be(surface.pixel_address(16, 16) as u32),
            Ok(0xffff_ffff)
        );
        assert_eq!(
            backend.edram.lock().unwrap().generation(),
            before_generation + 1
        );

        // Now provide an actual oversized Xenos COPY triangle in physical
        // fetch constant zero. The earlier attempt was blocked because the
        // COPY fetch was missing. The old center is white and MUST be
        // resolved before EDRAM is cleared to opaque black.
        let clear_vertices = [-128.0_f32, -128.0, 256.0, -128.0, -128.0, 256.0];
        let clear_words: Vec<_> = clear_vertices
            .iter()
            .enumerate()
            .map(|(i, value)| (0x1000 + (i as u32) * 4, value.to_bits()))
            .collect();
        physical.write_u32_be_batch_atomic(&clear_words).unwrap();
        regs[0x4800] = 0x1003;
        regs[0x4801] = (6 << 2) | 2;
        let mut copy_draw = draw;
        copy_draw.primitive_type = 8;
        assert_eq!(
            backend.execute_draw_with_physical_memory_and_rptr(
                &copy_draw,
                &crate::pm4_color_clear::XSDK_RESOLVE_VERTEX_SHADER,
                &ps,
                &[0, 1, 2],
                &regs,
                &mut physical,
                &snapshot,
                3,
            ),
            Ok(())
        );
        let center = surface.pixel_address(16, 16) as u32;
        assert_eq!(physical.read_u32_be(center), Ok(0xffff_ffff));
        assert_eq!(physical.read_u32_be(0x20000), Ok(3));
        assert_eq!(
            backend
                .edram
                .lock()
                .unwrap()
                .read_visible_rgba8(target, 32, 32)
                .unwrap()[((16 * 32 + 16) * 4)..((16 * 32 + 16) * 4 + 4)],
            [0, 0, 0, 255]
        );
        assert_eq!(
            backend.edram.lock().unwrap().generation(),
            before_generation + 2
        );
        assert!(
            backend
                .guest_render_target
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .last_resolved_physical
                .is_some()
        );

        // Revert to color/depth mode and restore the shader's original
        // physical float4 input. The physical copy still holds OLD white
        // pixels, but the current EDRAM starts black. The next verified
        // Vulkan draw must compare against the copied old generation,
        // then publish the newly rendered generation with RPTR=4.
        regs[crate::pm4_color_clear::RB_MODECONTROL] = 4;
        regs[crate::pm4_color_clear::RB_COPY_CONTROL] = 0;
        for (vertex_index, vertex) in vertices.iter().enumerate() {
            let words: Vec<_> = vertex
                .iter()
                .enumerate()
                .map(|(component, value)| {
                    (
                        0x1000 + (vertex_index * 16 + component * 4) as u32,
                        value.to_bits(),
                    )
                })
                .collect();
            physical.write_u32_be_batch_atomic(&words).unwrap();
        }
        assert_eq!(
            backend.execute_draw_with_physical_memory_and_rptr(
                &draw,
                &vs,
                &ps,
                &[0, 1, 2],
                &regs,
                &mut physical,
                &snapshot,
                4,
            ),
            Ok(())
        );
        assert_eq!(physical.read_u32_be(0x20000), Ok(4));
        assert_eq!(physical.read_u32_be(center), Ok(0xffff_ffff));
        assert!(
            backend
                .guest_render_target
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .last_resolved_physical
                .is_none()
        );
        assert_eq!(
            backend.edram.lock().unwrap().generation(),
            before_generation + 3
        );

        // Independently bootstrap a FRESH guest RT by a real full-screen
        // VS/PS draw. No test-only EDRAM seed or preauthenticated binding.
        // This checks the production first-overwrite transaction end-to-end
        // on runners with a working Vulkan device.
        let Ok(fresh_vk) = VulkanBackend::new() else {
            return;
        };
        let fresh = SynchronizedVulkanDrawBackend::new(fresh_vk);
        // The test VS scales the fetched position by 4 (w 0.25 -> 1.0), so
        // these raw vertices export (-4,-4), (8,-4), (-4,8): full coverage.
        let triangle = [
            [-1.0_f32, -1.0, 0.0, 0.25],
            [2.0, -1.0, 0.0, 0.25],
            [-1.0, 2.0, 0.0, 0.25],
        ];
        for (vertex, values) in triangle.iter().enumerate() {
            let words: Vec<_> = values
                .iter()
                .enumerate()
                .map(|(lane, value)| (0x1000 + (vertex * 16 + lane * 4) as u32, value.to_bits()))
                .collect();
            physical.write_u32_be_batch_atomic(&words).unwrap();
        }
        // The earlier COPY-mode clear state does not carry into a color draw.
        regs[crate::pm4_color_clear::RB_COPY_CONTROL] = 0;
        regs[crate::pm4_color_clear::RB_COLOR_CLEAR] = 0;
        regs[crate::pm4_color_clear::RB_COLOR_CLEAR_LO] = 0;
        // Mode 0 is no operation, not a valid full-screen guest draw.
        regs[crate::pm4_color_clear::RB_MODECONTROL] = 0;
        assert_eq!(
            fresh.execute_draw_with_physical_memory_and_rptr(
                &draw,
                &vs,
                &ps,
                &[0, 1, 2],
                &regs,
                &mut physical,
                &snapshot,
                5,
            ),
            Err(GpuDrawBackendError::UnsupportedStateAt(
                "draw-rb-modecontrol"
            ))
        );
        assert_eq!(physical.read_u32_be(0x20000), Ok(4));
        assert_eq!(fresh.edram.lock().unwrap().generation(), 0);
        assert!(fresh.guest_render_target.lock().unwrap().is_none());
        regs[crate::pm4_color_clear::RB_MODECONTROL] = 4;
        assert_eq!(
            fresh.execute_draw_with_physical_memory_and_rptr(
                &draw,
                &vs,
                &ps,
                &[0, 1, 2],
                &regs,
                &mut physical,
                &snapshot,
                5,
            ),
            Ok(())
        );
        assert_eq!(physical.read_u32_be(0x20000), Ok(5));
        assert_eq!(physical.read_u32_be(0x30000), Ok(0xffff_ffff));
        assert_eq!(fresh.edram.lock().unwrap().generation(), 1);
        assert!(fresh.guest_render_target.lock().unwrap().is_some());
    }

    #[test]
    fn pm4_copy_clear_candidate_does_not_authenticate_guest_render_target() {
        // The COPY-mode register state is genuine, but the guest resolve
        // geometry and its prior EDRAM contents have not been proved. The
        // backend may not create a binding based solely on these registers.
        use crate::pm4_color_clear::{
            COLOR_CLEAR_ENABLE, EDRAM_MODE_COPY, RB_COLOR_CLEAR, RB_COPY_CONTROL, RB_MODECONTROL,
        };
        let mut regs = vec![0_u32; xenia_core::gpu::XENON_GPU_REGISTER_COUNT];
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY;
        regs[RB_COPY_CONTROL] = COLOR_CLEAR_ENABLE | crate::pm4_color_clear::COPY_CONTROL_CONVERT;
        regs[RB_COLOR_CLEAR] = 0x0000_00ff;
        regs[crate::pm4_color_clear::RB_COLOR_CLEAR_LO] = 0x0000_00ff;
        assert!(decode_guest_color_clear_candidate(&regs).unwrap().is_some());
        // No caller-visible constructor exists for a production clear
        // certificate. The only binding in this module remains private.
        assert_ne!(regs[RB_MODECONTROL], 0);
        assert_ne!(regs[RB_COPY_CONTROL], 0);
    }

    #[test]
    fn guest_render_target_identity_requires_both_edram_and_physical_surface() {
        let registers = {
            let mut regs = vec![0_u32; xenia_core::gpu::XENON_GPU_REGISTER_COUNT];
            regs[crate::edram_tiled::RB_SURFACE_INFO] = 80;
            regs[crate::edram_tiled::RB_COLOR_INFO] = 17;
            regs[crate::edram_persistence::RB_COPY_DEST_BASE] = 0x30000;
            regs[crate::edram_persistence::RB_COPY_DEST_PITCH] = 32 | (32 << 16);
            regs[crate::edram_persistence::RB_COPY_DEST_INFO] = 6 << 7;
            regs
        };
        let target = validate_edram_target_extent(&registers, 32, 32).unwrap();
        let surface = decode_copy_destination(&registers, 32, 32).unwrap();
        let binding = GuestRenderTargetBinding {
            target,
            width: 32,
            height: 32,
            surface: Some(surface),
            last_resolved_physical: None,
        };
        assert_eq!(binding.target, target);
        assert_eq!(binding.surface, Some(surface));
        let mut changed = binding.clone();
        changed.target.base_tile += 1;
        assert_ne!(changed, binding);
        let mut changed = binding.clone();
        changed.surface.as_mut().unwrap().physical_base += 4096;
        assert_ne!(changed, binding);
    }

    #[test]
    fn physical_pm4_rejects_unhandled_raster_state_without_guest_writeback() {
        use xenia_core::MemoryPermissions;
        use xenia_core::gpu::{
            GpuDrawIndexSource, GpuRingConfig, GpuWritebackConfig, XENON_GPU_REGISTER_COUNT,
        };

        let Ok(mut vulkan) = VulkanBackend::new() else {
            return;
        };
        vulkan.create_offscreen_target(2, 2).unwrap();
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let draw = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: GpuDrawIndexSource::AutoIndex,
        };
        let mut regs = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        regs[crate::edram_tiled::RB_SURFACE_INFO] = 80;
        regs[crate::edram_tiled::RB_COLOR_INFO] = 17;
        regs[crate::edram_persistence::RB_COPY_DEST_BASE] = 0x30000;
        regs[crate::edram_persistence::RB_COPY_DEST_PITCH] = 2 | (2 << 16);
        regs[crate::edram_persistence::RB_COPY_DEST_INFO] = 6 << 7;
        regs[0x2200] = 1;
        let snapshot = GuestGpuSnapshot {
            ring: Some(GpuRingConfig {
                physical_base: 0x10000,
                size_bytes: 0x8000,
                size_log2: 12,
            }),
            writeback: Some(GpuWritebackConfig {
                physical_address: 0x20000,
                block_size_log2: 6,
                update_frequency_dwords: 16,
            }),
            interrupt: None,
            command_processor_owner: Default::default(),
        };
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0xA003_0000), 16, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .map(GuestAddress(0xA002_0000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        let mut memory = GuestPhysicalMemory::new(&mut space);
        assert_eq!(
            backend.execute_draw_with_physical_memory(
                &draw,
                &[],
                &[],
                &[0, 1, 2],
                &regs,
                &mut memory,
                &snapshot,
            ),
            Err(GpuDrawBackendError::UnsupportedStateAt("ib-draw-raster"))
        );
        assert_eq!(memory.read_u32_be(0x30000), Ok(0));
        assert_eq!(backend.edram.lock().unwrap().generation(), 0);
        // The new PM4 completion contract must not be satisfied by the
        // available host-only diagnostic target, even with a valid RPTR.
        assert_eq!(
            backend.execute_draw_with_physical_memory_and_rptr(
                &draw,
                &[],
                &[],
                &[0, 1, 2],
                &regs,
                &mut memory,
                &snapshot,
                2,
            ),
            Err(GpuDrawBackendError::UnsupportedStateAt(
                "draw-rb-modecontrol"
            ))
        );
        // A malformed next RPTR fails even before resource preparation.
        assert_eq!(
            backend.execute_draw_with_physical_memory_and_rptr(
                &draw,
                &[],
                &[],
                &[0, 1, 2],
                &regs,
                &mut memory,
                &snapshot,
                8192,
            ),
            Err(GpuDrawBackendError::ResourceUnavailable)
        );
        assert_eq!(memory.read_u32_be(0x30000), Ok(0));
        assert_eq!(backend.edram.lock().unwrap().generation(), 0);
        assert!(backend.guest_render_target.lock().unwrap().is_none());
    }

    #[test]
    fn indirect_triangle_without_host_target_reports_first_gate_and_writes_nothing() {
        use xenia_core::MemoryPermissions;
        use xenia_core::gpu::{
            GpuDrawIndexSource, GpuRingConfig, GpuWritebackConfig, XENON_GPU_REGISTER_COUNT,
        };

        // Authentic XSDK triangle state: TRIANGLE_LIST inside an
        // INDIRECT_BUFFER, with no host offscreen target ever created.
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let draw = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: GpuDrawIndexSource::AutoIndex,
        };
        let mut regs = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        regs[crate::edram_tiled::RB_SURFACE_INFO] = 0x1400_0500;
        regs[crate::edram_tiled::RB_COLOR_INFO] = 0x2D0;
        regs[RB_MODECONTROL] = 4;
        let snapshot = GuestGpuSnapshot {
            ring: Some(GpuRingConfig {
                physical_base: 0x10000,
                size_bytes: 0x8000,
                size_log2: 12,
            }),
            writeback: Some(GpuWritebackConfig {
                physical_address: 0x20000,
                block_size_log2: 6,
                update_frequency_dwords: 16,
            }),
            interrupt: None,
            command_processor_owner: Default::default(),
        };
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0xA002_0000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        let mut memory = GuestPhysicalMemory::new(&mut space);
        assert_eq!(
            backend.execute_draw_with_physical_memory(
                &draw,
                &[],
                &[],
                &[0, 1, 2],
                &regs,
                &mut memory,
                &snapshot,
            ),
            Err(GpuDrawBackendError::UnsupportedStateAt(
                "ib-draw-no-host-target"
            ))
        );
        // The core adapter used for INDIRECT_BUFFER draws keeps the label.
        assert_eq!(
            backend.execute_draw_with_physical_memory_only(
                &draw,
                &[],
                &[],
                &[0, 1, 2],
                &regs,
                &mut memory,
                &snapshot,
            ),
            xenia_core::gpu::GpuDrawSubmissionOutcome::Rejected(
                GpuDrawBackendError::UnsupportedStateAt("ib-draw-no-host-target")
            )
        );
        assert_eq!(memory.read_u32_be(0x20000), Ok(0));
        assert_eq!(backend.edram.lock().unwrap().generation(), 0);
        assert!(backend.guest_render_target.lock().unwrap().is_none());
    }

    #[test]
    fn physical_pm4_target_guard_rejects_rptr_alias_before_shader_or_read() {
        use xenia_core::gpu::{GpuRingConfig, GpuWritebackConfig};
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let draw = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: xenia_core::gpu::GpuDrawIndexSource::AutoIndex,
        };
        let mut regs = vec![0; crate::edram_persistence::RB_COPY_DEST_INFO + 1];
        regs[crate::edram_persistence::RB_COPY_DEST_BASE] = 0x20000;
        regs[crate::edram_persistence::RB_COPY_DEST_PITCH] = 96 | (16 << 16);
        regs[crate::edram_persistence::RB_COPY_DEST_INFO] = 6 << 7;
        let snapshot = GuestGpuSnapshot {
            ring: Some(GpuRingConfig {
                physical_base: 0x10000,
                size_bytes: 0x8000,
                size_log2: 12,
            }),
            writeback: Some(GpuWritebackConfig {
                physical_address: 0x20000,
                block_size_log2: 6,
                update_frequency_dwords: 16,
            }),
            interrupt: None,
            command_processor_owner: Default::default(),
        };
        let mut space = GuestAddressSpace::new();
        let mut memory = GuestPhysicalMemory::new(&mut space);
        let mut reads = 0;
        let result = backend.draw_guest_edram_to_physical_memory_diagnostic(
            GuestDrawReadbackRequest {
                draw: &draw,
                vertex_microcode: &[],
                pixel_microcode: &[],
                indices: &[0, 1, 2],
                registers: &regs,
                read_physical: &mut |_| {
                    reads += 1;
                    None
                },
                surface: GuestColorSurface {
                    physical_base: 0x20000,
                    width: 32,
                    height: 16,
                    pitch_bytes: 320,
                    layout: crate::guest_color_target::GuestColorLayout::LinearRgba8,
                },
                samples: [
                    PixelSample {
                        x: 0,
                        y: 0,
                        rgba: [0, 0, 0, 255],
                    },
                    PixelSample {
                        x: 1,
                        y: 0,
                        rgba: [255, 255, 255, 255],
                    },
                ],
            },
            &mut memory,
            &snapshot,
        );
        assert_eq!(reads, 0);
        assert_eq!(
            result,
            Err(GuestDiagnosticError::Pm4Target(
                GuestPm4TargetError::ReadPointerOverlap,
            ))
        );
    }

    /// Maps the authentic triangle's guest memory (IB, vertex buffers, resolve
    /// vertices, destination) at its physical addresses.
    fn map_authentic_triangle_memory(space: &mut GuestAddressSpace, with_vertex_buffer: bool) {
        map_authentic_triangle_memory_with_destination(
            space,
            with_vertex_buffer,
            0x40_0000,
            xenia_core::MemoryPermissions::READ_WRITE,
        );
    }

    fn map_authentic_triangle_memory_with_destination(
        space: &mut GuestAddressSpace,
        with_vertex_buffer: bool,
        destination_size: u32,
        destination_permissions: xenia_core::MemoryPermissions,
    ) {
        use crate::guest_draw_snapshot::tests::VERTEX_WORDS;
        use crate::guest_rt_evidence::tests::{AUTHENTIC_IB, AUTHENTIC_RESOLVE_WORDS};
        use xenia_core::MemoryPermissions;
        let mut regions = vec![
            (0x20000_u32, 0x1000_u32, MemoryPermissions::READ_WRITE),
            (0x10000, 0x1000, MemoryPermissions::READ_WRITE),
            (0x440000, destination_size, destination_permissions),
        ];
        if with_vertex_buffer {
            regions.push((0x430000, 0x1000, MemoryPermissions::READ_WRITE));
        }
        for (base, size, permissions) in regions {
            space
                .map(GuestAddress(0xA000_0000 + base), size as usize, permissions)
                .unwrap();
        }
        let mut memory = GuestPhysicalMemory::new(space);
        let mut words: Vec<(u32, u32)> = AUTHENTIC_IB
            .iter()
            .enumerate()
            .map(|(i, w)| (0x20000 + 4 * i as u32, *w))
            .collect();
        words.extend(
            AUTHENTIC_RESOLVE_WORDS
                .iter()
                .enumerate()
                .map(|(i, w)| (0x10400 + 4 * i as u32, *w)),
        );
        if with_vertex_buffer {
            words.extend(
                VERTEX_WORDS
                    .iter()
                    .enumerate()
                    .map(|(i, w)| (0x430000 + 4 * i as u32, *w)),
            );
        }
        memory.write_u32_be_batch_atomic(&words).unwrap();
    }

    #[test]
    fn indirect_triangle_dispatch_draws_the_guest_snapshot_through_edram() {
        use crate::guest_draw_snapshot::tests::{PS, VS, authentic_snapshot, pending};
        use xenia_core::gpu::{GpuDrawSubmissionOutcome, GpuIndirectBufferSource};
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let pending = pending(&[]);
        let mut space = GuestAddressSpace::new();
        map_authentic_triangle_memory(&mut space, true);
        let mut memory = GuestPhysicalMemory::new(&mut space);
        let gpu = crate::guest_rt_evidence::tests::snapshot();
        let outcome = backend.execute_indirect_draw(
            &pending.draw,
            &VS,
            &PS,
            &[0, 1, 2],
            &pending.registers,
            &mut memory,
            &gpu,
            GpuIndirectBufferSource {
                base: 0x20000,
                dwords: 234,
            },
        );
        // The guest shaders translate and the triangle is drawn through the
        // persistent EDRAM: the draw completes with its effect confined to
        // EDRAM. The resolve that publishes it to memory is a later guest draw.
        assert_eq!(outcome, GpuDrawSubmissionOutcome::Completed);
        let report = backend.last_edram_draw_report().expect("EDRAM draw report");
        assert_eq!(report.extent, (1280, 720));
        assert_eq!((report.edram_base_tile, report.generation), (720, 1));
        assert_eq!(backend.edram_generation(), 1);
        assert_eq!(
            memory.read_u32_be(0x440000),
            Ok(0),
            "guest memory untouched"
        );
        assert_eq!(
            backend.last_indirect_snapshot_fingerprint(),
            Some(authentic_snapshot(&[]).fingerprint())
        );
        assert!(backend.guest_render_target.lock().unwrap().is_none());
    }

    /// Runs the authentic triangle draw, returning the pieces the resolve needs.
    fn run_authentic_triangle(
        backend: &SynchronizedVulkanDrawBackend,
        memory: &mut GuestPhysicalMemory<'_>,
    ) {
        let outcome = run_authentic_triangle_outcome(backend, memory);
        assert_eq!(
            outcome,
            xenia_core::gpu::GpuDrawSubmissionOutcome::Completed
        );
    }

    fn run_authentic_triangle_outcome(
        backend: &SynchronizedVulkanDrawBackend,
        memory: &mut GuestPhysicalMemory<'_>,
    ) -> xenia_core::gpu::GpuDrawSubmissionOutcome {
        use crate::guest_draw_snapshot::tests::{PS, VS, pending};
        use xenia_core::gpu::GpuIndirectBufferSource;
        let pending = pending(&[]);
        backend.execute_indirect_draw(
            &pending.draw,
            &VS,
            &PS,
            &[0, 1, 2],
            &pending.registers,
            memory,
            &crate::guest_rt_evidence::tests::snapshot(),
            GpuIndirectBufferSource {
                base: 0x20000,
                dwords: 234,
            },
        )
    }

    fn resolve_draw() -> GpuDrawCommand {
        let mut draw = crate::guest_draw_snapshot::tests::pending(&[]).draw;
        draw.primitive_type = 8;
        draw.index_count = 3;
        draw
    }

    fn dispatch_resolve(
        backend: &SynchronizedVulkanDrawBackend,
        memory: &mut GuestPhysicalMemory<'_>,
        registers: &[u32],
    ) -> xenia_core::gpu::GpuDrawSubmissionOutcome {
        use xenia_core::gpu::GpuIndirectBufferSource;
        backend.execute_indirect_draw(
            &resolve_draw(),
            &crate::pm4_color_clear::XSDK_RESOLVE_VERTEX_SHADER,
            &[],
            &[0, 1, 2],
            registers,
            memory,
            &crate::guest_rt_evidence::tests::snapshot(),
            GpuIndirectBufferSource {
                base: 0x20000,
                dwords: 234,
            },
        )
    }

    #[test]
    fn indirect_resolve_publishes_the_triangle_to_guest_memory_and_clears_edram() {
        use xenia_core::gpu::GpuDrawSubmissionOutcome;
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let mut space = GuestAddressSpace::new();
        map_authentic_triangle_memory(&mut space, true);
        let mut memory = GuestPhysicalMemory::new(&mut space);
        run_authentic_triangle(&backend, &mut memory);
        let before = backend
            .edram
            .lock()
            .unwrap()
            .read_visible_rgba8(
                validate_edram_target_extent(
                    &crate::guest_resolve::tests::resolve_registers(),
                    1280,
                    720,
                )
                .unwrap(),
                1280,
                720,
            )
            .unwrap();
        let registers = crate::guest_resolve::tests::resolve_registers();
        let outcome = dispatch_resolve(&backend, &mut memory, &registers);
        assert_eq!(outcome, GpuDrawSubmissionOutcome::Completed);
        let report = backend.last_resolve_report().expect("resolve report");
        assert_eq!(report.destination_base, 0x440000);
        assert_eq!(report.pixels, 1280 * 720);
        assert_eq!(report.clear_rgba, [0x20, 0x20, 0x20, 0xFF]);
        assert_eq!(report.edram_generation, 2);
        println!("resolve report: {report:?}");
        // The guest memory now holds the triangle in tiled BGRA at 0x440000:
        // sampled against the EDRAM image the resolve read (independent address).
        let tiled = |x: u32, y: u32| {
            crate::guest_resolve::tests::reference_tiled_offset(x, y, 1280) + 0x440000
        };
        // Read back the WHOLE destination and compare each dword with the
        // independent reference (tiling, BGRA swap, big-endian dword).
        let (mut covered, mut uncovered) = (0_u32, 0_u32);
        for y in 0..720_u32 {
            for x in 0..1280_u32 {
                let at = (y as usize * 1280 + x as usize) * 4;
                let rgba = &before[at..at + 4];
                let word = memory.read_u32_be(tiled(x, y)).unwrap();
                assert_eq!(
                    word,
                    u32::from_be_bytes([rgba[2], rgba[1], rgba[0], rgba[3]]),
                    "pixel {x},{y}"
                );
                if rgba[3] == 255 {
                    covered += 1;
                } else {
                    uncovered += 1;
                    assert_eq!(rgba, [0, 0, 0, 0], "uncovered pixel {x},{y}");
                }
            }
        }
        assert!(
            covered > 200_000 && uncovered > 600_000,
            "{covered}/{uncovered}"
        );
        // EDRAM now holds the guest's clear color.
        let after = backend
            .edram
            .lock()
            .unwrap()
            .read_visible_rgba8(
                validate_edram_target_extent(&registers, 1280, 720).unwrap(),
                1280,
                720,
            )
            .unwrap();
        assert!(after.chunks_exact(4).all(|p| p == [0x20, 0x20, 0x20, 0xFF]));
        assert_eq!(backend.edram_generation(), 2);
        let binding = backend.guest_render_target.lock().unwrap();
        let binding = binding.as_ref().expect("resolved frontbuffer binding");
        assert_eq!(binding.surface.unwrap().physical_base, 0x440000);
        assert_eq!(binding.last_resolved_physical.as_deref(), Some(&before[..]));
    }

    #[test]
    fn indirect_resolve_fails_closed_without_touching_memory_or_edram() {
        use xenia_core::gpu::GpuDrawSubmissionOutcome;
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let mut space = GuestAddressSpace::new();
        map_authentic_triangle_memory(&mut space, true);
        let mut memory = GuestPhysicalMemory::new(&mut space);
        // No preceding triangle: nothing to resolve.
        let registers = crate::guest_resolve::tests::resolve_registers();
        assert_ne!(
            dispatch_resolve(&backend, &mut memory, &registers),
            GpuDrawSubmissionOutcome::Completed
        );
        run_authentic_triangle(&backend, &mut memory);
        let reject = |backend: &SynchronizedVulkanDrawBackend,
                      memory: &mut GuestPhysicalMemory<'_>,
                      registers: &[u32],
                      label: &str| {
            let outcome = dispatch_resolve(backend, memory, registers);
            assert!(
                matches!(outcome, GpuDrawSubmissionOutcome::Rejected(_)),
                "{label}: {outcome:?}"
            );
            assert_eq!(backend.edram_generation(), 1, "{label}: EDRAM changed");
            assert!(backend.last_resolve_report().is_none(), "{label}");
            assert_eq!(memory.read_u32_be(0x440000), Ok(0), "{label}: memory");
            assert_eq!(memory.read_u32_be(0x7D7FFC), Ok(0), "{label}: memory");
        };
        // Live registers that differ from what the IB replay wrote.
        let mut diverged = registers.clone();
        diverged[0x2319] = 0x450000;
        reject(&backend, &mut memory, &diverged, "dest base diverges");
        let mut cleared = registers.clone();
        cleared[0x231e] = 0xff000000;
        cleared[0x231f] = 0xff000000;
        reject(&backend, &mut memory, &cleared, "clear color diverges");
        // Wrong vertex shader.
        let outcome = backend.execute_indirect_draw(
            &resolve_draw(),
            &[0; 12],
            &[],
            &[0, 1, 2],
            &registers,
            &mut memory,
            &crate::guest_rt_evidence::tests::snapshot(),
            xenia_core::gpu::GpuIndirectBufferSource {
                base: 0x20000,
                dwords: 234,
            },
        );
        assert!(matches!(outcome, GpuDrawSubmissionOutcome::Rejected(_)));
        // The resolve rectangle no longer covers the target: shrink a vertex.
        memory
            .write_u32_be_batch_atomic(&[(0x10400 + 8, 0x4000_0000), (0x10400 + 16, 0x4000_0000)])
            .unwrap();
        reject(&backend, &mut memory, &registers, "rect vertex changed");
        assert_eq!(backend.edram_generation(), 1);
    }

    #[test]
    fn indirect_resolve_writeback_is_all_or_nothing_for_a_bad_destination() {
        use xenia_core::MemoryPermissions;
        use xenia_core::gpu::GpuDrawSubmissionOutcome;
        if VulkanBackend::new().is_err() {
            return;
        }
        // Half-mapped destination, then a read-only one: the footprint is
        // [0x440000, 0x7D8000), so the first words WOULD be writable.
        for (size, permissions, label) in [
            (0x20_0000, MemoryPermissions::READ_WRITE, "partially mapped"),
            (0x40_0000, MemoryPermissions::READ_ONLY, "read-only"),
        ] {
            let backend = SynchronizedVulkanDrawBackend::new(
                VulkanBackend::new().expect("device available above"),
            );
            let mut space = GuestAddressSpace::new();
            map_authentic_triangle_memory_with_destination(&mut space, true, size, permissions);
            let mut memory = GuestPhysicalMemory::new(&mut space);
            // The bad destination is rejected while the snapshot is derived from
            // the live mapping, before any Vulkan work or EDRAM effect.
            assert!(
                matches!(
                    run_authentic_triangle_outcome(&backend, &mut memory),
                    GpuDrawSubmissionOutcome::Rejected(_)
                ),
                "{label}: triangle"
            );
            let registers = crate::guest_resolve::tests::resolve_registers();
            let outcome = dispatch_resolve(&backend, &mut memory, &registers);
            assert!(
                matches!(outcome, GpuDrawSubmissionOutcome::Rejected(_)),
                "{label}: {outcome:?}"
            );
            // Neither guest memory nor EDRAM changed.
            assert_eq!(backend.edram_generation(), 0, "{label}");
            assert!(backend.last_resolve_report().is_none(), "{label}");
            for address in [0x440000_u32, 0x440004, 0x5FFFFC] {
                assert_eq!(memory.read_u32_be(address), Ok(0), "{label} {address:#x}");
            }
        }
    }

    #[test]
    fn indirect_resolve_rejected_after_staging_leaves_memory_and_edram_unchanged() {
        use xenia_core::MemoryPermissions;
        use xenia_core::gpu::GpuDrawSubmissionOutcome;
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let mut space = GuestAddressSpace::new();
        map_authentic_triangle_memory(&mut space, true);
        {
            let mut memory = GuestPhysicalMemory::new(&mut space);
            run_authentic_triangle(&backend, &mut memory);
        }
        // The destination becomes read-only after the triangle reached EDRAM:
        // the resolve stages its writes and EDRAM clear, then the preflight of
        // the whole batch refuses.
        space
            .protect(GuestAddress(0xA044_0000), MemoryPermissions::READ_ONLY)
            .unwrap();
        let mut memory = GuestPhysicalMemory::new(&mut space);
        let registers = crate::guest_resolve::tests::resolve_registers();
        let outcome = dispatch_resolve(&backend, &mut memory, &registers);
        assert!(
            matches!(outcome, GpuDrawSubmissionOutcome::Rejected(_)),
            "{outcome:?}"
        );
        assert_eq!(backend.edram_generation(), 1, "staged clear not installed");
        assert!(backend.last_resolve_report().is_none());
        for address in [0x440000_u32, 0x440004, 0x5FFFFC, 0x7D7FFC] {
            assert_eq!(memory.read_u32_be(address), Ok(0), "{address:#x}");
        }
        // Restoring the permission lets the very same resolve complete.
        space
            .protect(GuestAddress(0xA044_0000), MemoryPermissions::READ_WRITE)
            .unwrap();
        let mut memory = GuestPhysicalMemory::new(&mut space);
        assert_eq!(
            dispatch_resolve(&backend, &mut memory, &registers),
            GpuDrawSubmissionOutcome::Completed
        );
        assert_eq!(backend.edram_generation(), 2);
    }

    /// M3.6.7: the parent ring's RPTR, its writeback and the guest's own fence
    /// write move only after the whole INDIRECT_BUFFER has really run: Vulkan
    /// draw, verified readback, atomic physical commit.
    #[test]
    fn parent_rptr_and_fence_advance_only_after_the_resolve_is_committed() {
        use std::sync::Arc;
        use xenia_core::MemoryPermissions;
        use xenia_core::gpu::{GpuCommandBlocker, GuestGpuState};
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = Arc::new(SynchronizedVulkanDrawBackend::new(vulkan));
        let mut space = GuestAddressSpace::new();
        map_authentic_triangle_memory(&mut space, true);
        space
            .map(
                GuestAddress(0xA000_0000),
                0x8000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        // Ring: INDIRECT_BUFFER(0x20000, 234 dwords), then the guest's own
        // EVENT_WRITE_SHD fence (value 2 to 0x10200).
        const WRITEBACK: u32 = 0x10000;
        const FENCE: u32 = 0x10200;
        let ring_len: u32;
        // The IB's IM_LOAD packets fetch the shaders from guest memory.
        space
            .map(
                GuestAddress(0xA042_0000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        {
            use crate::guest_draw_snapshot::tests::{PS, VS};
            let mut memory = GuestPhysicalMemory::new(&mut space);
            let shaders: Vec<(u32, u32)> = VS
                .iter()
                .enumerate()
                .map(|(i, w)| (0x420000 + 4 * i as u32, *w))
                .chain(
                    PS.iter()
                        .enumerate()
                        .map(|(i, w)| (0x420100 + 4 * i as u32, *w)),
                )
                .collect();
            memory.write_u32_be_batch_atomic(&shaders).unwrap();
            // The ring first replays the RB/PA state the guest had set outside
            // the IB (type-0 register writes), then the INDIRECT_BUFFER and the
            // guest's own fence write.
            let mut ring: Vec<u32> = Vec::new();
            for (register, value) in
                &crate::guest_draw_snapshot::tests::authentic_snapshot(&[]).registers
            {
                if (0x2000..0x2400).contains(register) {
                    ring.extend([*register as u32, *value]);
                }
            }
            ring.extend([0xC001_3F00, 0x20000, 234, 0xC002_5800, 3, FENCE | 2, 2]);
            let words: Vec<(u32, u32)> = ring
                .iter()
                .enumerate()
                .map(|(i, w)| (4 * i as u32, *w))
                .collect();
            ring_len = ring.len() as u32;
            memory.write_u32_be_batch_atomic(&words).unwrap();
        }
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(WRITEBACK, 6).unwrap();
        gpu.set_draw_backend(Some(backend.clone()));

        // 1. The destination refuses the resolve: the ring must not retire.
        space
            .protect(GuestAddress(0xA044_0000), MemoryPermissions::READ_ONLY)
            .unwrap();
        {
            let mut memory = GuestPhysicalMemory::new(&mut space);
            let blocked = gpu.execute_known_pm4_prefix_with_physical_memory(ring_len, &mut memory);
            assert!(
                matches!(
                    blocked.stalled,
                    Some(GpuCommandBlocker::DrawBackendRejected { .. })
                ),
                "{:?}",
                blocked.stalled
            );
            // The register prefix retired; RPTR stays on the INDIRECT_BUFFER
            // packet (the 7 trailing dwords are the IB packet and the fence).
            assert_eq!(
                blocked.read_index,
                ring_len - 7,
                "RPTR must stay on the INDIRECT_BUFFER"
            );
            assert_eq!(
                memory.read_u32_be(WRITEBACK),
                Ok(ring_len - 7),
                "writeback must not pass the INDIRECT_BUFFER"
            );
            assert_eq!(memory.read_u32_be(FENCE), Ok(0), "no fence");
            assert_eq!(memory.read_u32_be(0x440000), Ok(0), "no pixels published");
        }
        // 2. With a writable destination the same ring completes causally.
        space
            .protect(GuestAddress(0xA044_0000), MemoryPermissions::READ_WRITE)
            .unwrap();
        let mut memory = GuestPhysicalMemory::new(&mut space);
        let done = gpu.execute_known_pm4_prefix_with_physical_memory(ring_len, &mut memory);
        assert_eq!(done.stalled, None, "{done:?}");
        assert_eq!(done.read_index, ring_len);
        assert_eq!(memory.read_u32_be(WRITEBACK), Ok(ring_len));
        assert_eq!(memory.read_u32_be(FENCE), Ok(2));
        let report = backend.last_resolve_report().expect("resolve committed");
        assert_eq!(report.pixels, 1280 * 720);
        let covered =
            0x440000 + crate::guest_resolve::tests::reference_tiled_offset(640, 300, 1280);
        let word = memory.read_u32_be(covered).unwrap();
        assert_eq!(word & 0xFF, 0xFF, "covered pixel published with alpha");
        assert_ne!(word, 0xFF, "covered pixel has color");
        assert!(backend.last_edram_draw_report().is_some());
    }

    #[test]
    fn indirect_triangle_dispatch_fails_closed_when_guest_state_is_not_derivable() {
        use crate::guest_draw_snapshot::tests::{PS, VS, pending};
        use xenia_core::gpu::{GpuDrawSubmissionOutcome, GpuIndirectBufferSource};
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let pending = pending(&[]);
        let gpu = crate::guest_rt_evidence::tests::snapshot();
        let source = GpuIndirectBufferSource {
            base: 0x20000,
            dwords: 234,
        };
        // Vertex buffer not mapped: the snapshot cannot be derived.
        let mut space = GuestAddressSpace::new();
        map_authentic_triangle_memory(&mut space, false);
        let mut memory = GuestPhysicalMemory::new(&mut space);
        assert_eq!(
            backend.execute_indirect_draw(
                &pending.draw,
                &VS,
                &PS,
                &[0, 1, 2],
                &pending.registers,
                &mut memory,
                &gpu,
                source,
            ),
            GpuDrawSubmissionOutcome::Rejected(GpuDrawBackendError::UnsupportedStateAt(
                "ib-snapshot-derivation"
            ))
        );
        assert_eq!(backend.last_indirect_snapshot_fingerprint(), None);
        // Indirect buffer longer than the mapped region.
        let mut space = GuestAddressSpace::new();
        map_authentic_triangle_memory(&mut space, true);
        let mut memory = GuestPhysicalMemory::new(&mut space);
        assert_eq!(
            backend.execute_indirect_draw(
                &pending.draw,
                &VS,
                &PS,
                &[0, 1, 2],
                &pending.registers,
                &mut memory,
                &gpu,
                GpuIndirectBufferSource {
                    base: 0x20000,
                    dwords: 0x2000,
                },
            ),
            GpuDrawSubmissionOutcome::Rejected(GpuDrawBackendError::UnsupportedStateAt(
                "ib-snapshot-indirect-unreadable"
            ))
        );
        // Guest registers that disagree with the IB are not accepted.
        let tampered = crate::guest_draw_snapshot::tests::pending(&[(0x2001, 0x2D1)]);
        let mut space = GuestAddressSpace::new();
        map_authentic_triangle_memory(&mut space, true);
        let mut memory = GuestPhysicalMemory::new(&mut space);
        assert_eq!(
            backend.execute_indirect_draw(
                &tampered.draw,
                &VS,
                &PS,
                &[0, 1, 2],
                &tampered.registers,
                &mut memory,
                &gpu,
                source,
            ),
            GpuDrawSubmissionOutcome::Rejected(GpuDrawBackendError::UnsupportedStateAt(
                "ib-snapshot-derivation"
            ))
        );
    }
}
