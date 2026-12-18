//! M3.5.4 — render-target evidence derived only from guest registers and
//! guest memory.
//!
//! The first TRIANGLE_LIST of the authentic XSDK triangle executes inside an
//! INDIRECT_BUFFER. Its RT is an EDRAM binding (RB_SURFACE_INFO/RB_COLOR_INFO);
//! the guest memory it ends up in is only named by the *resolve* that follows
//! the draw in the same list. This module replays the PM4 register writes of
//! that list, finds the draw and its resolve, and proves that:
//!
//! * the EDRAM binding (base tile, pitch, extent, format, MSAA) is a coherent
//!   1x RGBA8 range that does not wrap or overlap an enabled depth buffer;
//! * the resolve destination (base, pitch, height, format, layout) matches the
//!   RT extent and lies inside one live, writable guest allocation;
//! * the destination does not alias the ring, the RPTR writeback block, the
//!   indirect buffer or any vertex buffer the draw reads;
//! * the guest's own MakeCoherent range, if present, agrees with the layout.
//!
//! Nothing here touches Vulkan, EDRAM contents, guest memory or RPTR. It is
//! evidence, not execution: it never retires a draw. Register semantics follow
//! Xenia Canary `registers.h`/`xenos.h`; deliberate divergences from Canary
//! (stricter subset) are listed on the individual checks.

use crate::edram_tiled::{
    EDRAM_TILE_COUNT, EDRAM_TILE_HEIGHT, EDRAM_TILE_WIDTH, EdramColorError, RB_COLOR_INFO,
    RB_SURFACE_INFO, decode_edram_color_target, validate_edram_target_extent,
};
use crate::guest_color_target::{
    GuestColorLayout, GuestColorResolveError, GuestColorSurface, validate_guest_color_surface,
};
use crate::pm4_color_clear::RB_MODECONTROL;
use crate::pm4_raster_state::{
    PA_SC_WINDOW_SCISSOR_BR, PA_SC_WINDOW_SCISSOR_TL, RB_DEPTHCONTROL, RasterStateError,
    decode_guest_render_target_extent,
};
use std::collections::BTreeMap;
use xenia_core::gpu::{GuestGpuSnapshot, XENON_GPU_REGISTER_COUNT};

const RB_DEPTH_INFO: usize = 0x2002;
const RB_COPY_CONTROL: usize = 0x2318;
const RB_COPY_DEST_BASE: usize = 0x2319;
const RB_COPY_DEST_PITCH: usize = 0x231A;
const RB_COPY_DEST_INFO: usize = 0x231B;
const COHER_SIZE_HOST: usize = 0x0A2F;
const COHER_BASE_HOST: usize = 0x0A30;
const FETCH_CONSTANT_BASE: usize = 0x4800;
const RB_MODECONTROL_COPY: u32 = 6;
const PM4_DRAW_INDX: u32 = 0x22;
const PM4_DRAW_INDX_2: u32 = 0x36;
/// Packets that write registers through a path this replay does not model.
const UNMODELLED_REGISTER_OPS: [u32; 5] = [0x21, 0x2D, 0x2F, 0x55, 0x56];
/// Guest physical aperture reachable by the GPU.
const PHYSICAL_APERTURE: u64 = 0x2000_0000;
const PA_SU_SC_MODE_CNTL: usize = 0x2205;
const PA_SU_VTX_CNTL: usize = 0x2302;
const PA_SC_WINDOW_OFFSET: usize = 0x2080;
const PA_SC_SCREEN_SCISSOR_TL: usize = 0x200E;
const PA_SC_SCREEN_SCISSOR_BR: usize = 0x200F;
/// D3D9 resolve alignment in pixels (Canary `kResolveAlignmentPixels`).
const RESOLVE_ALIGNMENT: i32 = 8;
/// COHER_* registers are a handshake: the command processor clears the status
/// bits a WAIT_REG_MEM polls, so the captured value legitimately differs from
/// the last IB write. They are excluded from the replay/capture equality.
const COHERENCY_REGISTERS: std::ops::RangeInclusive<usize> = 0x0A29..=0x0A31;

/// A live guest allocation containing a queried physical address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestRegion {
    pub base: u32,
    pub size: u32,
    pub writable: bool,
}

impl GuestRegion {
    fn contains(&self, start: u32, end: u64) -> bool {
        start >= self.base && end <= u64::from(self.base) + u64::from(self.size)
    }
}

pub struct RtEvidenceInput<'a> {
    pub indirect_base: u32,
    pub indirect_words: &'a [u32],
    /// Register file captured when the draw was parked by the command processor.
    pub draw_registers: &'a [u32],
    pub snapshot: &'a GuestGpuSnapshot,
    /// Vertex fetch constant slots the vertex shader reads. Other slots may hold
    /// stale values from earlier draws and are ignored; `None` keeps every slot.
    pub fetched_slots: Option<&'a [u32]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepthEvidence {
    Disabled,
    Enabled { base_tile: u32, end_tile: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VertexBufferEvidence {
    pub slot: u32,
    pub address: u32,
    pub bytes: u32,
    pub region: GuestRegion,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuestRtEvidence {
    pub draw_packet_dword: usize,
    pub resolve_packet_dword: usize,
    pub width: u32,
    pub height: u32,
    pub scissor_tl: u32,
    pub scissor_br: u32,
    pub edram_base_tile: u32,
    pub edram_pitch_tiles: u32,
    pub edram_cols: u32,
    pub edram_rows: u32,
    /// One past the last EDRAM tile used by the color target.
    pub edram_end_tile: u32,
    pub depth: DepthEvidence,
    pub copy_command: u32,
    pub color_clear: bool,
    pub depth_clear: bool,
    pub dest_base: u32,
    pub dest_pitch_pixels: u32,
    pub dest_height_pixels: u32,
    pub dest_layout: GuestColorLayout,
    /// Region the guest resolves, from the RECTANGLE_LIST vertices (Canary rule).
    pub resolve_rect: ResolveRect,
    pub resolve_vertices: [f32; 6],
    pub resolve_vertex_address: u32,
    pub covers_render_target: bool,
    /// Register -> INDIRECT_BUFFER dword that last wrote it before the draw /
    /// the resolve. Registers absent here come from the captured register file.
    pub draw_register_writers: BTreeMap<usize, usize>,
    pub resolve_register_writers: BTreeMap<usize, usize>,
    pub dest_footprint_end: u64,
    pub dest_region: GuestRegion,
    pub indirect_region: GuestRegion,
    pub vertex_buffers: Vec<VertexBufferEvidence>,
    /// MakeCoherent (COHER_BASE_HOST, COHER_SIZE_HOST) written after the
    /// resolve draw, when the guest emitted one.
    pub coherency: Option<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RtEvidenceError {
    MalformedPm4 {
        offset: usize,
    },
    UnmodelledRegisterWrite {
        offset: usize,
        kind: u32,
    },
    NoDrawPacket,
    NoResolveAfterDraw,
    DrawStateMismatch {
        register: usize,
        replayed: u32,
        captured: u32,
    },
    Viewport(RasterStateError),
    Edram(EdramColorError),
    EdramRangeWraps {
        end_tile: u32,
    },
    DepthAliasesColor,
    RtChangedBeforeResolve {
        register: usize,
    },
    UnsupportedResolve(&'static str),
    DestinationSurface(GuestColorResolveError),
    DestinationOutsideAperture,
    DestinationNotInOneWritableRegion,
    VertexBufferNotMapped {
        slot: u32,
    },
    IndirectBufferNotMapped,
    DestinationAliases(&'static str),
    CoherencyMismatch {
        base: u32,
        size: u32,
    },
    ResolveVerticesUnreadable,
    ResolveVerticesNotMapped,
    EmptyResolveRegion,
}

fn type3_op(header: u32) -> u32 {
    (header >> 8) & 0x7F
}

struct Replay {
    /// Registers the IB wrote before the draw: register -> (value, IB dword).
    pre_draw_writes: BTreeMap<usize, (u32, usize)>,
    draw_at: Option<usize>,
    /// Captured register file plus the IB writes between the draw and its resolve.
    resolve_at: Option<(usize, Vec<u32>)>,
    resolve_writers: BTreeMap<usize, usize>,
    coher_after_resolve: BTreeMap<usize, u32>,
}

fn replay_register_writes(words: &[u32], captured: &[u32]) -> Result<Replay, RtEvidenceError> {
    let mut replay = Replay {
        pre_draw_writes: BTreeMap::new(),
        draw_at: None,
        resolve_at: None,
        resolve_writers: BTreeMap::new(),
        coher_after_resolve: BTreeMap::new(),
    };
    // From the draw on, the register file is the captured one: that is the
    // state the command processor actually held, including registers the IB
    // never touches.
    let mut state: Option<Vec<u32>> = None;
    let mut cursor = 0_usize;
    while cursor < words.len() {
        let header = words[cursor];
        let count = (((header >> 16) & 0x3FFF) + 1) as usize;
        let malformed = RtEvidenceError::MalformedPm4 { offset: cursor };
        match header >> 30 {
            0 => {
                if cursor + 1 + count > words.len() {
                    return Err(malformed);
                }
                let base = (header & 0x7FFF) as usize;
                let one_reg = (header >> 15) & 1 != 0;
                for (k, value) in words[cursor + 1..cursor + 1 + count].iter().enumerate() {
                    let register = if one_reg { base } else { base + k };
                    if register >= XENON_GPU_REGISTER_COUNT {
                        return Err(malformed);
                    }
                    let dword = cursor + 1 + k;
                    if replay.resolve_at.is_some() {
                        if COHERENCY_REGISTERS.contains(&register) {
                            replay.coher_after_resolve.insert(register, *value);
                        }
                    } else if let Some(state) = state.as_mut() {
                        state[register] = *value;
                        replay.resolve_writers.insert(register, dword);
                    } else {
                        replay.pre_draw_writes.insert(register, (*value, dword));
                    }
                }
                cursor += 1 + count;
            }
            // Type 1 writes two registers through a path not modelled here.
            1 => {
                return Err(RtEvidenceError::UnmodelledRegisterWrite {
                    offset: cursor,
                    kind: 1,
                });
            }
            2 => cursor += 1,
            _ => {
                if cursor + 1 + count > words.len() {
                    return Err(malformed);
                }
                let op = type3_op(header);
                if UNMODELLED_REGISTER_OPS.contains(&op) && replay.resolve_at.is_none() {
                    return Err(RtEvidenceError::UnmodelledRegisterWrite {
                        offset: cursor,
                        kind: op,
                    });
                }
                if (op == PM4_DRAW_INDX || op == PM4_DRAW_INDX_2) && replay.resolve_at.is_none() {
                    match state.as_ref() {
                        None => {
                            replay.draw_at = Some(cursor);
                            state = Some(captured.to_vec());
                        }
                        Some(current) if current[RB_MODECONTROL] == RB_MODECONTROL_COPY => {
                            replay.resolve_at = Some((cursor, current.clone()));
                        }
                        Some(_) => {}
                    }
                }
                cursor += 1 + count;
            }
        }
    }
    Ok(replay)
}

/// Pixel rectangle covered by a resolve, `x0..x1` by `y0..y1`, end exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolveRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

/// Port of Canary `ui::FloatToD3D11Fixed16p8` (D3D11 float -> 16.8 fixed).
fn float_to_fixed_16p8(value: f32) -> i32 {
    if value.is_nan() || value.abs() < 1.0 / 512.0 {
        return 0;
    }
    if value >= 32768.0 - 1.0 / 256.0 {
        return (1 << 23) - 1;
    }
    if value <= -32768.0 {
        return -32768 * 256;
    }
    let bits = value.to_bits();
    let mut result = ((bits & ((1 << 23) - 1)) | (1 << 23)) as i32;
    if bits >> 31 != 0 {
        result = -result;
    }
    let exponent = ((bits >> 23) & 255) as i32 - 127;
    let extra_bits = (15 - exponent) as u32;
    if extra_bits != 0 {
        let rounding = (1_u32 << (extra_bits - 1)) - 1 + (((result as u32) >> extra_bits) & 1);
        result = (result as u32).wrapping_add(rounding) as i32;
        result >>= extra_bits;
    }
    result
}

fn signed15(value: u32) -> i32 {
    ((value & 0x7FFF) << 17) as i32 >> 17
}

/// The pixel rectangle a Xenos resolve covers, computed as Xenia Canary
/// `draw_util::GetResolveInfo` does: from the three vertices of the
/// RECTANGLE_LIST (top-left rule, half-pixel reversal, window offset,
/// scissor, 8-pixel alignment, surface-pitch clamp).
pub fn canary_resolve_rect(
    regs: &[u32],
    vertices: [f32; 6],
) -> Result<ResolveRect, RtEvidenceError> {
    let half = if regs[PA_SU_VTX_CNTL] & 1 == 0 {
        0.5
    } else {
        0.0
    };
    let fixed = vertices.map(|v| float_to_fixed_16p8(v + half));
    let round = |v: i32| (v + 127) >> 8;
    let mut x0 = round(fixed[0].min(fixed[2]).min(fixed[4]));
    let mut y0 = round(fixed[1].min(fixed[3]).min(fixed[5]));
    let mut x1 = round(fixed[0].max(fixed[2]).max(fixed[4]));
    let mut y1 = round(fixed[1].max(fixed[3]).max(fixed[5]));
    let offset = regs[PA_SC_WINDOW_OFFSET];
    let (off_x, off_y) = (signed15(offset), signed15(offset >> 16));
    if regs[PA_SU_SC_MODE_CNTL] & (1 << 16) != 0 {
        x0 += off_x;
        y0 += off_y;
        x1 += off_x;
        y1 += off_y;
    }
    // GetScissor: window scissor (+ window offset unless disabled) clipped by
    // the screen scissor, never negative.
    let (tl, br) = (regs[PA_SC_WINDOW_SCISSOR_TL], regs[PA_SC_WINDOW_SCISSOR_BR]);
    let add = if tl >> 31 != 0 {
        (0, 0)
    } else {
        (off_x, off_y)
    };
    let (stl, sbr) = (regs[PA_SC_SCREEN_SCISSOR_TL], regs[PA_SC_SCREEN_SCISSOR_BR]);
    let field = |value: u32, shift: u32| ((value >> shift) & 0x3FFF) as i32;
    let left = (field(tl, 0) + add.0).max(field(stl, 0)).max(0);
    let top = (field(tl, 16) + add.1).max(field(stl, 16)).max(0);
    let right = (field(br, 0) + add.0).min(field(sbr, 0)).max(0).max(left);
    let bottom = (field(br, 16) + add.1).min(field(sbr, 16)).max(0).max(top);
    x0 = x0.clamp(left, right);
    y0 = y0.clamp(top, bottom);
    x1 = x1.clamp(left, right);
    y1 = y1.clamp(top, bottom);
    x0 &= !(RESOLVE_ALIGNMENT - 1);
    y0 &= !(RESOLVE_ALIGNMENT - 1);
    x1 = (x1 + RESOLVE_ALIGNMENT - 1) & !(RESOLVE_ALIGNMENT - 1);
    y1 = (y1 + RESOLVE_ALIGNMENT - 1) & !(RESOLVE_ALIGNMENT - 1);
    let pitch_aligned = (regs[RB_SURFACE_INFO] & 0x3FFF & !(RESOLVE_ALIGNMENT as u32 - 1)) as i32;
    if x1 > pitch_aligned {
        x0 = x0.min(pitch_aligned);
        x1 = x1.min(pitch_aligned);
    }
    if y1 - y0 > 8192 {
        y1 = y0 + 8192;
    }
    if x0 >= x1 || y0 >= y1 {
        return Err(RtEvidenceError::EmptyResolveRegion);
    }
    Ok(ResolveRect { x0, y0, x1, y1 })
}

fn edram_range(
    base_tile: u32,
    pitch_tiles: u32,
    width: u32,
    height: u32,
) -> Result<(u32, u32, u32), RtEvidenceError> {
    let cols = width.div_ceil(EDRAM_TILE_WIDTH);
    let rows = height.div_ceil(EDRAM_TILE_HEIGHT);
    let end = u64::from(base_tile) + u64::from(rows - 1) * u64::from(pitch_tiles) + u64::from(cols);
    // Stricter than Canary, which addresses EDRAM periodically: a wrapping
    // range is rejected so the evidence never depends on tile aliasing.
    if end > u64::from(EDRAM_TILE_COUNT) {
        return Err(RtEvidenceError::EdramRangeWraps {
            end_tile: end.min(u64::from(u32::MAX)) as u32,
        });
    }
    Ok((cols, rows, end as u32))
}

fn overlaps(a: (u64, u64), b: (u64, u64)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

/// Derive and cross-check the RT of the first draw in an INDIRECT_BUFFER.
/// `region_of` maps a guest *physical* address to the live allocation that
/// contains it.
pub fn derive_guest_rt_evidence(
    input: &RtEvidenceInput<'_>,
    region_of: &mut dyn FnMut(u32) -> Option<GuestRegion>,
    read_word: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<GuestRtEvidence, RtEvidenceError> {
    let replay = replay_register_writes(input.indirect_words, input.draw_registers)?;
    let draw_packet_dword = replay.draw_at.ok_or(RtEvidenceError::NoDrawPacket)?;
    let (resolve_packet_dword, at_resolve) = replay
        .resolve_at
        .clone()
        .ok_or(RtEvidenceError::NoResolveAfterDraw)?;
    let regs = input.draw_registers;

    // Every register the IB wrote before the draw must hold, in the captured
    // file, the value the IB wrote: the IB describes the captured state.
    let mut draw_register_writers = BTreeMap::new();
    for (&register, &(value, dword)) in &replay.pre_draw_writes {
        draw_register_writers.insert(register, dword);
        if COHERENCY_REGISTERS.contains(&register) {
            continue;
        }
        let captured = regs.get(register).copied().unwrap_or(0);
        if captured != value {
            return Err(RtEvidenceError::DrawStateMismatch {
                register,
                replayed: value,
                captured,
            });
        }
    }

    // --- EDRAM binding -----------------------------------------------------
    let (width, height) =
        decode_guest_render_target_extent(regs).map_err(RtEvidenceError::Viewport)?;
    let target = decode_edram_color_target(regs).map_err(RtEvidenceError::Edram)?;
    validate_edram_target_extent(regs, width, height).map_err(RtEvidenceError::Edram)?;
    let (cols, rows, edram_end_tile) =
        edram_range(target.base_tile, target.pitch_tiles, width, height)?;
    let depth = if regs[RB_DEPTHCONTROL] & 0b11 != 0 {
        let base_tile = regs[RB_DEPTH_INFO] & 0x7FF;
        let (_, _, end_tile) = edram_range(base_tile, target.pitch_tiles, width, height)?;
        if overlaps(
            (u64::from(base_tile), u64::from(end_tile)),
            (u64::from(target.base_tile), u64::from(edram_end_tile)),
        ) {
            return Err(RtEvidenceError::DepthAliasesColor);
        }
        DepthEvidence::Enabled {
            base_tile,
            end_tile,
        }
    } else {
        DepthEvidence::Disabled
    };

    // --- Resolve destination ----------------------------------------------
    for register in [RB_SURFACE_INFO, RB_COLOR_INFO, RB_DEPTH_INFO] {
        if at_resolve[register] != regs[register] {
            return Err(RtEvidenceError::RtChangedBeforeResolve { register });
        }
    }
    let control = at_resolve[RB_COPY_CONTROL];
    let info = at_resolve[RB_COPY_DEST_INFO];
    let pitch_reg = at_resolve[RB_COPY_DEST_PITCH];
    let dest_base = at_resolve[RB_COPY_DEST_BASE];
    let copy_command = (control >> 20) & 3;
    // Canary RB_COPY_CONTROL: src_select[0..3] sample_select[4..7]
    // color_clear[8] depth_clear[9] copy_command[20..22]. Clears are part of
    // the guest's resolve and are recorded, not rejected.
    if control & 7 != 0 || (control >> 4) & 7 != 0 {
        return Err(RtEvidenceError::UnsupportedResolve("copy-source-or-sample"));
    }
    if control & !((1 << 8) | (1 << 9) | (3 << 20)) != 0 {
        return Err(RtEvidenceError::UnsupportedResolve("copy-control-reserved"));
    }
    if copy_command > 1 {
        return Err(RtEvidenceError::UnsupportedResolve("copy-command"));
    }
    // Canary RB_COPY_DEST_INFO: endian[0..3] array[3] slice[4..7] format[7..13]
    // number[13..16] exp_bias[16..22] swap[24]. Format 6 is k_8_8_8_8.
    if info & 0xF != 0 || (info >> 4) & 7 != 0 {
        return Err(RtEvidenceError::UnsupportedResolve(
            "copy-endian-array-slice",
        ));
    }
    if (info >> 7) & 0x3F != 6 || (info >> 13) & 7 != 0 || (info >> 16) & 0x3F != 0 {
        return Err(RtEvidenceError::UnsupportedResolve("copy-format"));
    }
    if info & !((0x3F << 7) | (1 << 24)) != 0 {
        return Err(RtEvidenceError::UnsupportedResolve("copy-info-reserved"));
    }
    let dest_pitch_pixels = pitch_reg & 0x3FFF;
    let dest_height_pixels = (pitch_reg >> 16) & 0x3FFF;
    if pitch_reg & 0xC000_C000 != 0
        || dest_pitch_pixels < width
        || dest_height_pixels < height
        || dest_pitch_pixels % 32 != 0
    {
        return Err(RtEvidenceError::UnsupportedResolve("copy-extent"));
    }
    // Stricter than Canary, which tolerates unaligned bases via a macro-tile
    // phase: a 4 KiB-aligned base keeps the tiled footprint exact.
    if dest_base & 0xFFF != 0 {
        return Err(RtEvidenceError::UnsupportedResolve("copy-base-alignment"));
    }
    let dest_layout = if info & (1 << 24) != 0 {
        GuestColorLayout::TiledBgra8
    } else {
        GuestColorLayout::TiledRgba8
    };
    let surface = GuestColorSurface {
        physical_base: dest_base,
        width,
        height,
        pitch_bytes: dest_pitch_pixels * 4,
        layout: dest_layout,
    };
    validate_guest_color_surface(surface).map_err(RtEvidenceError::DestinationSurface)?;
    let footprint_end = surface.footprint_end();
    if footprint_end > PHYSICAL_APERTURE {
        return Err(RtEvidenceError::DestinationOutsideAperture);
    }
    for y in 0..height {
        for x in 0..width {
            let address = surface.pixel_address(x, y);
            if address < u64::from(dest_base) || address + 4 > footprint_end {
                return Err(RtEvidenceError::DestinationOutsideAperture);
            }
        }
    }

    // --- Region the guest actually resolves (Canary GetResolveInfo) ----------
    // The extent comes from the three vertices of the resolve RECTANGLE_LIST in
    // vertex fetch slot 0, not from RB_COPY_DEST_PITCH.
    let (fetch0, fetch1) = (
        at_resolve[FETCH_CONSTANT_BASE],
        at_resolve[FETCH_CONSTANT_BASE + 1],
    );
    if fetch0 & 3 != 3 || (fetch1 >> 2) & 0x03FF_FFFF != 6 {
        return Err(RtEvidenceError::UnsupportedResolve("resolve-vertex-fetch"));
    }
    let resolve_vertex_address = fetch0 & !3;
    let endian = fetch1 & 3;
    if endian != 0 && endian != 2 {
        return Err(RtEvidenceError::UnsupportedResolve("resolve-vertex-endian"));
    }
    let mut resolve_vertices = [0.0_f32; 6];
    for (index, vertex) in resolve_vertices.iter_mut().enumerate() {
        let address = resolve_vertex_address
            .checked_add(index as u32 * 4)
            .ok_or(RtEvidenceError::ResolveVerticesUnreadable)?;
        let word = read_word(address).ok_or(RtEvidenceError::ResolveVerticesUnreadable)?;
        // Words are read big-endian; the GPU loads them little-endian and k_8in32
        // (2) swaps the bytes back, so endian 2 is the word as read and endian 0
        // is its byte-swapped value.
        *vertex = f32::from_bits(if endian == 2 { word } else { word.swap_bytes() });
    }
    region_of(resolve_vertex_address)
        .filter(|region| {
            region.contains(
                resolve_vertex_address,
                u64::from(resolve_vertex_address) + 24,
            )
        })
        .ok_or(RtEvidenceError::ResolveVerticesNotMapped)?;
    let resolve_rect = canary_resolve_rect(&at_resolve, resolve_vertices)?;
    if resolve_rect.x1 as u32 > dest_pitch_pixels || resolve_rect.y1 as u32 > dest_height_pixels {
        return Err(RtEvidenceError::UnsupportedResolve(
            "resolve-rect-outside-destination",
        ));
    }
    let align8 = |value: u32| value.next_multiple_of(RESOLVE_ALIGNMENT as u32) as i32;
    if resolve_rect.x1 > align8(width) || resolve_rect.y1 > align8(height) {
        return Err(RtEvidenceError::UnsupportedResolve(
            "resolve-rect-outside-render-target",
        ));
    }
    let covers_render_target = resolve_rect.x0 == 0
        && resolve_rect.y0 == 0
        && resolve_rect.x1 >= width as i32
        && resolve_rect.y1 >= height as i32;

    // --- Live guest memory -------------------------------------------------
    let dest_region = region_of(dest_base)
        .filter(|region| region.writable && region.contains(dest_base, footprint_end))
        .ok_or_else(|| {
            eprintln!(
                "Vulkan guest resolve evidence: destination 0x{dest_base:08X}..0x{footprint_end:08X} is not inside one writable guest region (region={:?})",
                region_of(dest_base)
            );
            RtEvidenceError::DestinationNotInOneWritableRegion
        })?;
    let indirect_end = u64::from(input.indirect_base) + 4 * input.indirect_words.len() as u64;
    let indirect_region = region_of(input.indirect_base)
        .filter(|region| region.contains(input.indirect_base, indirect_end))
        .ok_or(RtEvidenceError::IndirectBufferNotMapped)?;
    let mut vertex_buffers = Vec::new();
    for group in 0..32_usize {
        for pair in 0..3_usize {
            let at = FETCH_CONSTANT_BASE + group * 6 + pair * 2;
            let (d0, d1) = (regs[at], regs[at + 1]);
            if d0 & 3 != 3 {
                continue;
            }
            let slot = (group * 3 + pair) as u32;
            if input
                .fetched_slots
                .is_some_and(|slots| !slots.contains(&slot))
            {
                continue;
            }
            let address = d0 & !3;
            let bytes = ((d1 >> 2) & 0x03FF_FFFF).saturating_mul(4);
            let region = region_of(address)
                .filter(|region| region.contains(address, u64::from(address) + u64::from(bytes)))
                .ok_or(RtEvidenceError::VertexBufferNotMapped { slot })?;
            vertex_buffers.push(VertexBufferEvidence {
                slot,
                address,
                bytes,
                region,
            });
        }
    }

    // --- Aliasing ------------------------------------------------------------
    let dest = (u64::from(dest_base), footprint_end);
    if let Some(ring) = input.snapshot.ring {
        let range = (
            u64::from(ring.physical_base),
            u64::from(ring.physical_base) + u64::from(ring.size_bytes),
        );
        if overlaps(dest, range) {
            return Err(RtEvidenceError::DestinationAliases("ring"));
        }
    }
    if let Some(writeback) = input.snapshot.writeback {
        let start = u64::from(writeback.physical_address);
        if overlaps(dest, (start, start + 0x28)) {
            return Err(RtEvidenceError::DestinationAliases("rptr-writeback"));
        }
    }
    if overlaps(dest, (u64::from(input.indirect_base), indirect_end)) {
        return Err(RtEvidenceError::DestinationAliases("indirect-buffer"));
    }
    for vertex in &vertex_buffers {
        let start = u64::from(vertex.address);
        if overlaps(dest, (start, start + u64::from(vertex.bytes))) {
            return Err(RtEvidenceError::DestinationAliases("vertex-buffer"));
        }
    }
    let rv = u64::from(resolve_vertex_address);
    if overlaps(dest, (rv, rv + 24)) {
        return Err(RtEvidenceError::DestinationAliases("resolve-vertex-buffer"));
    }

    // --- Guest's own MakeCoherent range -------------------------------------
    let coherency = match (
        replay.coher_after_resolve.get(&COHER_BASE_HOST),
        replay.coher_after_resolve.get(&COHER_SIZE_HOST),
    ) {
        (Some(&base), Some(&size)) => {
            if base != dest_base || u64::from(size) != footprint_end - u64::from(dest_base) {
                return Err(RtEvidenceError::CoherencyMismatch { base, size });
            }
            Some((base, size))
        }
        _ => None,
    };

    Ok(GuestRtEvidence {
        draw_packet_dword,
        resolve_packet_dword,
        width,
        height,
        scissor_tl: regs[PA_SC_WINDOW_SCISSOR_TL],
        scissor_br: regs[PA_SC_WINDOW_SCISSOR_BR],
        edram_base_tile: target.base_tile,
        edram_pitch_tiles: target.pitch_tiles,
        edram_cols: cols,
        edram_rows: rows,
        edram_end_tile,
        depth,
        copy_command,
        color_clear: control & (1 << 8) != 0,
        depth_clear: control & (1 << 9) != 0,
        dest_base,
        dest_pitch_pixels,
        dest_height_pixels,
        dest_layout,
        resolve_rect,
        resolve_vertices,
        resolve_vertex_address,
        covers_render_target,
        draw_register_writers,
        resolve_register_writers: replay.resolve_writers.clone(),
        dest_footprint_end: footprint_end,
        dest_region,
        indirect_region,
        vertex_buffers,
        coherency,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use xenia_core::gpu::{GpuRingConfig, GpuWritebackConfig};

    // Captured from the authentic XSDK triangle.xex (SHA-256 5c0f9c26...1e90) on
    // 2026-12-17: probe-title run on the RX 580, IB dump of 234 dwords at physical 0x20000.
    pub(crate) const AUTHENTIC_IB: [u32; 234] = [
        0x00000A31, 0x03000000, 0x00010A2F, 0x00001000, 0x00430000, 0xC0043C00, 0x00000003,
        0x00000A31, 0x00000000, 0x80000000, 0x00000008, 0x00072380, 0x00000000, 0x00000000,
        0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00082200,
        0x00000000, 0x00010001, 0x87000007, 0x00000000, 0x00080000, 0x00010000, 0x0000043F,
        0x00000000, 0x00000004, 0x00022080, 0x00000000, 0x00000000, 0x02D00500, 0x00022000,
        0x14000500, 0x000002D0, 0x00000000, 0x00002301, 0x00000000, 0x00002312, 0x0000FFFF,
        0x00002007, 0x00000000, 0x0000200D, 0x00000000, 0x00022100, 0x00FFFFFF, 0x00000000,
        0x00000000, 0x00002104, 0x0000000F, 0x0008210C, 0x00FFFF00, 0x00FFFF00, 0x00000000,
        0x44200000, 0x44200000, 0xC3B40000, 0x43B40000, 0x3F800000, 0x00000000, 0xC0012700,
        0x00420101, 0x00000009, 0xC0012700, 0x00420000, 0x00000018, 0x00022180, 0x10010001,
        0x00000004, 0xFFFFFFFF, 0x000548BA, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
        0x00430003, 0x1000003E, 0x00025000, 0x00000000, 0x00000000, 0x00000000, 0xC0003600,
        0x00030084, 0x00022080, 0x00000000, 0x00000000, 0x02D00500, 0x00000A31, 0x01000000,
        0x00010A2F, 0x00005000, 0x00010000, 0xC0043C00, 0x00000003, 0x00000A31, 0x00000000,
        0x80000000, 0x00000008, 0x00022000, 0x14000500, 0x000002D0, 0x00000000, 0x00002301,
        0x00000000, 0x00002312, 0x0000FFFF, 0x00002104, 0x0000000F, 0x0005210F, 0x44000000,
        0x44000000, 0xC3B40000, 0x43B40000, 0x3F800000, 0x00000000, 0x00032318, 0x00100300,
        0x00440000, 0x02D00500, 0x01000300, 0x0001231C, 0x000007FF, 0xFFFFFF00, 0x0000231E,
        0xFF202020, 0x0000231F, 0xFF202020, 0x00002208, 0x00000006, 0x00002208, 0x00000006,
        0x00002200, 0x00008777, 0x00002202, 0x87000007, 0x000005C8, 0x00020000, 0xC0003B00,
        0x00000100, 0xC0102B00, 0x00000000, 0x0000000F, 0x10011002, 0x00001200, 0xC4000000,
        0x00000000, 0x1003C200, 0x22000000, 0x00080000, 0x00253B48, 0x00000002, 0xC80F803E,
        0x00000000, 0xC2000000, 0x00000000, 0x00000000, 0x00000000, 0x00012180, 0x00010002,
        0x00000000, 0x00002203, 0x00000001, 0x00022100, 0x0000FFFF, 0x00000000, 0x00000000,
        0x00022204, 0x00010000, 0x00010000, 0x00000300, 0x0000200D, 0x00000000, 0x00054800,
        0x00010403, 0x1000001A, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00025000,
        0x00000000, 0x00000000, 0x00000000, 0xC0003600, 0x00030088, 0xC0004600, 0x00000006,
        0x00002007, 0x00000000, 0x00000A31, 0x03000100, 0x00010A2F, 0x00398000, 0x00440000,
        0xC0043C00, 0x00000003, 0x00000A31, 0x00000000, 0x80000000, 0x00000008, 0x00002318,
        0x00000000, 0x0000231B, 0x00000000, 0x000005C8, 0x00020000, 0x00054800, 0x00010423,
        0x1000001A, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00025000, 0x00000000,
        0x00000000, 0x00000000, 0x00002208, 0x00000005, 0x00002200, 0x00000002, 0x00002203,
        0x00000012, 0x00002206, 0x00000330, 0x00012113, 0x00000000, 0x00000000, 0xC0003600,
        0x00030088, 0x000005C8, 0x00020000,
    ];
    // Non-zero  lines of the same run (pending draw state).
    const AUTHENTIC_DRAW_REGISTERS: [(usize, u32); 32] = [
        (0x2000, 0x14000500),
        (0x2001, 0x000002D0),
        (0x200F, 0x20002000),
        (0x2082, 0x02D00500),
        (0x2100, 0x00FFFFFF),
        (0x2104, 0x0000000F),
        (0x210C, 0x00FFFF00),
        (0x210D, 0x00FFFF00),
        (0x210F, 0x44200000),
        (0x2110, 0x44200000),
        (0x2111, 0xC3B40000),
        (0x2112, 0x43B40000),
        (0x2113, 0x3F800000),
        (0x2180, 0x10010001),
        (0x2181, 0x00000004),
        (0x2182, 0xFFFFFFFF),
        (0x2201, 0x00010001),
        (0x2202, 0x87000007),
        (0x2204, 0x00080000),
        (0x2205, 0x00010000),
        (0x2206, 0x0000043F),
        (0x2208, 0x00000004),
        (0x2280, 0x00080008),
        (0x2281, 0xFFFF0000),
        (0x2302, 0x00000004),
        (0x2307, 0x000FF000),
        (0x2308, 0x000FF100),
        (0x2312, 0x0000FFFF),
        (0x47FC, 0x3F000000),
        (0x47FD, 0x3F000000),
        (0x48BE, 0x00430003),
        (0x48BF, 0x1000003E),
    ];

    pub(crate) fn snapshot() -> GuestGpuSnapshot {
        GuestGpuSnapshot {
            ring: Some(GpuRingConfig {
                physical_base: 0,
                size_bytes: 0x8000,
                size_log2: 12,
            }),
            writeback: Some(GpuWritebackConfig {
                physical_address: 0x10000,
                block_size_log2: 6,
                update_frequency_dwords: 16,
            }),
            interrupt: None,
            command_processor_owner: Default::default(),
        }
    }

    pub(crate) fn draw_registers(patches: &[(usize, u32)]) -> Vec<u32> {
        let mut regs = vec![0; XENON_GPU_REGISTER_COUNT];
        for (index, value) in AUTHENTIC_DRAW_REGISTERS.iter().chain(patches) {
            regs[*index] = *value;
        }
        regs
    }

    // Region table standing in for the guest address space: the IB, the vertex
    // buffer page and the destination allocation are separate live regions.
    pub(crate) fn authentic_regions() -> Vec<GuestRegion> {
        let region = |base, size| GuestRegion {
            base,
            size,
            writable: true,
        };
        vec![
            region(0x20000, 0x1000),
            region(0x430000, 0x1000),
            region(0x440000, 0x400000),
            // Resolve-rectangle vertices (physical 0x10400).
            region(0x10000, 0x1000),
        ]
    }

    pub(crate) fn lookup(regions: Vec<GuestRegion>) -> impl FnMut(u32) -> Option<GuestRegion> {
        move |address| {
            regions.iter().copied().find(|r| {
                address >= r.base && u64::from(address) < u64::from(r.base) + u64::from(r.size)
            })
        }
    }

    /// Words of the authentic resolve rectangle at 0x10400 (captured from the
    /// guest by the M3.5.5 probe): (-0.5,-0.5) (1279.5,0) (1279.5,719.5).
    pub(crate) const AUTHENTIC_RESOLVE_WORDS: [u32; 6] = [
        0xBF00_0000,
        0xBF00_0000,
        0x449F_F000,
        0x0000_0000,
        0x449F_F000,
        0x4433_E000,
    ];

    fn derive(
        ib: &[u32],
        regs: &[u32],
        regions: Vec<GuestRegion>,
    ) -> Result<GuestRtEvidence, RtEvidenceError> {
        derive_with_words(ib, regs, regions, AUTHENTIC_RESOLVE_WORDS)
    }

    fn derive_with_words(
        ib: &[u32],
        regs: &[u32],
        regions: Vec<GuestRegion>,
        words: [u32; 6],
    ) -> Result<GuestRtEvidence, RtEvidenceError> {
        derive_guest_rt_evidence(
            &RtEvidenceInput {
                indirect_base: 0x20000,
                indirect_words: ib,
                draw_registers: regs,
                snapshot: &snapshot(),
                fetched_slots: None,
            },
            &mut lookup(regions),
            &mut |address| {
                address
                    .checked_sub(0x10400)
                    .filter(|offset| offset % 4 == 0 && offset / 4 < 6)
                    .map(|offset| words[(offset / 4) as usize])
            },
        )
    }

    fn patched_ib(patches: &[(usize, u32)]) -> Vec<u32> {
        let mut ib = AUTHENTIC_IB.to_vec();
        for (index, value) in patches {
            ib[*index] = *value;
        }
        ib
    }

    #[test]
    fn authentic_triangle_rt_is_derived_from_guest_state() {
        let evidence = derive(&AUTHENTIC_IB, &draw_registers(&[]), authentic_regions()).unwrap();
        assert_eq!(
            (evidence.draw_packet_dword, evidence.resolve_packet_dword),
            (83, 185)
        );
        assert_eq!((evidence.width, evidence.height), (1280, 720));
        assert_eq!(evidence.scissor_br, 0x02D0_0500);
        // 16x45 tiles of 80x16 from tile 720: [720, 1440) of 2048.
        assert_eq!(
            (
                evidence.edram_base_tile,
                evidence.edram_pitch_tiles,
                evidence.edram_cols,
                evidence.edram_rows,
                evidence.edram_end_tile
            ),
            (720, 16, 16, 45, 1440)
        );
        assert_eq!(evidence.depth, DepthEvidence::Disabled);
        // The resolve is kConvert with color and depth clear, not kRaw.
        assert_eq!(evidence.copy_command, 1);
        assert!(evidence.color_clear && evidence.depth_clear);
        assert_eq!(evidence.dest_base, 0x44_0000);
        assert_eq!(
            (evidence.dest_pitch_pixels, evidence.dest_height_pixels),
            (1280, 720)
        );
        assert_eq!(evidence.dest_layout, GuestColorLayout::TiledBgra8);
        // 1280 x align32(720)=736 x 4 bytes, the guest's own MakeCoherent size.
        assert_eq!(evidence.dest_footprint_end, 0x44_0000 + 0x39_8000);
        assert_eq!(evidence.coherency, Some((0x44_0000, 0x39_8000)));
        assert_eq!(evidence.vertex_buffers.len(), 1);
        let vertex = &evidence.vertex_buffers[0];
        assert_eq!(
            (vertex.slot, vertex.address, vertex.bytes),
            (95, 0x43_0000, 60)
        );
    }

    #[test]
    fn evidence_requires_draw_and_resolve_packets() {
        let regs = draw_registers(&[]);
        assert_eq!(
            derive(&AUTHENTIC_IB[..83], &regs, authentic_regions()),
            Err(RtEvidenceError::NoDrawPacket)
        );
        assert_eq!(
            derive(&AUTHENTIC_IB[..185], &regs, authentic_regions()),
            Err(RtEvidenceError::NoResolveAfterDraw)
        );
        // A packet whose payload runs past the list is malformed, not ignored.
        assert_eq!(
            derive(&AUTHENTIC_IB[..84], &regs, authentic_regions()),
            Err(RtEvidenceError::MalformedPm4 { offset: 83 })
        );
    }

    #[test]
    fn evidence_rejects_state_that_differs_from_the_captured_draw() {
        let regs = draw_registers(&[(RB_COLOR_INFO, 0x2E0)]);
        assert_eq!(
            derive(&AUTHENTIC_IB, &regs, authentic_regions()),
            Err(RtEvidenceError::DrawStateMismatch {
                register: RB_COLOR_INFO,
                replayed: 0x2D0,
                captured: 0x2E0
            })
        );
    }

    #[test]
    fn evidence_rejects_unmodelled_register_writes_before_the_resolve() {
        let mut ib = AUTHENTIC_IB.to_vec();
        // SET_CONSTANT directly after the draw: its register effect is unknown.
        ib.splice(85..85, [0xC000_2D00, 0]);
        assert_eq!(
            derive(&ib, &draw_registers(&[]), authentic_regions()),
            Err(RtEvidenceError::UnmodelledRegisterWrite {
                offset: 85,
                kind: 0x2D
            })
        );
    }

    #[test]
    fn evidence_rejects_unsupported_edram_bindings() {
        // MSAA 2x.
        let msaa = 0x1401_0500;
        assert_eq!(
            derive(
                &patched_ib(&[(35, msaa)]),
                &draw_registers(&[(RB_SURFACE_INFO, msaa)]),
                authentic_regions()
            ),
            Err(RtEvidenceError::Edram(EdramColorError::UnsupportedMsaa))
        );
        // 16_16_16_16 color format.
        let color = 0x0005_02D0;
        assert_eq!(
            derive(
                &patched_ib(&[(36, color)]),
                &draw_registers(&[(RB_COLOR_INFO, color)]),
                authentic_regions()
            ),
            Err(RtEvidenceError::Edram(EdramColorError::UnsupportedFormat))
        );
        // Base tile 1500 + 720 tiles wraps past 2048.
        assert!(matches!(
            derive(
                &patched_ib(&[(36, 1500)]),
                &draw_registers(&[(RB_COLOR_INFO, 1500)]),
                authentic_regions()
            ),
            Err(RtEvidenceError::EdramRangeWraps { .. })
        ));
    }

    #[test]
    fn enabled_depth_must_not_share_edram_tiles_with_color() {
        // The XSDK layout: depth at tile 0 (0..720), color at 720..1440.
        let z_enable = 2;
        let disjoint = derive(
            &patched_ib(&[(21, z_enable)]),
            &draw_registers(&[(RB_DEPTHCONTROL, z_enable)]),
            authentic_regions(),
        )
        .unwrap();
        assert_eq!(
            disjoint.depth,
            DepthEvidence::Enabled {
                base_tile: 0,
                end_tile: 720
            }
        );
        // The same buffer on top of the color tiles is rejected.
        assert_eq!(
            derive(
                &patched_ib(&[(21, z_enable), (37, 0x2D0)]),
                &draw_registers(&[(RB_DEPTHCONTROL, z_enable), (RB_DEPTH_INFO, 0x2D0)]),
                authentic_regions()
            ),
            Err(RtEvidenceError::DepthAliasesColor)
        );
    }

    #[test]
    fn evidence_rejects_a_rt_changed_between_draw_and_resolve() {
        assert_eq!(
            derive(
                &patched_ib(&[(102, 0x2E0)]),
                &draw_registers(&[]),
                authentic_regions()
            ),
            Err(RtEvidenceError::RtChangedBeforeResolve {
                register: RB_COLOR_INFO
            })
        );
    }

    #[test]
    fn evidence_rejects_unsupported_resolves() {
        let regs = draw_registers(&[]);
        let rejects = |patch: (usize, u32), label| {
            assert_eq!(
                derive(&patched_ib(&[patch]), &regs, authentic_regions()),
                Err(RtEvidenceError::UnsupportedResolve(label)),
                "{label}"
            );
        };
        rejects((118, 0x0020_0300), "copy-command"); // kConvertTo1111
        rejects((118, 0x0010_0301), "copy-source-or-sample"); // depth source
        rejects((121, 0x0100_0380), "copy-format"); // format 7
        rejects((121, 0x0100_0301), "copy-endian-array-slice");
        rejects((120, 0x02D0_0510), "copy-extent"); // pitch 1296, not a multiple of 32
        rejects((120, 0x02CF_0500), "copy-extent"); // destination shorter than the RT
        rejects((119, 0x0044_0010), "copy-base-alignment");
    }

    #[test]
    fn evidence_requires_the_destination_in_one_live_writable_region() {
        let regs = draw_registers(&[]);
        let mut small = authentic_regions();
        small[2].size = 0x39_7000; // one page short of the footprint
        assert_eq!(
            derive(&AUTHENTIC_IB, &regs, small),
            Err(RtEvidenceError::DestinationNotInOneWritableRegion)
        );
        let mut read_only = authentic_regions();
        read_only[2].writable = false;
        assert_eq!(
            derive(&AUTHENTIC_IB, &regs, read_only),
            Err(RtEvidenceError::DestinationNotInOneWritableRegion)
        );
        let mut no_vertex = authentic_regions();
        no_vertex.remove(1);
        assert_eq!(
            derive(&AUTHENTIC_IB, &regs, no_vertex),
            Err(RtEvidenceError::VertexBufferNotMapped { slot: 95 })
        );
        let mut no_ib = authentic_regions();
        no_ib.remove(0);
        assert_eq!(
            derive(&AUTHENTIC_IB, &regs, no_ib),
            Err(RtEvidenceError::IndirectBufferNotMapped)
        );
    }

    #[test]
    fn evidence_rejects_destinations_that_alias_other_guest_structures() {
        let regs = draw_registers(&[]);
        let region = |base, size| GuestRegion {
            base,
            size,
            writable: true,
        };
        // Destination at physical 0 covers the ring.
        let mut on_ring = authentic_regions();
        on_ring.push(region(0, 0x40_0000));
        assert_eq!(
            derive(&patched_ib(&[(119, 0)]), &regs, on_ring),
            Err(RtEvidenceError::DestinationAliases("ring"))
        );
        // Destination on the vertex buffer page.
        let mut on_vertex = authentic_regions();
        on_vertex[1] = region(0x43_0000, 0x40_0000);
        assert_eq!(
            derive(&patched_ib(&[(119, 0x43_0000)]), &regs, on_vertex),
            Err(RtEvidenceError::DestinationAliases("vertex-buffer"))
        );
        // Destination on the RPTR writeback block.
        let mut on_writeback = authentic_regions();
        // Replaces the small resolve-vertex region, which sits at the same base.
        *on_writeback.last_mut().unwrap() = region(0x10000, 0x40_0000);
        assert_eq!(
            derive(&patched_ib(&[(119, 0x1_0000)]), &regs, on_writeback),
            Err(RtEvidenceError::DestinationAliases("rptr-writeback"))
        );
    }

    #[test]
    fn evidence_rejects_a_guest_coherency_range_that_disagrees_with_the_layout() {
        assert_eq!(
            derive(
                &patched_ib(&[(194, 0x39_8100)]),
                &draw_registers(&[]),
                authentic_regions()
            ),
            Err(RtEvidenceError::CoherencyMismatch {
                base: 0x44_0000,
                size: 0x39_8100
            })
        );
    }

    #[test]
    fn resolve_rect_is_derived_from_guest_vertices_with_canary_rules() {
        let evidence = derive(&AUTHENTIC_IB, &draw_registers(&[]), authentic_regions()).unwrap();
        assert_eq!(
            evidence.resolve_rect,
            ResolveRect {
                x0: 0,
                y0: 0,
                x1: 1280,
                y1: 720
            }
        );
        assert_eq!(
            evidence.resolve_vertices,
            [-0.5, -0.5, 1279.5, 0.0, 1279.5, 719.5]
        );
        assert_eq!(evidence.resolve_vertex_address, 0x10400);
        assert!(evidence.covers_render_target);
        // Provenance: the destination base was written by the IB, not defaulted.
        assert!(
            evidence
                .resolve_register_writers
                .contains_key(&RB_COPY_DEST_BASE)
        );
        assert!(
            evidence
                .draw_register_writers
                .contains_key(&RB_SURFACE_INFO)
        );
    }

    #[test]
    fn partial_resolve_vertices_do_not_claim_full_target() {
        // Half-width rectangle: (-0.5,-0.5) (639.5,0) (639.5,719.5).
        let words = [
            0xBF00_0000,
            0xBF00_0000,
            0x441F_F000,
            0x0000_0000,
            0x441F_F000,
            0x4433_E000,
        ];
        let evidence = derive_with_words(
            &AUTHENTIC_IB,
            &draw_registers(&[]),
            authentic_regions(),
            words,
        )
        .unwrap();
        assert_eq!(evidence.resolve_rect.x1, 640);
        assert!(!evidence.covers_render_target);
    }

    #[test]
    fn degenerate_or_unmapped_resolve_vertices_fail_closed() {
        let zero = derive_with_words(
            &AUTHENTIC_IB,
            &draw_registers(&[]),
            authentic_regions(),
            [0; 6],
        );
        assert_eq!(zero, Err(RtEvidenceError::EmptyResolveRegion));
        let mut regions = authentic_regions();
        regions.pop();
        assert_eq!(
            derive(&AUTHENTIC_IB, &draw_registers(&[]), regions),
            Err(RtEvidenceError::ResolveVerticesNotMapped)
        );
    }

    #[test]
    fn fixed_point_conversion_matches_d3d11_reference_values() {
        assert_eq!(float_to_fixed_16p8(0.0), 0);
        assert_eq!(float_to_fixed_16p8(1.0), 256);
        assert_eq!(float_to_fixed_16p8(-1.0), -256);
        assert_eq!(float_to_fixed_16p8(1280.0), 1280 * 256);
        assert_eq!(float_to_fixed_16p8(0.001), 0);
        assert_eq!(float_to_fixed_16p8(f32::NAN), 0);
        assert_eq!(float_to_fixed_16p8(40000.0), (1 << 23) - 1);
    }
}
