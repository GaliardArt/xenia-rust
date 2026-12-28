//! Backend-neutral guest GPU register and ring-buffer configuration.
//!
//! This models the Xbox 360 kernel's hardware-facing initialization state
//! without pretending that a GPU command processor or renderer exists.
//! Host Vulkan/D3D backends, packet decoding, shader translation and
//! synchronization are deliberately separate compatibility stages.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const XENON_GPU_MMIO_BASE: u32 = 0x7FC8_0000;
pub const XENON_GPU_MMIO_SIZE: u32 = 0x1_0000;
// PM4 register indices are not confined to the MMIO aperture (0x4000
// dwords). In particular, SHADER_CONSTANT_FETCH starts at index 0x4800.
// Keep the MMIO mapping unchanged while retaining the full 15-bit PM4 bank.
pub const XENON_GPU_REGISTER_COUNT: usize = 0x8000;
const XENON_GPU_MMIO_END: u64 = XENON_GPU_MMIO_BASE as u64 + XENON_GPU_MMIO_SIZE as u64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuConfigError {
    InvalidRingSize,
    MisalignedRingBase,
    InvalidRingRange,
    InvalidWritebackAddress,
    InvalidWritebackBlock,
    InvalidMmioRange,
}

/// Decoded packet metadata; decoding alone never executes GPU commands or
/// signals a fence. This is shared by the diagnostic and future processor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuPm4PacketKind {
    RegisterWrite { base_index: u16, repeated: bool },
    TwoRegisters { first_index: u16, second_index: u16 },
    Nop,
    Command { opcode: u8, predicated: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuPm4Packet {
    pub offset_dwords: usize,
    pub header: u32,
    pub payload_dwords: usize,
    pub kind: GpuPm4PacketKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuPm4DecodeError {
    TruncatedPacket {
        offset_dwords: usize,
        payload_dwords: usize,
        remaining_dwords: usize,
    },
}

/// `XENIA_DUMP_SHADERS=1`: prints every distinct uploaded shader once as
/// `shader-dump stage=<vertex|pixel> dwords=N hex...` (analysis aid for the shader translator).
fn dump_shader_if_requested(stage: GpuShaderStage, microcode: &[u32]) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static ENABLED: OnceLock<bool> = OnceLock::new();
    static SEEN: OnceLock<Mutex<HashSet<Vec<u32>>>> = OnceLock::new();
    if !*ENABLED.get_or_init(|| std::env::var_os("XENIA_DUMP_SHADERS").is_some()) {
        return;
    }
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    let mut seen = seen.lock().expect("shader dump set poisoned");
    let mut key = microcode.to_vec();
    key.push(matches!(stage, GpuShaderStage::Pixel) as u32);
    if seen.insert(key) {
        let words: Vec<String> = microcode.iter().map(|word| format!("{word:08X}")).collect();
        eprintln!(
            "shader-dump stage={} dwords={} {}",
            if matches!(stage, GpuShaderStage::Pixel) {
                "pixel"
            } else {
                "vertex"
            },
            microcode.len(),
            words.join(" ")
        );
    }
}

/// A GPU command must not be silently skipped when its behavior is unknown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuCommandBlocker {
    InvalidWritePointer(u32),
    InvalidPhysicalAddress(u32),
    IncompletePacket {
        read_index: u32,
        header: u32,
    },
    InvalidRegister(u32),
    UnsupportedPacket {
        read_index: u32,
        header: u32,
    },
    InvalidShaderPayload {
        read_index: u32,
        header: u32,
    },
    InvalidDrawPacket {
        read_index: u32,
        header: u32,
    },
    /// A draw decoded inside an indirect list and captured for diagnostics;
    /// execution remains pending until indirect draw submission is supported.
    IndirectDrawPending {
        read_index: u32,
        header: u32,
    },
    DrawBackendUnavailable {
        read_index: u32,
        header: u32,
    },
    DrawBackendRejected {
        read_index: u32,
        header: u32,
        error: GpuDrawBackendError,
    },
    /// The backend accepted or may have accepted an indirect draw, but cannot
    /// yet prove completion. Automatic resubmission could duplicate GPU work.
    DrawIndeterminate {
        read_index: u32,
        header: u32,
    },
    DrawSubmissionPending {
        read_index: u32,
        header: u32,
        submission_id: u64,
    },
    WaitConditionNotMet {
        read_index: u32,
        header: u32,
    },
    InvalidDrawIndices {
        read_index: u32,
        header: u32,
        error: GpuDrawIndexError,
    },
    InvalidSwapPacket {
        read_index: u32,
        header: u32,
    },
}

/// Causal evidence of a guest draw which had no rasterizable surface.
/// Captured only after the normal PM4 RPTR writeback has succeeded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuSurfaceLessDrawEvidence {
    pub ring_physical_base: u32,
    pub read_index: u32,
    pub raw_initiator: u32,
    pub mode: u32,
    pub surface_info: u32,
    pub color_info: u32,
}

/// A validated Xenia-specific XE_SWAP packet consumed from the guest ring.
/// This records the guest's presentation request; it does not claim that a
/// host surface was presented or that a display interrupt was delivered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuSwapRequest {
    pub ring_physical_base: u32,
    pub read_index: u32,
    pub frontbuffer_physical_address: u32,
    pub width: u32,
    pub height: u32,
    /// The six-dword Xenos texture fetch constant written by VdSwap before
    /// XE_SWAP. None means the guest did not provide a valid texture fetch.
    pub texture_fetch: Option<[u32; 6]>,
}

/// Guest CRTC scanout state captured when the guest requests a page flip.
/// This is independent of PM4 XE_SWAP and is presented through the display
/// controller compatibility path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuestScanoutRequest {
    pub physical_base: u32,
    pub pitch_pixels: u32,
    pub width: u32,
    pub height: u32,
}

const XENOS_TEXTURE_FETCH_REGISTER_BASE: usize = 0x4800;

fn capture_swap_texture_fetch(registers: &[u32]) -> Option<[u32; 6]> {
    let words: [u32; 6] = registers
        .get(XENOS_TEXTURE_FETCH_REGISTER_BASE..XENOS_TEXTURE_FETCH_REGISTER_BASE + 6)?
        .try_into()
        .ok()?;
    // Canary's FetchConstantType::kTexture is 2. Reject invalid/vertex fetches.
    (words[0] & 3 == 2).then_some(words)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuSwapTextureFetch {
    pub physical_base: u32,
    pub width: u32,
    pub height: u32,
    pub format: u8,
    pub num_format: u8,
    pub swizzle: u16,
    pub endianness: u8,
    pub tiled: bool,
    /// Row pitch in pixels. Xenos stores this field in units of 32.
    pub pitch_pixels: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuSwapTextureFetchError {
    MissingFetch,
    InvalidFetchType,
    UnsupportedDimension,
    UnsupportedFormat,
    UnsupportedComponentSign,
    UnsupportedNumberFormat,
    UnsupportedSwizzle,
    UnsupportedExponentAdjust,
    InvalidBaseAddress,
    MismatchedExtent,
    InvalidLinearPitch,
}

/// Decode the VdSwap texture fetch fields documented by Canary's
/// xe_gpu_texture_fetch_t. This validates metadata only; it does not read,
/// untile, endian-convert or present guest pixels.
pub fn decode_gpu_swap_texture_fetch(
    request: &GpuSwapRequest,
) -> Result<GpuSwapTextureFetch, GpuSwapTextureFetchError> {
    let words = request
        .texture_fetch
        .ok_or(GpuSwapTextureFetchError::MissingFetch)?;
    if words[0] & 3 != 2 {
        return Err(GpuSwapTextureFetchError::InvalidFetchType);
    }
    let format = (words[1] & 0x3f) as u8;
    if !matches!(format, 6 | 54) {
        return Err(GpuSwapTextureFetchError::UnsupportedFormat);
    }
    if words[0] & 0x0000_03fc != 0 {
        return Err(GpuSwapTextureFetchError::UnsupportedComponentSign);
    }
    let num_format = (words[3] & 1) as u8;
    if num_format != 0 {
        return Err(GpuSwapTextureFetchError::UnsupportedNumberFormat);
    }
    let swizzle = ((words[3] >> 1) & 0x0fff) as u16;
    // Each 3-bit selector is a source channel (0..=3), constant zero (4) or constant one (5);
    // 6 and 7 are reserved.
    if (0..4).any(|component| (swizzle >> (3 * component)) & 7 > 5) {
        return Err(GpuSwapTextureFetchError::UnsupportedSwizzle);
    }
    if words[3] & (0x3f << 13) != 0 {
        return Err(GpuSwapTextureFetchError::UnsupportedExponentAdjust);
    }
    let endianness = ((words[1] >> 6) & 3) as u8;
    let physical_base = ((words[1] >> 12) & 0x000f_ffff) << 12;
    if physical_base != request.frontbuffer_physical_address {
        return Err(GpuSwapTextureFetchError::InvalidBaseAddress);
    }
    let width = (words[2] & 0x1fff) + 1;
    let height = ((words[2] >> 13) & 0x1fff) + 1;
    if request.width == 0 || request.height == 0 || width < request.width || height < request.height
    {
        return Err(GpuSwapTextureFetchError::MismatchedExtent);
    }
    let dimension = (words[5] >> 9) & 3;
    if dimension != 1 {
        return Err(GpuSwapTextureFetchError::UnsupportedDimension);
    }
    let tiled = words[0] & 0x8000_0000 != 0;
    let pitch_pixels = ((words[0] >> 22) & 0x1ff) * 32;
    if pitch_pixels < request.width || (!tiled && pitch_pixels < width) {
        return Err(GpuSwapTextureFetchError::InvalidLinearPitch);
    }
    Ok(GpuSwapTextureFetch {
        physical_base,
        width,
        height,
        format,
        num_format,
        swizzle,
        endianness,
        tiled,
        pitch_pixels,
    })
}

/// Provenance of a PM4 IM_LOAD_IMMEDIATE packet whose RPTR was committed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuShaderStage {
    Vertex,
    Pixel,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GpuShaderUpload {
    pub stage: GpuShaderStage,
    pub ring_physical_base: u32,
    pub read_index: u32,
    pub microcode: Vec<u32>,
}

/// Physical side effects acknowledged by a successful atomic guest memory
/// transaction. This is execution evidence, not diagnostic completion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GpuIndirectCommit {
    pub base: u32,
    pub dwords: u32,
    pub parent_rptr: u32,
    pub event_words: Vec<(u32, u32)>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GpuCommandProgress {
    pub read_index: u32,
    pub packets_executed: u64,
    pub stalled: Option<GpuCommandBlocker>,
    pub micro_engine_words: usize,
    pub last_invalidation_mask: Option<u32>,
    pub vertex_shader_dwords: usize,
    pub pixel_shader_dwords: usize,
    /// Count of PM4 shader uploads with completed RPTR, across ring resets.
    pub shader_uploads_total: u64,
    /// First 64 committed uploads, preserving full microcode for M2 analysis.
    pub shader_upload_history: Vec<GpuShaderUpload>,
    /// Some committed uploads were omitted from the bounded diagnostic history.
    pub shader_uploads_truncated: bool,
    pub pending_draw: Option<GpuDrawCommand>,
    pub event_writes: u64,
    pub surface_less_draws: u64,
    /// First 64 no-surface draws whose PM4 writeback has completed.
    pub surface_less_draw_history: Vec<GpuSurfaceLessDrawEvidence>,
    pub surface_less_draw_history_truncated: bool,
    /// XE_SWAP packets validated and retired by the PM4 command processor.
    pub observed_swap_requests_total: u64,
    pub last_swap_request: Option<GpuSwapRequest>,
    /// First 64 validated guest swap requests, retained across ring resets.
    pub swap_request_history: Vec<GpuSwapRequest>,
    pub swap_request_history_truncated: bool,
    /// Swap requests accepted by an attached host presentation backend.
    /// This is WSI submission evidence, not Xbox scanout or vblank evidence.
    pub presented_swap_requests_total: u64,
    pub last_presented_swap_request: Option<GpuSwapRequest>,
    pub swap_presentation_failures_total: u64,
    pub last_swap_presentation_error: Option<GpuDrawBackendError>,
    /// Guest CRTC flip-control writes observed by the display compatibility path.
    pub scanout_flip_requests_total: u64,
    /// Scanout frames accepted by the host WSI presenter.
    pub presented_scanout_frames_total: u64,
    pub scanout_presentation_failures_total: u64,
    pub last_scanout_request: Option<GuestScanoutRequest>,
    pub last_presented_scanout_request: Option<GuestScanoutRequest>,
    pub last_scanout_presentation_error: Option<GpuDrawBackendError>,
    pub last_indirect_commit: Option<GpuIndirectCommit>,
    /// Bounded causal evidence retained across guest ring reinitialization.
    pub indirect_commit_history: Vec<GpuIndirectCommit>,
    /// Whether the current indirect-buffer dispatch had an exclusive physical
    /// guest-memory context. None means no indirect packet was reached.
    pub indirect_context_available: Option<bool>,
    /// Physical base and dword count from the parent INDIRECT_BUFFER packet.
    pub indirect_base: Option<u32>,
    pub indirect_dwords: Option<u32>,
    /// (indirect-list physical base, failing dword offset), when known.
    pub indirect_position: Option<(u32, u32)>,
    /// Header of the failing packet inside the indirect list, when readable.
    pub indirect_header: Option<u32>,
    /// Bounded snapshot of the indirect list, retained when decoding fails.
    pub indirect_words: Vec<u32>,
    pub last_event_initiator: Option<u8>,
}

/// Xenos VGT_DRAW_INITIATOR fields. These describe actual guest draw work,
/// but decoding them does not render, consume the PM4 packet or complete a fence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuDrawIndexSource {
    /// Indices reside in physical memory (VGT_DMA_BASE and VGT_DMA_SIZE).
    Dma {
        physical_address: u32,
        length_bytes: u32,
        endian_mode: u8,
    },
    /// Indices follow in the packet; Canary does not currently support this.
    Immediate,
    /// Primitive indices are generated by the GPU as 0, 1, 2, ... .
    AutoIndex,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuDrawCommand {
    pub header_opcode: u8,
    pub raw_initiator: u32,
    pub primitive_type: u8,
    pub index_count: u16,
    pub index_size_bytes: u8,
    pub major_mode_explicit: bool,
    pub not_end_of_packet: bool,
    pub viz_query_condition: Option<u32>,
    pub index_source: GpuDrawIndexSource,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuDrawDecodeError {
    UnsupportedOpcode(u8),
    MissingInitiator,
    ReservedIndexSource,
    MissingDmaArguments,
}

/// Index buffers must be fully readable and correctly byte-swapped before a
/// backend is permitted to consume the guest draw command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuDrawIndexError {
    UnsupportedSource,
    UnsupportedEndianMode(u8),
    TruncatedBuffer,
    InvalidPhysicalAddress(u32),
}

/// Decode the exact little-bit-endian Xenos initiator register layout used by
/// Canary's ExecutePacketType3Draw. The 0x22 packet has a leading visibility
/// token, whereas 0x36 starts immediately with the initiator register.
pub fn decode_gpu_draw_packet(
    opcode: u8,
    arguments: &[u32],
) -> Result<GpuDrawCommand, GpuDrawDecodeError> {
    let (initiator_offset, viz_query_condition) = match opcode {
        0x22 => (1, arguments.first().copied()),
        0x36 => (0, None),
        _ => return Err(GpuDrawDecodeError::UnsupportedOpcode(opcode)),
    };
    let raw = *arguments
        .get(initiator_offset)
        .ok_or(GpuDrawDecodeError::MissingInitiator)?;
    let source = (raw >> 6) & 3;
    let index_size_bytes = if raw & 0x800 != 0 { 4 } else { 2 };
    let index_source = match source {
        0 => {
            let dma = arguments
                .get(initiator_offset + 1..initiator_offset + 3)
                .ok_or(GpuDrawDecodeError::MissingDmaArguments)?;
            GpuDrawIndexSource::Dma {
                physical_address: dma[0] & 0x1FFF_FFFF,
                length_bytes: (dma[1] & 0xFF_FFFF) * index_size_bytes as u32,
                endian_mode: (dma[1] >> 30) as u8,
            }
        }
        1 => GpuDrawIndexSource::Immediate,
        2 => GpuDrawIndexSource::AutoIndex,
        _ => return Err(GpuDrawDecodeError::ReservedIndexSource),
    };
    let primitive_type = (raw & 0x3F) as u8;
    Ok(GpuDrawCommand {
        header_opcode: opcode,
        raw_initiator: raw,
        primitive_type,
        index_count: (raw >> 16) as u16,
        index_size_bytes,
        major_mode_explicit: ((raw >> 8) & 3) != 0 || primitive_type >= 0x10,
        not_end_of_packet: raw & 0x1000 != 0,
        viz_query_condition,
        index_source,
    })
}

/// The Canary Vulkan/D3D12 IssueDraw early return for a missing color/depth
/// render surface. The first XSDK point is known to have pitch zero.
/// COPY mode is deliberately excluded; writes still use regular PM4 RPTR.
fn is_surface_less_guest_point(draw: &GpuDrawCommand, registers: &[u32]) -> bool {
    draw.header_opcode == 0x36
        && draw.primitive_type == 1
        && draw.index_count == 1
        && matches!(draw.index_source, GpuDrawIndexSource::AutoIndex)
        && registers.get(0x2208).copied() == Some(4)
        && registers
            .get(0x2000)
            .copied()
            .is_some_and(|surface| surface & 0x3FFF == 0)
}

/// Validate a complete guest indirect list before applying any effects.
/// Supported commands are register writes, pointer-based IM_LOAD, WAIT_REG_MEM,
/// EVENT_WRITE_SHD, NOP and decodable draws. Draws are captured with their
/// guest state but remain pending; they are not retired or rendered here.
struct PreparedIndirectSegment {
    registers: RegisterWrites,
    /// The packets themselves, for their room.
    words: Vec<u32>,
    physical: Vec<(u32, u32)>,
    shaders: Vec<(GpuShaderStage, SharedWords)>,
    pending_draw: Option<GpuPendingDrawDiagnostic>,
    /// Number of packets actually consumed in this segment (not the tail length).
    packets: u64,
    /// First dword after the consumed segment, relative to the list base.
    next_offset: u32,
    last_event: Option<u8>,
    last_invalidation_mask: Option<u32>,
    /// XE_SWAP requests are held until the complete indirect list retires.
    swap_requests: Vec<(u32, u32, u32, Option<[u32; 6]>)>,
    requires_coherence: bool,
    /// A nested INDIRECT_BUFFER (base, dwords) ends the segment; the caller descends into it.
    nested: Option<(u32, u32)>,
    /// (word index: mask lo, mask hi, select lo, select hi; value), in packet order.
    bin_writes: Vec<(u8, u32)>,
    /// PM4_INTERRUPT CPU masks, raised only when the list commits.
    interrupts: Vec<u32>,
    /// EVENT_WRITE_SHD counter stores: (index into `physical`, endian flags); the word is
    /// filled with the live vblank counter when the segment commits.
    counter_writes: Vec<(usize, u32)>,
    /// EVENT_WRITE_ZPD reports: index into `physical` of the first of their eight words,
    /// filled with the running sample counter when the segment commits.
    sample_reports: Vec<usize>,
    /// A WAIT_REG_MEM that does not hold yet: (offset dwords, header, words). Everything
    /// before it is complete and commits; the list resumes at the wait.
    wait: Option<(u32, u32, Vec<u32>)>,
}

#[derive(Debug)]
enum IndirectDecodeFailure {
    Unsupported {
        offset_dwords: Option<u32>,
        header: Option<u32>,
        words: Vec<u32>,
    },
    Physical(u32),
}

#[cfg(test)]
fn prepare_indirect_list<R>(
    base: u32,
    count: u32,
    cursor: u32,
    read_physical: &mut R,
    register_snapshot: &[u32],
    active_vertex_shader: &[u32],
    active_pixel_shader: &[u32],
) -> Result<PreparedIndirectSegment, IndirectDecodeFailure>
where
    R: FnMut(u32) -> Option<u32>,
{
    let mut prepared = prepare_indirect_list_with_bins(
        base,
        count,
        cursor,
        read_physical,
        register_snapshot,
        &active_vertex_shader.to_vec().into(),
        &active_pixel_shader.to_vec().into(),
        [None; 4],
        Default::default(),
    )?;
    if let Some(draw) = &mut prepared.pending_draw {
        draw.registers = with_writes(register_snapshot, &prepared.registers).into();
    }
    Ok(prepared)
}

/// The register writes of a segment in order. Titles write thousands of shader constants a draw,
/// nearly all of them in long runs.
#[derive(Debug, Default)]
struct RegisterWrites {
    /// The first register and the length of each run.
    runs: Vec<(usize, usize)>,
    /// The values of all runs, one after another.
    values: Vec<u32>,
}

impl RegisterWrites {
    fn push(&mut self, register: usize, value: u32) {
        self.push_run(register, &[value]);
    }

    fn push_run(&mut self, first: usize, values: &[u32]) {
        self.values.extend_from_slice(values);
        self.note_run(first, values.len());
    }

    /// Names the registers of the last `length` values.
    fn note_run(&mut self, first: usize, length: usize) {
        match self.runs.last_mut() {
            _ if length == 0 => {}
            Some((start, count)) if *start + *count == first => *count += length,
            _ => self.runs.push((first, length)),
        }
    }

    /// The last value written to a register.
    fn last(&self, register: usize) -> Option<u32> {
        let mut end = self.values.len();
        for &(first, length) in self.runs.iter().rev() {
            let start = end - length;
            if (first..first + length).contains(&register) {
                return Some(self.values[start + register - first]);
            }
            end = start;
        }
        None
    }

    fn apply(&self, registers: &mut [u32]) {
        let mut start = 0;
        for &(first, length) in &self.runs {
            registers[first..first + length].copy_from_slice(&self.values[start..start + length]);
            start += length;
        }
    }

    fn clear(&mut self) {
        self.runs.clear();
        self.values.clear();
    }

    fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    #[cfg(test)]
    fn list(&self) -> Vec<(usize, u32)> {
        let registers = self.runs.iter().flat_map(|(first, n)| *first..first + n);
        registers.zip(self.values.iter().copied()).collect()
    }
}

/// Where a command list is read from.
trait ListReader {
    fn word(&mut self, physical: u32) -> Option<u32>;

    /// Appends `count` words; on failure returns the address of the first unreadable one.
    fn words(&mut self, physical: u32, count: u32, out: &mut Vec<u32>) -> Result<(), u32> {
        for index in 0..count {
            let address = physical.wrapping_add(index * 4);
            out.push(self.word(address).ok_or(address)?);
        }
        Ok(())
    }
}

impl<F: FnMut(u32) -> Option<u32>> ListReader for F {
    fn word(&mut self, physical: u32) -> Option<u32> {
        self(physical)
    }
}

/// Reads a list from guest memory, many words at a time where it can.
struct MemoryListReader<'a, 'b, 'c> {
    memory: &'a std::cell::RefCell<&'b mut crate::physical_memory::GuestPhysicalMemory<'c>>,
    /// The end and the size of the ring, for a packet of the ring itself: it may continue at the
    /// ring's start.
    ring: Option<(u32, u32)>,
}

impl ListReader for MemoryListReader<'_, '_, '_> {
    fn word(&mut self, physical: u32) -> Option<u32> {
        let address = match self.ring {
            Some((end, size)) if physical >= end => physical - size,
            _ => physical,
        };
        self.memory.borrow().read_u32_be(address).ok()
    }

    fn words(&mut self, physical: u32, count: u32, out: &mut Vec<u32>) -> Result<(), u32> {
        let done = if self.ring.is_none() {
            self.memory.borrow().read_words(physical, count, out)
        } else {
            0
        };
        for index in done..count {
            let address = physical.wrapping_add(index * 4);
            out.push(self.word(address).ok_or(address)?);
        }
        Ok(())
    }
}

/// A register as the packets of a segment left it: its last write there, or its value before.
fn effective(before: &[u32], writes: &RegisterWrites, register: usize) -> u32 {
    writes
        .last(register)
        .unwrap_or_else(|| before.get(register).copied().unwrap_or(0))
}

fn with_writes(before: &[u32], writes: &RegisterWrites) -> Vec<u32> {
    let mut registers = before.to_vec();
    registers.resize(XENON_GPU_REGISTER_COUNT, 0);
    writes.apply(&mut registers);
    registers
}

/// `bin_words` are the guest's last bin mask/select words (lo/hi each); `None` means every bin
/// selected. A predicated packet runs only when `(mask & select) != 0` over 64 bits. The last
/// argument is room to work in, from an earlier segment.
#[allow(clippy::too_many_arguments)]
fn prepare_indirect_list_with_bins<R>(
    base: u32,
    count: u32,
    cursor: u32,
    read_physical: &mut R,
    register_snapshot: &[u32],
    active_vertex_shader: &SharedWords,
    active_pixel_shader: &SharedWords,
    mut bin_words: [Option<u32>; 4],
    (mut words, mut registers): (Vec<u32>, RegisterWrites),
) -> Result<PreparedIndirectSegment, IndirectDecodeFailure>
where
    R: ListReader,
{
    // Canary's length field has 20 bits, which is also this decoder's bound (packets are read
    // one at a time, so a long buffer allocates nothing up front). A real title's per-frame
    // draw list is a few thousand dwords (RoboBlitz: 4471).
    if base & 3 != 0 || count == 0 || count > 0x000F_FFFF || cursor > count {
        return Err(IndirectDecodeFailure::Unsupported {
            offset_dwords: None,
            header: None,
            words: Vec::new(),
        });
    }
    let byte_count = count
        .checked_mul(4)
        .ok_or(IndirectDecodeFailure::Unsupported {
            offset_dwords: None,
            header: None,
            words: Vec::new(),
        })?;
    if base
        .checked_add(byte_count)
        .is_none_or(|end| end > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE)
    {
        return Err(IndirectDecodeFailure::Unsupported {
            offset_dwords: None,
            header: None,
            words: Vec::new(),
        });
    }
    let remaining = count - cursor;
    let segment_base = base + cursor * 4;
    // Read and decode one packet at a time. In particular, never touch bytes
    // after an internal draw until that draw has completed and execution resumes.
    words.clear();
    registers.clear();
    let mut packet_cursor = 0_u32;
    let mut prepared = PreparedIndirectSegment {
        registers,
        words: Vec::new(),
        physical: Vec::new(),
        shaders: Vec::new(),
        pending_draw: None,
        packets: 0,
        next_offset: cursor,
        last_event: None,
        last_invalidation_mask: None,
        swap_requests: Vec::new(),
        requires_coherence: false,
        nested: None,
        bin_writes: Vec::new(),
        interrupts: Vec::new(),
        counter_writes: Vec::new(),
        sample_reports: Vec::new(),
        wait: None,
    };
    let mut vertex_shader = active_vertex_shader.clone();
    let mut pixel_shader = active_pixel_shader.clone();
    while packet_cursor < remaining {
        let packet_offset = packet_cursor as usize;
        let header_address = segment_base + packet_cursor * 4;
        let packet_header = read_physical
            .word(header_address)
            .ok_or(IndirectDecodeFailure::Physical(header_address))?;
        words.push(packet_header);
        let packet = GpuPm4Packet::from_header(packet_header, packet_offset);
        let available_payload = remaining - packet_cursor - 1;
        if packet.payload_dwords > available_payload as usize {
            return Err(IndirectDecodeFailure::Unsupported {
                offset_dwords: Some(cursor + packet_cursor),
                header: Some(packet_header),
                words,
            });
        }
        read_physical
            .words(header_address + 4, packet.payload_dwords as u32, &mut words)
            .map_err(IndirectDecodeFailure::Physical)?;
        let packet_end = packet_cursor as usize + packet.payload_dwords + 1;
        prepared.packets += 1;
        prepared.next_offset = cursor + packet_end as u32;
        let start = packet_offset + 1;
        let args = &words[start..start + packet.payload_dwords];
        let kind = match packet.kind {
            GpuPm4PacketKind::Command {
                opcode,
                predicated: true,
            } => {
                // Canary (pm4_command_processor_implement.h): a predicated type-3 packet runs
                // only when (bin_select & bin_mask) != 0 over 64 bits, and a predicated
                // XE_SWAP (0x64) is always skipped. Both words start as 0x0000_0000_FFFF_FFFF.
                let bin =
                    |i: usize| bin_words[i].unwrap_or(if i % 2 == 0 { 0xFFFF_FFFF } else { 0 });
                let any_pass = bin(0) & bin(2) != 0 || bin(1) & bin(3) != 0;
                if !any_pass || opcode == 0x64 {
                    packet_cursor = packet_end as u32;
                    continue;
                }
                GpuPm4PacketKind::Command {
                    opcode,
                    predicated: false,
                }
            }
            other => other,
        };
        match kind {
            GpuPm4PacketKind::RegisterWrite {
                base_index,
                repeated,
            } => {
                let index = base_index as usize;
                if index >= XENON_GPU_REGISTER_COUNT
                    || (!repeated && args.len() > XENON_GPU_REGISTER_COUNT - index)
                {
                    return Err(IndirectDecodeFailure::Unsupported {
                        offset_dwords: Some(cursor + packet.offset_dwords as u32),
                        header: Some(packet.header),
                        words,
                    });
                }
                let scratch = GPU_SCRATCH_REG0..GPU_SCRATCH_REG0 + GPU_SCRATCH_REG_COUNT;
                if !repeated && (index + args.len() <= scratch.start || index >= scratch.end) {
                    prepared.registers.push_run(index, args);
                    packet_cursor = packet_end as u32;
                    continue;
                }
                for (offset, value) in args.iter().copied().enumerate() {
                    let target = index + if repeated { 0 } else { offset };
                    prepared.registers.push(target, value);
                    if let Some(write) = scratch_writeback(
                        |index| effective(register_snapshot, &prepared.registers, index),
                        target,
                    ) {
                        prepared.physical.push(write);
                    }
                }
            }
            GpuPm4PacketKind::Command {
                opcode: 0x3F | 0x37,
                predicated: false,
            } if args.len() == 2 && args[1] & !0x000F_FFFF == 0 => {
                // Nested INDIRECT_BUFFER: stop here (everything before it is already in
                // `prepared`) and let the caller run the child before returning to us.
                prepared.nested = Some((args[0], args[1]));
                return Ok(prepared);
            }
            GpuPm4PacketKind::Command {
                opcode: 0x21,
                predicated: false,
            } if args.len() == 3 => {
                // REG_RMW with the ring path's semantics (bits 31/30 take the AND/OR
                // operand from a register); applied to the IB's local register view so
                // later packets in the buffer see the result.
                let destination = (args[0] & 0x1FFF) as usize;
                let source = |flag: u32, value: u32| {
                    if args[0] & flag != 0 {
                        Some(effective(
                            register_snapshot,
                            &prepared.registers,
                            (value & 0x1FFF) as usize,
                        ))
                    } else {
                        Some(value)
                    }
                };
                let (Some(lhs), Some(rhs), true) = (
                    source(0x8000_0000, args[1]),
                    source(0x4000_0000, args[2]),
                    destination < XENON_GPU_REGISTER_COUNT,
                ) else {
                    return Err(IndirectDecodeFailure::Unsupported {
                        offset_dwords: Some(cursor + packet.offset_dwords as u32),
                        header: Some(packet.header),
                        words,
                    });
                };
                let value =
                    (effective(register_snapshot, &prepared.registers, destination) & lhs) | rhs;
                prepared.registers.push(destination, value);
            }
            GpuPm4PacketKind::Command {
                opcode: 0x27,
                predicated: false,
            } if args.len() == 2 => {
                // IM_LOAD fetches sequencer microcode from guest physical
                // memory. The low two address bits select the shader stage;
                // the second dword contains start (high 16) and size (low 16).
                let address_type = args[0];
                let shader_type = address_type & 3;
                let address = address_type & !3;
                let start = args[1] >> 16;
                let size = args[1] & 0xFFFF;
                let Some(stage) = (match shader_type {
                    0 => Some(GpuShaderStage::Vertex),
                    1 => Some(GpuShaderStage::Pixel),
                    _ => None,
                }) else {
                    return Err(IndirectDecodeFailure::Unsupported {
                        offset_dwords: Some(cursor + packet.offset_dwords as u32),
                        header: Some(packet.header),
                        words,
                    });
                };
                let byte_count =
                    size.checked_mul(4)
                        .ok_or_else(|| IndirectDecodeFailure::Unsupported {
                            offset_dwords: Some(cursor + packet.offset_dwords as u32),
                            header: Some(packet.header),
                            words: words.clone(),
                        })?;
                if start != 0
                    || size == 0
                    || address & 3 != 0
                    || address
                        .checked_add(byte_count)
                        .is_none_or(|end| end > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE)
                {
                    return Err(IndirectDecodeFailure::Unsupported {
                        offset_dwords: Some(cursor + packet.offset_dwords as u32),
                        header: Some(packet.header),
                        words,
                    });
                }
                let mut microcode = Vec::with_capacity(size as usize);
                read_physical
                    .words(address, size, &mut microcode)
                    .map_err(IndirectDecodeFailure::Physical)?;
                let active = match stage {
                    GpuShaderStage::Vertex => &mut vertex_shader,
                    GpuShaderStage::Pixel => &mut pixel_shader,
                };
                // Titles load the same shader again for one draw after another.
                if **active != microcode {
                    *active = microcode.into();
                }
                prepared.shaders.push((stage, active.clone()));
            }
            GpuPm4PacketKind::Command {
                opcode: 0x2F,
                predicated: false,
            } if args.len() == 3 => {
                // LOAD_ALU_CONSTANT (Canary ExecutePacketType3_LOAD_ALU_CONSTANT): copies
                // `size` dwords of shader constants from guest physical memory into the
                // constant register bank selected by the type (float 0x4000, fetch 0x4800,
                // bool 0x4900, loop 0x4908).
                let address = args[0] & 0x3FFF_FFFF;
                let index = args[1] & 0x7FF;
                let bank = (args[1] >> 16) & 0xFF;
                let size = args[2] & 0xFFF;
                let base_register = match bank {
                    0 => 0x4000_u32,
                    1 => 0x4800,
                    2 => 0x4900,
                    3 => 0x4908,
                    _ => {
                        return Err(IndirectDecodeFailure::Unsupported {
                            offset_dwords: Some(cursor + packet.offset_dwords as u32),
                            header: Some(packet.header),
                            words,
                        });
                    }
                };
                let first = (base_register + index) as usize;
                let room = XENON_GPU_REGISTER_COUNT.saturating_sub(first);
                let start = prepared.registers.values.len();
                read_physical
                    .words(address, size, &mut prepared.registers.values)
                    .map_err(IndirectDecodeFailure::Physical)?;
                let kept = room.min(size as usize);
                prepared.registers.values.truncate(start + kept);
                prepared.registers.note_run(first, kept);
            }
            GpuPm4PacketKind::Command {
                opcode: 0x22 | 0x36,
                predicated: false,
            } => {
                let draw = decode_gpu_draw_packet(((packet.header >> 8) & 0x7F) as u8, args)
                    .map_err(|_| IndirectDecodeFailure::Unsupported {
                        offset_dwords: Some(cursor + packet.offset_dwords as u32),
                        header: Some(packet.header),
                        words: words.clone(),
                    })?;
                if prepared.pending_draw.is_none() {
                    prepared.pending_draw = Some(GpuPendingDrawDiagnostic {
                        draw,
                        // Those in effect once this segment is committed: the caller's.
                        registers: SharedWords::default(),
                        vertex_microcode: vertex_shader.clone(),
                        pixel_microcode: pixel_shader.clone(),
                    });
                }
                // Diagnostic capture stops at the first draw. No packet in
                // this list has been committed, so later operations cannot
                // be observed as completed before the draw is actually run.
                prepared.words = words;
                return Ok(prepared);
            }
            GpuPm4PacketKind::Command {
                opcode: 0x3C,
                predicated: false,
            } if args.len() == 5 => {
                let wait_info = args[0];
                let location = args[1];
                let reference = args[2];
                let mask = args[3];
                let value = if wait_info & 0x10 != 0 {
                    let physical = location & !3 & 0x1FFF_FFFF;
                    if physical > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE - 4 {
                        return Err(IndirectDecodeFailure::Physical(physical));
                    }
                    // Words stored earlier in this list (scratch write-back, EVENT_WRITE_SHD)
                    // are not in guest memory until the list commits, but the CP has
                    // executed them by the time it reaches this wait.
                    let pending = prepared
                        .physical
                        .iter()
                        .rev()
                        .find(|(address, _)| *address == physical)
                        .map(|(_, word)| *word);
                    let guest_word = match pending {
                        Some(word) => word,
                        None => read_physical
                            .word(physical)
                            .ok_or(IndirectDecodeFailure::Physical(physical))?,
                    };
                    xenos_gpu_swap32(guest_word.swap_bytes(), location & 3)
                } else {
                    let register = location as usize;
                    if register >= XENON_GPU_REGISTER_COUNT {
                        return Err(IndirectDecodeFailure::Unsupported {
                            offset_dwords: Some(cursor + packet.offset_dwords as u32),
                            header: Some(packet.header),
                            words,
                        });
                    }
                    let mut observed = effective(register_snapshot, &prepared.registers, register);
                    if register == 0x0A31 && observed & 0x8000_0000 != 0 {
                        // Defer the actual device barrier until the complete
                        // indirect list has passed validation. The temporary
                        // register view models MakeCoherent's status clear;
                        // no guest state is committed unless the backend
                        // subsequently confirms the barrier.
                        prepared.requires_coherence = true;
                        observed &= !0x8000_0000;
                        prepared.registers.push(register, observed);
                    }
                    observed
                };
                if !gpu_wait_condition(value & mask, reference, wait_info) {
                    // The CP spins on this packet while everything before it has already
                    // taken effect (scratch write-back, interrupts, events). Hand that
                    // prefix back and park the list on the wait.
                    prepared.packets -= 1;
                    prepared.next_offset = cursor + packet_cursor;
                    prepared.wait =
                        Some((cursor + packet.offset_dwords as u32, packet.header, words));
                    return Ok(prepared);
                }
            }
            GpuPm4PacketKind::Command {
                opcode: 0x45,
                predicated: false,
            } if args.len() == 6 => {
                // COND_WRITE: poll a register or memory word, and when the condition holds
                // write a register or memory word (Canary ExecutePacketType3_COND_WRITE).
                let (wait_info, poll, reference, mask, target, data) =
                    (args[0], args[1], args[2], args[3], args[4], args[5]);
                let unsupported = |words: Vec<u32>| IndirectDecodeFailure::Unsupported {
                    offset_dwords: Some(cursor + packet.offset_dwords as u32),
                    header: Some(packet.header),
                    words,
                };
                let value = if wait_info & 0x10 != 0 {
                    let physical = poll & !3 & 0x1FFF_FFFF;
                    if physical > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE - 4 {
                        return Err(IndirectDecodeFailure::Physical(physical));
                    }
                    let guest_word = match prepared
                        .physical
                        .iter()
                        .rev()
                        .find(|(address, _)| *address == physical)
                    {
                        Some((_, word)) => *word,
                        None => read_physical
                            .word(physical)
                            .ok_or(IndirectDecodeFailure::Physical(physical))?,
                    };
                    xenos_gpu_swap32(guest_word.swap_bytes(), poll & 3)
                } else {
                    let register = poll as usize;
                    if register >= XENON_GPU_REGISTER_COUNT {
                        return Err(unsupported(words));
                    }
                    effective(register_snapshot, &prepared.registers, register)
                };
                if gpu_wait_condition(value & mask, reference, wait_info) {
                    if wait_info & 0x100 != 0 {
                        let physical = target & !3 & 0x1FFF_FFFF;
                        if physical > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE - 4 {
                            return Err(IndirectDecodeFailure::Physical(physical));
                        }
                        prepared
                            .physical
                            .push((physical, event_word_for_guest_memory(data, target & 3)));
                    } else {
                        let register = target as usize;
                        if register >= XENON_GPU_REGISTER_COUNT {
                            return Err(unsupported(words));
                        }
                        prepared.registers.push(register, data);
                        if let Some(write) = scratch_writeback(
                            |index| effective(register_snapshot, &prepared.registers, index),
                            register,
                        ) {
                            prepared.physical.push(write);
                        }
                    }
                }
            }
            GpuPm4PacketKind::Command {
                opcode: 0x58,
                predicated: false,
            } if args.len() == 3 => {
                let physical = args[1] & !3 & 0x1FFF_FFFF;
                if physical > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE - 4 {
                    return Err(IndirectDecodeFailure::Physical(physical));
                }
                if args[0] & 0x8000_0000 != 0 {
                    // The vblank counter, sampled when the segment commits.
                    prepared
                        .counter_writes
                        .push((prepared.physical.len(), args[1] & 3));
                    prepared.physical.push((physical, 0));
                } else {
                    prepared
                        .physical
                        .push((physical, event_word_for_guest_memory(args[2], args[1] & 3)));
                }
                prepared.last_event = Some((args[0] & 0x3F) as u8);
            }
            GpuPm4PacketKind::Command {
                opcode: 0x5B,
                predicated: false,
            } if args.len() == 1 => {
                let physical =
                    effective(register_snapshot, &prepared.registers, RB_SAMPLE_COUNT_ADDR)
                        & !3
                        & 0x1FFF_FFFF;
                if physical > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE - 32 {
                    return Err(IndirectDecodeFailure::Physical(physical));
                }
                if physical != 0 {
                    prepared.sample_reports.push(prepared.physical.len());
                    prepared
                        .physical
                        .extend((0..8).map(|word| (physical + word * 4, 0)));
                }
                prepared.last_event = Some((args[0] & 0x3F) as u8);
            }
            GpuPm4PacketKind::Command {
                opcode: 0x46,
                predicated: false,
            } if args.len() == 1 => {
                // One-DWORD EVENT_WRITE only latches the event initiator.
                prepared.last_event = Some((args[0] & 0x3F) as u8);
            }
            GpuPm4PacketKind::Command {
                opcode: 0x2B,
                predicated: false,
            } if args.len() >= 2 => {
                // IM_LOAD_IMMEDIATE carries the shader words inline in the
                // packet. Keep the same stage/length validation as the ring
                // path and update the local shader view for later IB draws.
                let shader_type = args[0];
                let start = args[1] >> 16;
                let size = (args[1] & 0xFFFF) as usize;
                if start != 0 || size == 0 || size != args.len() - 2 || shader_type > 1 {
                    return Err(IndirectDecodeFailure::Unsupported {
                        offset_dwords: Some(cursor + packet.offset_dwords as u32),
                        header: Some(packet.header),
                        words,
                    });
                }
                let microcode = SharedWords::from(args[2..].to_vec());
                let stage = if shader_type == 0 {
                    vertex_shader = microcode.clone();
                    GpuShaderStage::Vertex
                } else {
                    pixel_shader = microcode.clone();
                    GpuShaderStage::Pixel
                };
                prepared.shaders.push((stage, microcode));
            }
            GpuPm4PacketKind::Command {
                opcode: 0x3B,
                predicated: false,
            } if args.len() == 1 => {
                // Match the direct-ring path: retain the selective
                // invalidation mask for the renderer without inventing
                // cache effects that are not implemented yet.
                prepared.last_invalidation_mask = Some(args[0]);
            }
            GpuPm4PacketKind::Command {
                opcode: 0x64,
                predicated: false,
            } if args.len() >= 4 => {
                // XE_SWAP inside an INDIRECT_BUFFER is validated here but
                // cannot be published until every preceding draw and the
                // complete parent list have retired.
                let frontbuffer = args[1];
                let width = args[2];
                let height = args[3];
                if args[0] != 0x5357_4150
                    || frontbuffer >= crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE
                    || width == 0
                    || height == 0
                {
                    return Err(IndirectDecodeFailure::Unsupported {
                        offset_dwords: Some(cursor + packet.offset_dwords as u32),
                        header: Some(packet.header),
                        words,
                    });
                }
                prepared.swap_requests.push((
                    frontbuffer,
                    width,
                    height,
                    capture_swap_texture_fetch(&with_writes(
                        register_snapshot,
                        &prepared.registers,
                    )),
                ));
            }
            GpuPm4PacketKind::Nop => {}
            // A type-3 NOP (any length) has no effects, as in the ring. Nor do the waits for work
            // that is already done here (WAIT_FOR_IDLE, WAIT_IB_PFD_COMPLETE), CONTEXT_UPDATE,
            // and VIZ_QUERY, whose results nothing reads: every draw counts as visible.
            GpuPm4PacketKind::Command {
                opcode: 0x10 | 0x23 | 0x26 | 0x5D | 0x5E,
                predicated: false,
            } => {}
            GpuPm4PacketKind::TwoRegisters {
                first_index,
                second_index,
            } => {
                prepared.registers.push(first_index as usize, args[0]);
                prepared.registers.push(second_index as usize, args[1]);
            }
            GpuPm4PacketKind::Command {
                opcode: opcode @ (0x2D | 0x55 | 0x56),
                predicated: false,
            } if args.len() >= 2 => {
                // SET_CONSTANT names a bank and an offset in it; SET_CONSTANT2 and
                // SET_SHADER_CONSTANTS name the first register.
                let first = if opcode == 0x2D {
                    let bank = match (args[0] >> 16) & 0xFF {
                        0 => 0x4000,
                        1 => 0x4800,
                        2 => 0x4900,
                        3 => 0x4908,
                        4 => 0x2000,
                        _ => XENON_GPU_REGISTER_COUNT,
                    };
                    bank + (args[0] & 0x7FF) as usize
                } else {
                    (args[0] & 0xFFFF) as usize
                };
                if first + args.len() - 1 > XENON_GPU_REGISTER_COUNT {
                    return Err(IndirectDecodeFailure::Unsupported {
                        offset_dwords: Some(cursor + packet.offset_dwords as u32),
                        header: Some(packet.header),
                        words,
                    });
                }
                prepared.registers.push_run(first, &args[1..]);
            }
            GpuPm4PacketKind::Command {
                opcode: opcode @ (0x3D | 0x3E | 0x5A),
                predicated: false,
            } if args.len() >= 2 => {
                // MEM_WRITE (address, data...), REG_TO_MEM (register, address) and
                // EVENT_WRITE_EXT (initiator, address): the last reports the area earlier draws
                // touched, always the whole 8192x8192 in units of 8 pixels.
                let (target, values) = match opcode {
                    0x3D => (args[0], args[1..].to_vec()),
                    0x3E => {
                        let register = args[0] as usize;
                        let value = effective(register_snapshot, &prepared.registers, register);
                        (args[1], vec![value])
                    }
                    _ => {
                        prepared.last_event = Some((args[0] & 0x3F) as u8);
                        (args[1] & !3, vec![0x0004_0000, 0x0004_0000, 0x0100_0000])
                    }
                };
                let physical = target & !3 & 0x1FFF_FFFF;
                let end = u64::from(physical) + values.len() as u64 * 4;
                if end > u64::from(crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE) {
                    return Err(IndirectDecodeFailure::Physical(physical));
                }
                let values = values
                    .into_iter()
                    .map(|value| event_word_for_guest_memory(value, target & 3));
                prepared
                    .physical
                    .extend((physical..).step_by(4).zip(values));
            }
            GpuPm4PacketKind::Command {
                opcode: opcode @ 0x60..=0x63,
                predicated: false,
            } if args.len() == 1 => {
                // SET_BIN_MASK_LO/HI, SET_BIN_SELECT_LO/HI: words 0/1 are the mask's low/high
                // halves, 2/3 the select's.
                prepared.bin_writes.push((opcode - 0x60, args[0]));
                bin_words[usize::from(opcode - 0x60)] = Some(args[0]);
            }
            GpuPm4PacketKind::Command {
                opcode: 0x54,
                predicated: false,
            } if args.len() == 1 => {
                // PM4_INTERRUPT: Canary dispatches the graphics-interrupt callback (source 1)
                // once per CPU bit set in the mask. Held until the list commits.
                prepared.interrupts.push(args[0]);
            }
            GpuPm4PacketKind::Command {
                opcode: opcode @ (0x50 | 0x51),
                predicated: false,
            } if args.len() == 2 => {
                // SET_BIN_MASK / SET_BIN_SELECT: 64-bit value, high dword first (Canary reads
                // val_hi then val_lo).
                let first = if opcode == 0x50 { 0 } else { 2 };
                for (word, value) in [(first, args[1]), (first + 1, args[0])] {
                    prepared.bin_writes.push((word, value));
                    bin_words[usize::from(word)] = Some(value);
                }
            }
            _ => {
                return Err(IndirectDecodeFailure::Unsupported {
                    offset_dwords: Some(cursor + packet.offset_dwords as u32),
                    header: Some(packet.header),
                    words,
                });
            }
        }
        packet_cursor = packet_end as u32;
    }
    prepared.words = words;
    Ok(prepared)
}

/// Materialize the vertex index sequence visible to a Xenos draw. Canary
/// supplies generated indices for auto-index draws and reads DMA indices
/// through the GPU physical aperture with an endian mode from VGT_DMA_SIZE.
/// Guest-memory callback words are big-endian, while the GPU sees the
/// underlying bytes as little-endian before its configured swap.
pub fn resolve_gpu_draw_indices<R>(
    draw: &GpuDrawCommand,
    mut read_physical: R,
) -> Result<Vec<u32>, GpuDrawIndexError>
where
    R: FnMut(u32) -> Option<u32>,
{
    let count = u32::from(draw.index_count);
    match draw.index_source {
        GpuDrawIndexSource::AutoIndex => Ok((0..count).collect()),
        GpuDrawIndexSource::Immediate => Err(GpuDrawIndexError::UnsupportedSource),
        GpuDrawIndexSource::Dma {
            physical_address,
            length_bytes,
            endian_mode,
        } => {
            let width = u32::from(draw.index_size_bytes);
            if !matches!(width, 2 | 4) {
                return Err(GpuDrawIndexError::UnsupportedSource);
            }
            if width == 2 && endian_mode > 1 {
                return Err(GpuDrawIndexError::UnsupportedEndianMode(endian_mode));
            }
            if endian_mode > 3 {
                return Err(GpuDrawIndexError::UnsupportedEndianMode(endian_mode));
            }
            if count * width > length_bytes {
                return Err(GpuDrawIndexError::TruncatedBuffer);
            }
            let base = physical_address & !(width - 1);
            let mut result = Vec::with_capacity(count as usize);
            for index in 0..count {
                let byte_offset = index * width;
                let address = base
                    .checked_add(byte_offset)
                    .filter(|address| *address <= 0x1FFF_FFFF)
                    .ok_or(GpuDrawIndexError::InvalidPhysicalAddress(base))?;
                let aligned = address & !3;
                let guest_word = read_physical(aligned)
                    .ok_or(GpuDrawIndexError::InvalidPhysicalAddress(aligned))?;
                let value = if width == 4 {
                    xenos_gpu_swap32(guest_word.swap_bytes(), u32::from(endian_mode))
                } else {
                    let bytes = guest_word.to_be_bytes();
                    let offset = (address & 3) as usize;
                    let little_endian_index =
                        u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
                    if endian_mode == 1 {
                        u32::from(little_endian_index.swap_bytes())
                    } else {
                        u32::from(little_endian_index)
                    }
                };
                result.push(value);
            }
            Ok(result)
        }
    }
}

/// The indices in `bytes`, `width` bytes each; the endianness has to be one that width allows.
pub fn decode_gpu_indices(bytes: &[u8], width: u32, endian_mode: u8) -> Vec<u32> {
    if width == 2 {
        let words = bytes.chunks_exact(2).map(|word| [word[0], word[1]]);
        if endian_mode == 1 {
            words.map(|word| u16::from_be_bytes(word).into()).collect()
        } else {
            words.map(|word| u16::from_le_bytes(word).into()).collect()
        }
    } else {
        bytes
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .map(|word| xenos_gpu_swap32(word, u32::from(endian_mode)))
            .collect()
    }
}

/// [`resolve_gpu_draw_indices`] over guest memory, reading the whole buffer at once.
fn resolve_gpu_draw_indices_from(
    draw: &GpuDrawCommand,
    memory: &crate::physical_memory::GuestPhysicalMemory<'_>,
    bytes: &mut Vec<u8>,
) -> Result<Vec<u32>, GpuDrawIndexError> {
    if let GpuDrawIndexSource::Dma {
        physical_address,
        length_bytes,
        endian_mode,
    } = draw.index_source
    {
        let width = u32::from(draw.index_size_bytes);
        let length = u32::from(draw.index_count) * width;
        let endian_valid = match width {
            2 => endian_mode <= 1,
            4 => endian_mode <= 3,
            _ => false,
        };
        if endian_valid && length <= length_bytes {
            bytes.resize(length as usize, 0);
            if memory.read_bytes(physical_address & !(width - 1), bytes) == bytes.len() {
                return Ok(decode_gpu_indices(bytes, width, endian_mode));
            }
        }
    }
    // Everything unusual, errors included.
    resolve_gpu_draw_indices(draw, |physical| memory.read_u32_be(physical).ok())
}

/// Xenos PM4 endianness transforms a 32-bit value before a host-endian
/// physical store. The Rust guest memory interface stores big-endian words,
/// so the final byte swap converts the Canary host-side store into the
/// equivalent CPU-visible guest word.
fn xenos_gpu_swap32(value: u32, endian: u32) -> u32 {
    match endian {
        0 => value,
        1 => ((value & 0x00FF_00FF) << 8) | ((value & 0xFF00_FF00) >> 8),
        2 => value.swap_bytes(),
        3 => value.rotate_left(16),
        _ => unreachable!("two-bit Xenos endian mode"),
    }
}

/// First CP scratch register (SCRATCH_REG0) and the registers that control its write-back.
const GPU_SCRATCH_REG0: usize = 0x0578;
const GPU_SCRATCH_REG_COUNT: usize = 8;
const GPU_SCRATCH_UMSK: usize = 0x01DC;
const GPU_SCRATCH_ADDR: usize = 0x01DD;

/// Canary CommandProcessor::WriteRegister: writing SCRATCH_REGn with its SCRATCH_UMSK bit set
/// also stores the value, as a plain (big-endian) guest word, at SCRATCH_ADDR + 4 * n. The
/// D3D runtime polls those words with WAIT_REG_MEM to synchronise with the command stream.
/// `registers` must already hold the new value of `register`.
fn scratch_writeback(registers: impl Fn(usize) -> u32, register: usize) -> Option<(u32, u32)> {
    let index = register.checked_sub(GPU_SCRATCH_REG0)?;
    if index >= GPU_SCRATCH_REG_COUNT || registers(GPU_SCRATCH_UMSK) & (1 << index) == 0 {
        return None;
    }
    // Canary's TranslatePhysical keeps the low 29 bits: a title may program SCRATCH_ADDR with
    // a 0xA/0xC-based alias of the physical page. The masked address is still range-checked.
    Some((
        registers(GPU_SCRATCH_ADDR).wrapping_add(index as u32 * 4) & 0x1FFF_FFFF,
        registers(register),
    ))
}

/// Guest address EVENT_WRITE_ZPD stores its sample counters at.
const RB_SAMPLE_COUNT_ADDR: usize = 0x2325;

fn event_word_for_guest_memory(value: u32, endian: u32) -> u32 {
    xenos_gpu_swap32(value, endian).swap_bytes()
}

/// MatchValueAndRef from Canary: the comparison selector occupies the
/// bottom three wait_info bits, with 7 meaning an unconditional match.
fn gpu_wait_condition(value: u32, reference: u32, wait_info: u32) -> bool {
    match wait_info & 7 {
        1 => value < reference,
        2 => value <= reference,
        3 => value == reference,
        4 => value != reference,
        5 => value >= reference,
        6 => value > reference,
        7 => true,
        _ => false,
    }
}

/// A successful submission must represent a fully completed draw, including
/// its resource writes, before returning. A future asynchronous Vulkan
/// implementation must wait for the corresponding GPU fence here; accepting
/// an enqueued draw is not sufficient to make later guest fences visible.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuDrawBackendError {
    MissingShader,
    UnsupportedPrimitive,
    UnsupportedState,
    UnsupportedStateAt(&'static str),
    UnsupportedRegisterState { index: usize, value: u32 },
    ResourceUnavailable,
    DeviceLost,
}

/// Result of submitting a draw inside an INDIRECT_BUFFER list.
/// Submitted is distinct from Completed: it must be polled, never resubmitted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuDrawSubmissionOutcome {
    Completed,
    Submitted { submission_id: u64 },
    Rejected(GpuDrawBackendError),
    Indeterminate,
}

/// Completion query for an asynchronous draw submission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuDrawCompletionStatus {
    Pending,
    Completed,
    Rejected(GpuDrawBackendError),
    Indeterminate,
}

pub trait GpuDrawBackend: Send + Sync {
    /// Complete a Xenos MakeCoherent operation before the command processor
    /// observes COHER_STATUS_HOST. Implementations must establish a real
    /// device-memory dependency; the default deliberately fails closed.
    fn make_coherent(&self) -> Result<(), GpuDrawBackendError> {
        Err(GpuDrawBackendError::UnsupportedState)
    }

    /// Whether the backend reads the indices of indirect draws from guest memory itself; it then
    /// gets none.
    fn reads_indices(&self) -> bool {
        false
    }

    fn execute_draw(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
    ) -> Result<(), GpuDrawBackendError>;

    /// Optionally present a retired XE_SWAP request. Return Ok(false) when
    /// this backend has no display sink. Ok(true) means the host WSI accepted
    /// the frame; it does not imply physical scanout, vblank or guest fence.
    /// The callback is valid only for this synchronous call and must not be retained.
    fn present_swap_request(
        &self,
        _request: &GpuSwapRequest,
        _read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<bool, GpuDrawBackendError> {
        Ok(false)
    }

    /// Optionally present a guest CRTC scanout flip. This path is independent
    /// of PM4 XE_SWAP and must not mutate guest fences or command-ring state.
    fn present_scanout_request(
        &self,
        _request: &GuestScanoutRequest,
        _read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<bool, GpuDrawBackendError> {
        Ok(false)
    }

    /// Provide access to physical guest words while the PM4 draw is pending.
    /// Values match the CPU-visible big-endian word convention used by the
    /// command processor; the backend must not retain this callback.
    ///
    /// Existing renderers remain compatible via the default forwarding path.
    /// A return of Ok(()) still means rendering and all associated writes
    /// have fully completed, not merely that resource reads succeeded.
    fn execute_draw_with_guest_memory(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        _read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<(), GpuDrawBackendError> {
        self.execute_draw(draw, vertex_microcode, pixel_microcode, indices, registers)
    }

    /// Exclusive guest-physical context for PM4 packets executed against
    /// mapped CPU/GPU aliases. Implementations must atomically commit all
    /// guest writes and complete GPU execution before reporting Ok.
    /// Unlike the legacy read-only adapter, the default fails closed.
    #[allow(clippy::too_many_arguments)]
    fn execute_draw_with_physical_memory(
        &self,
        _draw: &GpuDrawCommand,
        _vertex_microcode: &[u32],
        _pixel_microcode: &[u32],
        _indices: &[u32],
        _registers: &[u32],
        _memory: &mut crate::physical_memory::GuestPhysicalMemory<'_>,
        _snapshot: &GuestGpuSnapshot,
    ) -> Result<(), GpuDrawBackendError> {
        Err(GpuDrawBackendError::UnsupportedState)
    }

    /// Only this transaction-aware entrypoint may retire a physical PM4 draw
    /// when RPTR writeback is enabled. An Ok result certifies that GPU work
    /// completed and that *all* guest color writes AND the next RPTR value
    /// were committed in one atomic GuestPhysicalMemory batch.
    ///
    /// Do not implement this by forwarding to execute_draw_with_physical_memory
    /// or writing RPTR separately afterward: a failed RPTR write otherwise
    /// leaves a rendered/committed draw pending for replay.
    /// The default intentionally fails closed, including for legacy backends
    /// which report Ok from execute_draw_with_physical_memory.
    #[allow(clippy::too_many_arguments)]
    fn execute_draw_with_physical_memory_and_rptr(
        &self,
        _draw: &GpuDrawCommand,
        _vertex_microcode: &[u32],
        _pixel_microcode: &[u32],
        _indices: &[u32],
        _registers: &[u32],
        _memory: &mut crate::physical_memory::GuestPhysicalMemory<'_>,
        _snapshot: &GuestGpuSnapshot,
        _next_read_index: u32,
    ) -> Result<(), GpuDrawBackendError> {
        Err(GpuDrawBackendError::UnsupportedState)
    }

    /// Submit an indirect draw without retiring the parent ring packet.
    /// The default adapter is synchronous; Ok means the draw is fully complete.
    /// Asynchronous backends must return a stable identifier and override poll.
    #[allow(clippy::too_many_arguments)]
    fn execute_draw_with_physical_memory_only(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut crate::physical_memory::GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
    ) -> GpuDrawSubmissionOutcome {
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

    /// Submit a draw that runs inside a guest INDIRECT_BUFFER, with the buffer
    /// that contains it. Backends that build a typed guest snapshot (M3.5/M3.6)
    /// override this; the default keeps the pre-snapshot behaviour.
    #[allow(clippy::too_many_arguments)]
    fn execute_indirect_draw(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut crate::physical_memory::GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
        _indirect_buffer: GpuIndirectBufferSource,
    ) -> GpuDrawSubmissionOutcome {
        self.execute_draw_with_physical_memory_only(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            memory,
            snapshot,
        )
    }

    /// Poll an asynchronous submission. The default fails closed and never
    /// authorizes replay when the backend cannot establish completion.
    fn poll_draw_submission(&self, _submission_id: u64) -> GpuDrawCompletionStatus {
        GpuDrawCompletionStatus::Indeterminate
    }
}

/// The guest INDIRECT_BUFFER (physical base, length in dwords) that holds a draw.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuIndirectBufferSource {
    pub base: u32,
    pub dwords: u32,
}

/// Words that are cheap to clone; a clone is copied only when one of the holders writes.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SharedWords(Arc<Vec<u32>>);

impl From<Vec<u32>> for SharedWords {
    fn from(words: Vec<u32>) -> Self {
        Self(Arc::new(words))
    }
}

impl std::ops::Deref for SharedWords {
    type Target = Vec<u32>;

    fn deref(&self) -> &Vec<u32> {
        &self.0
    }
}

impl std::ops::DerefMut for SharedWords {
    fn deref_mut(&mut self) -> &mut Vec<u32> {
        Arc::make_mut(&mut self.0)
    }
}

/// Read-only state observed at a blocked guest draw. Never completes PM4.
#[derive(Clone, Debug)]
pub struct GpuPendingDrawDiagnostic {
    pub draw: GpuDrawCommand,
    pub registers: SharedWords,
    pub vertex_microcode: SharedWords,
    pub pixel_microcode: SharedWords,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum IndirectDrawState {
    NotSubmitted,
    Submitted { submission_id: u64 },
    Rejected(GpuDrawBackendError),
    Indeterminate,
}

/// Persistent cursor for an INDIRECT_BUFFER dispatch. Cursor denotes effects
/// already committed, not merely packets already decoded. Parent RPTR remains
/// withheld until the entire indirect list has completed.
#[derive(Clone, Debug)]
struct IndirectResume {
    /// The outermost buffer named by the ring packet.
    root_base: u32,
    root_dwords: u32,
    /// The buffer being executed now (the root, or a nested child).
    base: u32,
    dwords: u32,
    cursor: u32,
    /// Parent segments (base, dwords, cursor after the nested packet), innermost last.
    stack: Vec<(u32, u32, u32)>,
    parent_next_rptr: u32,
    pending_draw: Option<GpuPendingDrawDiagnostic>,
    draw_state: IndirectDrawState,
    event_words: Vec<(u32, u32)>,
    last_event: Option<u8>,
    last_invalidation_mask: Option<u32>,
    /// Frontbuffer, extent and texture fetch, committed only with parent RPTR.
    swap_requests: Vec<(u32, u32, u32, Option<[u32; 6]>)>,
}

#[derive(Default)]
struct GpuCommandEngine {
    progress: GpuCommandProgress,
    micro_engine_data: Vec<u32>,
    active_vertex_shader: SharedWords,
    active_pixel_shader: SharedWords,
    pending_draw_diagnostic: Option<GpuPendingDrawDiagnostic>,
    indirect_resume: Option<IndirectResume>,
    /// Bin mask/select words last written by the guest; unwritten means every bin selected.
    bin_words: [Option<u32>; 4],
    /// Samples "passed" so far, as occlusion queries see it.
    passed_samples: u32,
    /// Scratch space for index buffers.
    index_bytes: Vec<u8>,
    /// Scratch space for the packets and register writes of a segment.
    segment_room: (Vec<u32>, RegisterWrites),
}

impl GpuCommandEngine {
    /// The next EVENT_WRITE_ZPD report (`xe_gpu_depth_sample_counts`): total, depth failed,
    /// depth passed and stencil failed, each split over two little-endian words. Draws are not
    /// counted; like Canary's fake mode, 100 more samples pass before every report, so whatever
    /// a query encloses is visible.
    fn next_sample_report(&mut self) -> [u32; 8] {
        self.passed_samples = self.passed_samples.wrapping_add(100);
        let half = self.passed_samples >> 1;
        let (a, b) = ((self.passed_samples - half).swap_bytes(), half.swap_bytes());
        [a, b, 0, 0, a, b, 0, 0]
    }
}

impl GpuPm4Packet {
    fn from_header(header: u32, offset_dwords: usize) -> Self {
        let kind = match header >> 30 {
            0 => GpuPm4PacketKind::RegisterWrite {
                base_index: (header & 0x7FFF) as u16,
                repeated: header & 0x8000 != 0,
            },
            1 => GpuPm4PacketKind::TwoRegisters {
                first_index: (header & 0x7FF) as u16,
                second_index: ((header >> 11) & 0x7FF) as u16,
            },
            2 => GpuPm4PacketKind::Nop,
            _ => GpuPm4PacketKind::Command {
                opcode: ((header >> 8) & 0x7F) as u8,
                predicated: header & 1 != 0,
            },
        };
        let payload_dwords = match kind {
            GpuPm4PacketKind::Nop => 0,
            GpuPm4PacketKind::TwoRegisters { .. } => 2,
            _ => (((header >> 16) & 0x3FFF) + 1) as usize,
        };
        Self {
            offset_dwords,
            header,
            payload_dwords,
            kind,
        }
    }
}

/// Parse a fully submitted PM4 packet sequence with bounds checks. Both type
/// 0 and type 3 encode payload length as count-minus-one; type 1 always has
/// two payload dwords, while type 2 is a single-dword NOP.
pub fn decode_pm4_packets(words: &[u32]) -> Result<Vec<GpuPm4Packet>, GpuPm4DecodeError> {
    let mut packets = Vec::new();
    let mut cursor = 0_usize;
    while cursor < words.len() {
        let packet = GpuPm4Packet::from_header(words[cursor], cursor);
        let payload_dwords = packet.payload_dwords;
        let remaining_dwords = words.len() - cursor - 1;
        if payload_dwords > remaining_dwords {
            return Err(GpuPm4DecodeError::TruncatedPacket {
                offset_dwords: cursor,
                payload_dwords,
                remaining_dwords,
            });
        }
        packets.push(packet);
        cursor += payload_dwords + 1;
    }
    Ok(packets)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuRingConfig {
    pub physical_base: u32,
    pub size_bytes: u32,
    /// RB_BUFSZ is log2 of the number of 64-bit (8-byte) units.
    pub size_log2: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuWritebackConfig {
    pub physical_address: u32,
    /// RB_BLKSZ is log2 of the writeback block size in bytes.
    pub block_size_log2: u8,
    /// Xenia's command-processor representation: bytes divided by 4.
    /// The synchronous HLE currently commits after each completed packet.
    pub update_frequency_dwords: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuInterruptCallback {
    pub process_id: u32,
    pub callback: u32,
    pub argument: u32,
}

/// Logical command-processor ownership established by the Vd* HLE.
///
/// This is kernel/guest ownership state, not proof that a physical GPU has
/// completed work or that the display controller has been initialized.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GpuCommandProcessorOwner {
    #[default]
    Unassigned,
    GuestTitle,
    System,
}

#[derive(Clone, Debug, Default)]
pub struct GuestGpuSnapshot {
    pub ring: Option<GpuRingConfig>,
    pub writeback: Option<GpuWritebackConfig>,
    pub interrupt: Option<GpuInterruptCallback>,
    pub command_processor_owner: GpuCommandProcessorOwner,
}

/// Read-only instrumentation of direct guest MMIO accesses to the XSDK display
/// controller. Does not synthesize device responses or scheduler events.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DisplayMmioObservation {
    pub register: u32,
    pub reads: u64,
    pub writes: u64,
    pub last_read: Option<u32>,
    pub last_write: Option<u32>,
}

// Direct MMIO provenance: scanout front-buffer register block, the paired
// 0x2840/0x2844 registers observed in XSDK's physical Guide capture,
// and the existing viewport/LUT/flip/vblank observations.
const DISPLAY_MMIO_INDICES: [u32; 11] = [
    0x1961, 0x1928, 0x183B, 0x1951, 0x194C, 0x1844, 0x1848, 0x184D, 0x184E, 0x0A10, 0x0A11,
];

/// Ordered evidence of MMIO access and engine export dispatch. Events do not
/// assert the origin of a register value or a completed hardware transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisplayCausalEvent {
    Mmio {
        register: u32,
        value: u32,
        write: bool,
    },
    EngineExport(&'static str),
}

const XSDK_KERNEL_VIEWPORT_REGISTER: usize = 0x1961;
const XSDK_LUT_AUTOFILL_REGISTER: usize = 0x1928;
const XSDK_CRTC_FLIP_CONTROL_REGISTER: usize = 0x183B;
const XSDK_CRTC_SCANOUT_SURFACE_REGISTER: usize = 0x1844;
const XSDK_CRTC_SCANOUT_PITCH_REGISTER: usize = 0x1848;
const XSDK_CRTC_SCANOUT_X_END_REGISTER: usize = 0x184D;
const XSDK_CRTC_SCANOUT_Y_END_REGISTER: usize = 0x184E;
const XSDK_CRTC_VBLANK_LINE_COUNTER_REGISTER: usize = 0x194C;
const XSDK_CRTC_INTERRUPT_STATUS_REGISTER: usize = 0x1951;
const XSDK_KERNEL_VIEWPORT: u32 = (640 << 16) | 480;

const MAX_DISPLAY_CAUSAL_EVENTS: usize = 256;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DisplayCausalTrace {
    pub events: Vec<DisplayCausalEvent>,
    pub truncated: bool,
}

/// Register-bank evidence at the instant an Xenos video export is called.
/// A nonzero register is not proof of a scanout or ownership transfer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VideoEngineRegisterSample {
    pub export: &'static str,
    pub viewport: u32,
    pub surface_address: u32,
    pub surface_pitch: u32,
    pub lut_autofill: u32,
    pub flip_control: u32,
}

/// A sampled guest CPU store into the GPU physical-memory alias.
/// This records provenance only; it does not imply GPU execution or rendering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuestPhysicalCpuWriteSample {
    pub sequence: u64,
    pub instruction_pc: u32,
    pub physical_address: u32,
    pub byte_length: u32,
    pub fnv1a64: u64,
}

/// Bounded evidence of guest CPU writes to the 512-MiB GPU physical aperture.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GuestPhysicalCpuWriteTrace {
    pub writes: u64,
    pub bytes: u64,
    pub samples: Vec<GuestPhysicalCpuWriteSample>,
}

#[derive(Default)]
struct GuestPhysicalCpuWriteRecorder {
    enabled: AtomicBool,
    writes: AtomicU64,
    bytes: AtomicU64,
    samples: Mutex<Vec<GuestPhysicalCpuWriteSample>>,
}

/// What the command processor tells the guest's side without making it wait for the lock that is
/// held while commands execute.
#[derive(Default)]
struct EngineSignals {
    swaps: AtomicU64,
    /// CPU masks of PM4_INTERRUPT packets the kernel has not yet turned into callbacks.
    interrupts: Mutex<Vec<u32>>,
}

impl EngineSignals {
    fn interrupt(&self, masks: impl IntoIterator<Item = u32>) {
        self.interrupts
            .lock()
            .expect("GPU interrupts poisoned")
            .extend(masks);
    }
}

#[derive(Default)]
struct CommandQueue {
    /// Ring write pointer the guest stored last, until the thread takes it.
    write_index: Option<u32>,
    busy: bool,
    stop: bool,
}

/// Since when the command thread has been working on what the ring held, so that a slow host GPU
/// can be told from a command stream that never gets anywhere.
#[derive(Default)]
struct BatchWatch(Mutex<Option<std::time::Instant>>);

impl BatchWatch {
    /// Longer than any batch takes unless the host itself holds it up.
    const HELD_UP: std::time::Duration = std::time::Duration::from_millis(250);

    fn begin(&self) {
        *self.0.lock().expect("GPU batch watch poisoned") = Some(std::time::Instant::now());
    }

    fn end(&self) {
        let began = self.0.lock().expect("GPU batch watch poisoned").take();
        if let Some(took) = began.map(|began| began.elapsed()) {
            if took >= std::time::Duration::from_secs(1) {
                eprintln!("gpu: the host took {} ms for one batch", took.as_millis());
            }
        }
    }

    fn held_up(&self) -> bool {
        self.0
            .lock()
            .expect("GPU batch watch poisoned")
            .is_some_and(|began| began.elapsed() >= Self::HELD_UP)
    }
}

/// The command processor running beside the guest CPU, as on the console. It executes the same
/// packets under the same rules as the synchronous path; only the guest no longer waits.
struct CommandThread {
    queue: Arc<(Mutex<CommandQueue>, std::sync::Condvar)>,
    batch: Arc<BatchWatch>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl CommandThread {
    /// How often an unmet WAIT_REG_MEM is tested again.
    const WAIT_POLL: std::time::Duration = std::time::Duration::from_micros(100);

    fn start(gpu: GuestGpuState, memory: crate::guest_arena::FlatMemory) -> std::io::Result<Self> {
        let queue = Arc::new((
            Mutex::new(CommandQueue::default()),
            std::sync::Condvar::new(),
        ));
        let shared = Arc::clone(&queue);
        let batch = Arc::new(BatchWatch::default());
        let watch = Arc::clone(&batch);
        let thread = std::thread::Builder::new()
            .name("gpu-commands".to_owned())
            .spawn(move || {
                let (queue, wake) = &*shared;
                let mut memory = crate::physical_memory::GuestPhysicalMemory::flat(memory);
                let mut write_index = 0;
                let mut waiting = false;
                loop {
                    {
                        let mut queue = queue.lock().expect("GPU queue poisoned");
                        queue.busy = false;
                        while queue.write_index.is_none() && !queue.stop {
                            if waiting {
                                queue = wake
                                    .wait_timeout(queue, Self::WAIT_POLL)
                                    .expect("GPU queue poisoned")
                                    .0;
                                break;
                            }
                            queue = wake.wait(queue).expect("GPU queue poisoned");
                        }
                        if queue.stop {
                            return;
                        }
                        write_index = queue.write_index.take().unwrap_or(write_index);
                        queue.busy = true;
                    }
                    watch.begin();
                    gpu.execute_known_pm4_prefix_with_physical_memory(write_index, &mut memory);
                    watch.end();
                    waiting = gpu.has_parked_wait();
                }
            })?;
        Ok(Self {
            queue,
            batch,
            thread: Some(thread),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CommandQueue> {
        assert!(
            self.thread
                .as_ref()
                .is_some_and(|thread| !thread.is_finished()),
            "the GPU command thread died"
        );
        self.queue.0.lock().expect("GPU queue poisoned")
    }
}

impl Drop for CommandThread {
    fn drop(&mut self) {
        if let Ok(mut queue) = self.queue.0.lock() {
            queue.stop = true;
        }
        self.queue.1.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Clone, Default)]
pub struct GuestGpuState {
    inner: Arc<Mutex<GuestGpuSnapshot>>,
    // Each GPU register is 32-bit, represented in the guest's native
    // big-endian byte ordering. This is the register-bank foundation:
    // command processor side effects and rendering remain unimplemented.
    registers: Arc<Mutex<SharedWords>>,
    /// Scratch-register write-backs caused by CPU MMIO writes; the command processor, which
    /// owns the physical-memory access, stores them the next time it runs.
    pending_scratch_writes: Arc<Mutex<Vec<(u32, u32)>>>,
    /// Canary's `counter_`: vblanks since start, stored by EVENT_WRITE_SHD with bit 31.
    vblank_counter: Arc<AtomicU64>,
    // Enabled only by KernelRuntime's explicit XSDK display compatibility profile.
    display_hle_profile_enabled: Arc<AtomicBool>,
    display_mmio_observations: Arc<Mutex<Vec<DisplayMmioObservation>>>,
    // Direct export dispatch observations, not proof of physical ownership.
    video_engine_requests: Arc<Mutex<Vec<&'static str>>>,
    video_engine_register_samples: Arc<Mutex<Vec<VideoEngineRegisterSample>>>,
    display_causal_trace: Arc<Mutex<DisplayCausalTrace>>,
    command_engine: Arc<Mutex<GpuCommandEngine>>,
    signals: Arc<EngineSignals>,
    command_thread: Arc<std::sync::OnceLock<CommandThread>>,
    draw_backend: Arc<Mutex<Option<Arc<dyn GpuDrawBackend>>>>,
    guest_physical_cpu_writes: Arc<GuestPhysicalCpuWriteRecorder>,
}

impl GuestGpuState {
    /// Enable bounded guest CPU write provenance for an explicit diagnostic run.
    pub fn enable_guest_physical_cpu_write_trace(&self) {
        self.guest_physical_cpu_writes
            .enabled
            .store(true, Ordering::Relaxed);
    }

    pub fn guest_physical_cpu_write_trace_enabled(&self) -> bool {
        self.guest_physical_cpu_writes
            .enabled
            .load(Ordering::Relaxed)
    }

    /// Record an architectural guest CPU store to its GPU physical-memory alias.
    /// Sampling is sparse and bounded so diagnostic tracing does not retain every pixel store.
    pub fn record_guest_physical_cpu_write(
        &self,
        instruction_pc: u32,
        guest_address: u32,
        bytes: &[u8],
    ) {
        if !self.guest_physical_cpu_write_trace_enabled() {
            return;
        }
        const ALIAS_BASE: u32 = 0xA000_0000;
        const ALIAS_END: u64 = 0xC000_0000;
        if bytes.is_empty()
            || guest_address < ALIAS_BASE
            || u64::from(guest_address) + bytes.len() as u64 > ALIAS_END
        {
            return;
        }
        let sequence = self
            .guest_physical_cpu_writes
            .writes
            .fetch_add(1, Ordering::Relaxed);
        self.guest_physical_cpu_writes
            .bytes
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        if sequence >= 32 && sequence % 4096 != 0 {
            return;
        }
        let mut hash = 0xCBF2_9CE4_8422_2325_u64;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
        let mut samples = self
            .guest_physical_cpu_writes
            .samples
            .lock()
            .expect("GPU CPU write trace poisoned");
        let sample = GuestPhysicalCpuWriteSample {
            sequence,
            instruction_pc,
            physical_address: guest_address - ALIAS_BASE,
            byte_length: bytes.len().min(u32::MAX as usize) as u32,
            fnv1a64: hash,
        };
        if samples.len() < 128 {
            samples.push(sample);
        } else {
            // Keep the first 32 writes and a rolling window of the latest 96
            // periodic samples, so long probes retain both setup and late-frame provenance.
            samples.remove(32);
            samples.push(sample);
        }
    }

    pub fn guest_physical_cpu_write_trace(&self) -> GuestPhysicalCpuWriteTrace {
        GuestPhysicalCpuWriteTrace {
            writes: self
                .guest_physical_cpu_writes
                .writes
                .load(Ordering::Relaxed),
            bytes: self.guest_physical_cpu_writes.bytes.load(Ordering::Relaxed),
            samples: self
                .guest_physical_cpu_writes
                .samples
                .lock()
                .expect("GPU CPU write trace poisoned")
                .clone(),
        }
    }

    fn record_display_causal_event(&self, event: DisplayCausalEvent) {
        let mut trace = self
            .display_causal_trace
            .lock()
            .expect("GPU display causal trace poisoned");
        if trace.events.len() < MAX_DISPLAY_CAUSAL_EVENTS {
            trace.events.push(event);
        } else {
            trace.truncated = true;
        }
    }

    /// Install the explicit XSDK compatibility display profile used by the M3
    /// guest probe. The values come from the XSDK hardware observation at title
    /// entry (640x480 kernel viewport); this is an HLE profile, not a claim that
    /// the Microsoft INIT_VIDEO_DRIVER or XAM boot sequence was executed.
    pub fn initialize_xsdk_display_profile(&self) {
        let mut registers = self.registers.lock().expect("GPU registers poisoned");
        if registers.is_empty() {
            registers.resize(XENON_GPU_REGISTER_COUNT, 0);
        }
        registers[XSDK_KERNEL_VIEWPORT_REGISTER] = XSDK_KERNEL_VIEWPORT;
        self.display_hle_profile_enabled
            .store(true, Ordering::Release);
    }

    /// Whether the explicit XSDK display profile (CRTC/vblank model) is active.
    pub fn display_profile_enabled(&self) -> bool {
        self.display_hle_profile_enabled.load(Ordering::Acquire)
    }

    /// Publishes Canary's vblank counter (60 Hz since start) for EVENT_WRITE_SHD.
    pub fn set_vblank_counter(&self, value: u32) {
        self.vblank_counter
            .store(u64::from(value), Ordering::Release);
    }

    /// Latches bit 0 (vblank) of the display interrupt status register that the
    /// guest's graphics-interrupt callback reads. Cleared for the mid-frame call.
    pub fn set_vblank_interrupt_status(&self, active: bool) {
        let mut registers = self.registers.lock().expect("GPU registers poisoned");
        if registers.is_empty() {
            registers.resize(XENON_GPU_REGISTER_COUNT, 0);
        }
        registers[XSDK_CRTC_INTERRUPT_STATUS_REGISTER] = u32::from(active);
    }

    /// Read-only state at a precise boundary, without generating guest MMIO
    /// reads. A captured value does not certify who initialized the display.
    pub fn scanout_register_baseline(&self) -> [u32; 6] {
        let registers = self.registers.lock().expect("GPU registers poisoned");
        let value = |index: usize| registers.get(index).copied().unwrap_or(0);
        [
            value(0x1961),
            value(0x1844),
            value(0x1848),
            value(0x1928),
            value(0x183B),
            value(0x0A10),
        ]
    }

    /// Present the current guest CRTC surface after a flip-control write.
    /// The physical-memory callback is borrowed for this synchronous call only.
    pub fn present_scanout_frame_with_physical_memory(
        &self,
        memory: &mut crate::physical_memory::GuestPhysicalMemory<'_>,
    ) -> Result<bool, GpuDrawBackendError> {
        let request = {
            let registers = self.registers.lock().expect("GPU registers poisoned");
            let value = |index: usize| registers.get(index).copied().unwrap_or(0);
            let request = GuestScanoutRequest {
                physical_base: value(XSDK_CRTC_SCANOUT_SURFACE_REGISTER),
                pitch_pixels: value(XSDK_CRTC_SCANOUT_PITCH_REGISTER),
                width: value(XSDK_CRTC_SCANOUT_X_END_REGISTER),
                height: value(XSDK_CRTC_SCANOUT_Y_END_REGISTER),
            };
            (request.physical_base != 0
                && request.pitch_pixels != 0
                && request.width != 0
                && request.height != 0)
                .then_some(request)
        };

        let Some(request) = request else {
            let mut engine = self
                .command_engine
                .lock()
                .expect("GPU command engine poisoned");
            engine.progress.scanout_flip_requests_total += 1;
            engine.progress.last_scanout_request = None;
            let error = GpuDrawBackendError::UnsupportedStateAt("scanout-config-unavailable");
            engine.progress.scanout_presentation_failures_total += 1;
            engine.progress.last_scanout_presentation_error = Some(error);
            return Err(error);
        };

        let backend = self
            .draw_backend
            .lock()
            .map_err(|_| GpuDrawBackendError::DeviceLost)?
            .clone();
        let mut read_physical = |address| memory.read_u32_be(address).ok();
        let result = backend.as_ref().map_or(Ok(false), |backend| {
            backend.present_scanout_request(&request, &mut read_physical)
        });

        let mut engine = self
            .command_engine
            .lock()
            .expect("GPU command engine poisoned");
        engine.progress.scanout_flip_requests_total += 1;
        engine.progress.last_scanout_request = Some(request);
        match result {
            Ok(true) => {
                engine.progress.presented_scanout_frames_total += 1;
                engine.progress.last_presented_scanout_request = Some(request);
                engine.progress.last_scanout_presentation_error = None;
            }
            Ok(false) => {}
            Err(error) => {
                engine.progress.scanout_presentation_failures_total += 1;
                engine.progress.last_scanout_presentation_error = Some(error);
            }
        }
        result
    }

    /// Ordered, bounded diagnostics only; this cannot prove a firmware/XAM
    /// bootstrap that the emulator has not run.
    pub fn display_causal_trace(&self) -> DisplayCausalTrace {
        self.display_causal_trace
            .lock()
            .expect("GPU display causal trace poisoned")
            .clone()
    }

    /// A kernel export was dispatched. This does not claim that XAM released
    /// hardware, that a display controller was initialized, or that a fence
    /// was completed.
    pub fn record_video_engine_request(&self, export: &'static str) {
        // Do not use read_mmio_bytes here: doing so would count diagnostic
        // snapshots as guest MMIO reads. Capture while holding the register
        // mutex, then release it before updating the event log.
        let sample = {
            let registers = self.registers.lock().expect("GPU registers poisoned");
            let value = |index: usize| registers.get(index).copied().unwrap_or(0);
            VideoEngineRegisterSample {
                export,
                viewport: value(0x1961),
                surface_address: value(0x1844),
                surface_pitch: value(0x1848),
                lut_autofill: value(0x1928),
                flip_control: value(0x183B),
            }
        };
        self.video_engine_requests
            .lock()
            .expect("GPU engine requests poisoned")
            .push(export);
        self.video_engine_register_samples
            .lock()
            .expect("GPU engine register samples poisoned")
            .push(sample);
        self.record_display_causal_event(DisplayCausalEvent::EngineExport(export));
    }

    /// Model the guest title acquiring command-processor ownership through
    /// VdInitializeEngines. Canary returns success without exposing this
    /// lifecycle state; XSDK's hardware path relies on the handoff before
    /// programming its ring. This does not initialize scanout or execute PM4.
    pub fn acquire_command_processor(&self) {
        self.record_video_engine_request("VdInitializeEngines");
        self.inner
            .lock()
            .expect("GPU state poisoned")
            .command_processor_owner = GpuCommandProcessorOwner::GuestTitle;
    }

    /// Model the system regaining command-processor ownership through
    /// VdShutdownEngines. No guest callback is invoked here: callback
    /// trampolines are a separate kernel-runtime capability.
    pub fn release_command_processor(&self) {
        self.record_video_engine_request("VdShutdownEngines");
        self.inner
            .lock()
            .expect("GPU state poisoned")
            .command_processor_owner = GpuCommandProcessorOwner::System;
    }

    pub fn video_engine_register_samples(&self) -> Vec<VideoEngineRegisterSample> {
        self.video_engine_register_samples
            .lock()
            .expect("GPU engine register samples poisoned")
            .clone()
    }

    pub fn video_engine_requests(&self) -> Vec<&'static str> {
        self.video_engine_requests
            .lock()
            .expect("GPU engine requests poisoned")
            .clone()
    }

    fn record_display_mmio(&self, address: u32, value: u32, write: bool) {
        let index = (address - XENON_GPU_MMIO_BASE) / 4;
        if !DISPLAY_MMIO_INDICES.contains(&index) {
            return;
        }
        let mut observations = self
            .display_mmio_observations
            .lock()
            .expect("GPU display observations poisoned");
        let entry = if let Some(existing) = observations
            .iter()
            .position(|entry| entry.register == index)
        {
            &mut observations[existing]
        } else {
            observations.push(DisplayMmioObservation {
                register: index,
                ..Default::default()
            });
            observations.last_mut().expect("inserted observation")
        };
        if write {
            entry.writes = entry.writes.saturating_add(1);
            entry.last_write = Some(value);
        } else {
            entry.reads = entry.reads.saturating_add(1);
            entry.last_read = Some(value);
        }
        drop(observations);
        self.record_display_causal_event(DisplayCausalEvent::Mmio {
            register: index,
            value,
            write,
        });
    }

    /// Observed direct guest MMIO reads/writes. The explicit XSDK HLE profile
    /// models only LUT autofill completion and the self-clearing CRTC apply bit;
    /// it does not synthesize vblank, scanout, frame presentation, or fences.
    pub fn display_mmio_observations(&self) -> Vec<DisplayMmioObservation> {
        self.display_mmio_observations
            .lock()
            .expect("GPU display observations poisoned")
            .clone()
    }

    /// Intersects the 64-KiB GPU MMIO aperture, including invalid accesses
    /// that straddle either boundary. Callers must reject a partial access.
    pub fn intersects_mmio(address: u32, length: usize) -> bool {
        if length == 0 {
            return false;
        }
        let start = u64::from(address);
        let end = start.saturating_add(length as u64);
        start < XENON_GPU_MMIO_END && end > u64::from(XENON_GPU_MMIO_BASE)
    }

    fn check_mmio(address: u32, length: usize) -> Result<usize, GpuConfigError> {
        let start = u64::from(address);
        let end = start
            .checked_add(length as u64)
            .ok_or(GpuConfigError::InvalidMmioRange)?;
        if start < u64::from(XENON_GPU_MMIO_BASE) || end > XENON_GPU_MMIO_END {
            return Err(GpuConfigError::InvalidMmioRange);
        }
        Ok((address - XENON_GPU_MMIO_BASE) as usize)
    }

    pub fn read_mmio_bytes(&self, address: u32, length: usize) -> Result<Vec<u8>, GpuConfigError> {
        self.read_mmio_bytes_at_clock(address, length, None)
    }

    /// Read guest MMIO using the runtime's monotonic clock. The explicit XSDK
    /// display profile derives a 60-Hz scanline counter from this clock instead
    /// of leaving VBLANK_LINE_COUNTER permanently at zero.
    pub fn read_mmio_bytes_with_clock(
        &self,
        address: u32,
        length: usize,
        guest_ticks: u64,
        tick_frequency: u64,
    ) -> Result<Vec<u8>, GpuConfigError> {
        self.read_mmio_bytes_at_clock(address, length, Some((guest_ticks, tick_frequency)))
    }

    fn read_mmio_bytes_at_clock(
        &self,
        address: u32,
        length: usize,
        guest_clock: Option<(u64, u64)>,
    ) -> Result<Vec<u8>, GpuConfigError> {
        let offset = Self::check_mmio(address, length)?;
        let registers = self.registers.lock().expect("GPU registers poisoned");
        let display_read_value = if length == 4 && offset % 4 == 0 {
            let index = offset / 4;
            let mut stored = registers.get(index).copied().unwrap_or(0);
            if index == 0x1951 && !self.display_hle_profile_enabled.load(Ordering::Acquire) {
                // D1MODE_VBLANK_VLINE_STATUS: Canary reports "vblank" on every read.
                stored = 1;
            }
            if index == XSDK_CRTC_VBLANK_LINE_COUNTER_REGISTER
                && self.display_hle_profile_enabled.load(Ordering::Acquire)
            {
                guest_clock
                    .map(|(ticks, frequency)| {
                        Self::display_scanline_from_clock(&registers, ticks, frequency)
                    })
                    .or(Some(stored))
            } else {
                Some(stored)
            }
        } else {
            None
        };
        let mut bytes = Vec::with_capacity(length);
        for relative in offset..offset + length {
            let mut word = registers.get(relative / 4).copied().unwrap_or(0);
            if relative / 4 == offset / 4 {
                if let Some(display_value) = display_read_value {
                    word = display_value;
                }
            }
            let shift = 8 * (3 - (relative & 3));
            bytes.push((word >> shift) as u8);
        }
        if let Some(value) = display_read_value {
            self.record_display_mmio(address, value, false);
        }
        Ok(bytes)
    }

    fn display_scanline_from_clock(
        registers: &[u32],
        guest_ticks: u64,
        tick_frequency: u64,
    ) -> u32 {
        if tick_frequency == 0 {
            return registers
                .get(XSDK_CRTC_VBLANK_LINE_COUNTER_REGISTER)
                .copied()
                .unwrap_or(0);
        }
        let visible_lines = registers
            .get(XSDK_CRTC_SCANOUT_Y_END_REGISTER)
            .copied()
            .unwrap_or(0);
        let total_lines = match visible_lines {
            480 => 525_u32,
            720 => 750,
            1080 => 1125,
            0 => 525,
            other => other
                .saturating_add((other.saturating_add(23)) / 24)
                .max(other + 1),
        };
        let frame_ticks = ((tick_frequency as u128 + 30) / 60).max(1);
        (((guest_ticks as u128 % frame_ticks) * total_lines as u128) / frame_ticks) as u32
    }

    pub fn write_mmio_bytes(&self, address: u32, bytes: &[u8]) -> Result<(), GpuConfigError> {
        let offset = Self::check_mmio(address, bytes.len())?;
        let mut registers = self.registers.lock().expect("GPU registers poisoned");
        if registers.is_empty() {
            registers.resize(XENON_GPU_REGISTER_COUNT, 0);
        }
        for (index, byte) in bytes.iter().enumerate() {
            let relative = offset + index;
            let shift = 8 * (3 - (relative & 3));
            let word = &mut registers[relative / 4];
            *word = (*word & !(0xFF_u32 << shift)) | (u32::from(*byte) << shift);
        }
        if bytes.len() == 4 && offset % 4 == 0 {
            let written = u32::from_be_bytes(bytes.try_into().expect("four-byte MMIO write"));
            if self.display_hle_profile_enabled.load(Ordering::Acquire) {
                match offset / 4 {
                    XSDK_LUT_AUTOFILL_REGISTER if written == 1 => {
                        // XSDK's display probe waits for AUTOFILL_DONE (bit 1).
                        // This is the bounded completion behavior of the explicit
                        // HLE profile, not evidence of a physical LUT operation.
                        registers[XSDK_LUT_AUTOFILL_REGISTER] = 2;
                    }
                    XSDK_CRTC_FLIP_CONTROL_REGISTER if written & 1 != 0 => {
                        // The display apply request is self-clearing once accepted.
                        // This does not advance the vblank counter or flip a frame.
                        registers[XSDK_CRTC_FLIP_CONTROL_REGISTER] = 0;
                    }
                    _ => {}
                }
            }
            if let Some(write) = scratch_writeback(|index| registers[index], offset / 4) {
                self.pending_scratch_writes
                    .lock()
                    .expect("GPU scratch writes poisoned")
                    .push(write);
            }
            self.record_display_mmio(address, written, true);
        }
        Ok(())
    }

    /// VdInitializeRingBuffer receives a *physical* byte address and an
    /// exponent. Real ring contents still require a GPU command processor.
    pub fn initialize_ring(
        &self,
        physical_base: u32,
        size_log2: u32,
    ) -> Result<(), GpuConfigError> {
        if !(12..=24).contains(&size_log2) {
            return Err(GpuConfigError::InvalidRingSize);
        }
        // Match Canary CommandProcessor::InitializeRingBuffer:
        // primary_buffer_size_ = 1 << (size_log2 + 3). The exponent is
        // in 8-byte units, not bytes. XSDK's log2=12 means 32 KiB.
        let size_bytes = 1_u32 << (size_log2 + 3);
        // CP_RB_BASE stores address bits [31:2]; alignment is 4 bytes,
        // not the full ring capacity. The physical aperture is 512 MiB.
        if physical_base & 3 != 0 {
            return Err(GpuConfigError::MisalignedRingBase);
        }
        if physical_base
            .checked_add(size_bytes)
            .is_none_or(|end| end > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE)
        {
            return Err(GpuConfigError::InvalidRingRange);
        }
        self.inner.lock().expect("guest GPU state poisoned").ring = Some(GpuRingConfig {
            physical_base,
            size_bytes,
            size_log2: size_log2 as u8,
        });
        let mut engine = self.command_engine.lock().expect("GPU processor poisoned");
        let history = std::mem::take(&mut engine.progress.indirect_commit_history);
        let shader_upload_history = std::mem::take(&mut engine.progress.shader_upload_history);
        let shader_uploads_total = engine.progress.shader_uploads_total;
        let shader_uploads_truncated = engine.progress.shader_uploads_truncated;
        let surface_less_draw_history =
            std::mem::take(&mut engine.progress.surface_less_draw_history);
        let surface_less_draw_history_truncated =
            engine.progress.surface_less_draw_history_truncated;
        let surface_less_draws = engine.progress.surface_less_draws;
        *engine = GpuCommandEngine::default();
        engine.progress.surface_less_draw_history = surface_less_draw_history;
        engine.progress.surface_less_draw_history_truncated = surface_less_draw_history_truncated;
        engine.progress.surface_less_draws = surface_less_draws;
        engine.progress.indirect_commit_history = history;
        engine.progress.shader_upload_history = shader_upload_history;
        engine.progress.shader_uploads_total = shader_uploads_total;
        engine.progress.shader_uploads_truncated = shader_uploads_truncated;
        Ok(())
    }

    /// Model read-pointer writeback registration, not packet execution.
    pub fn enable_read_pointer_writeback(
        &self,
        physical_address: u32,
        block_size_log2: u32,
    ) -> Result<(), GpuConfigError> {
        if physical_address & 3 != 0
            || physical_address
                .checked_add(4)
                .is_none_or(|end| end > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE)
        {
            return Err(GpuConfigError::InvalidWritebackAddress);
        }
        if !(1..=19).contains(&block_size_log2) {
            return Err(GpuConfigError::InvalidWritebackBlock);
        }
        self.inner
            .lock()
            .expect("guest GPU state poisoned")
            .writeback = Some(GpuWritebackConfig {
            physical_address,
            block_size_log2: block_size_log2 as u8,
            update_frequency_dwords: (1_u32 << block_size_log2) >> 2,
        });
        Ok(())
    }

    /// Whether the command processor is spinning on a WAIT_REG_MEM.
    /// Hardware polls such a wait continuously; the host does it from the scheduler.
    pub fn has_parked_wait(&self) -> bool {
        let engine = self.command_engine.lock().expect("GPU processor poisoned");
        matches!(
            engine.progress.stalled,
            Some(GpuCommandBlocker::WaitConditionNotMet { .. })
        )
    }

    /// Drains the CPU masks of the PM4_INTERRUPT packets the command processor has executed.
    pub fn take_pending_interrupts(&self) -> Vec<u32> {
        std::mem::take(
            &mut self
                .signals
                .interrupts
                .lock()
                .expect("GPU interrupts poisoned"),
        )
    }

    /// Moves the command processor to its own thread, which works on `memory` while guest
    /// threads run. Later calls do nothing.
    pub fn start_command_thread(
        &self,
        memory: crate::guest_arena::FlatMemory,
    ) -> std::io::Result<()> {
        if self.command_thread.get().is_none() {
            // The thread must not keep itself alive.
            let gpu = Self {
                command_thread: Arc::default(),
                ..self.clone()
            };
            let _ = self.command_thread.set(CommandThread::start(gpu, memory)?);
        }
        Ok(())
    }

    pub fn has_command_thread(&self) -> bool {
        self.command_thread.get().is_some()
    }

    /// Hands a new ring write pointer to the command thread; `false` if there is none.
    pub fn submit_to_command_thread(&self, write_index: u32) -> bool {
        let Some(thread) = self.command_thread.get() else {
            return false;
        };
        thread.lock().write_index = Some(write_index);
        thread.queue.1.notify_one();
        true
    }

    /// Whether the host has kept the command thread on the same batch for unusually long.
    pub fn command_thread_held_up(&self) -> bool {
        self.command_thread
            .get()
            .is_some_and(|thread| thread.batch.held_up())
    }

    /// Whether the command thread has work whose effects the guest may be waiting for.
    pub fn command_thread_busy(&self) -> bool {
        self.command_thread.get().is_some_and(|thread| {
            let queue = thread.lock();
            queue.busy || queue.write_index.is_some()
        }) || !self
            .signals
            .interrupts
            .lock()
            .expect("GPU interrupts poisoned")
            .is_empty()
    }

    pub fn set_interrupt_callback(&self, process_id: u32, callback: u32, argument: u32) {
        self.inner
            .lock()
            .expect("guest GPU state poisoned")
            .interrupt = (callback != 0).then_some(GpuInterruptCallback {
            process_id,
            callback,
            argument,
        });
    }

    pub fn clear_interrupt_callback_for_process(&self, process_id: u32) -> bool {
        let mut state = self.inner.lock().expect("guest GPU state poisoned");
        if state
            .interrupt
            .is_some_and(|callback| callback.process_id == process_id)
        {
            state.interrupt = None;
            true
        } else {
            false
        }
    }

    /// Register a host renderer. The backend must report completion only
    /// after it has finished all side effects of a draw, not when work is
    /// merely queued on the host GPU.
    pub fn set_draw_backend(&self, backend: Option<Arc<dyn GpuDrawBackend>>) {
        *self.draw_backend.lock().expect("GPU backend poisoned") = backend;
    }

    /// Execute only PM4 commands whose effects are known and completed.
    /// Unsupported packets leave the read pointer at the first unfinished
    /// operation, including draws rejected by the registered renderer.
    pub fn execute_known_pm4_prefix<R, W>(
        &self,
        write_index: u32,
        read_physical: R,
        write_physical: W,
    ) -> GpuCommandProgress
    where
        R: FnMut(u32) -> Option<u32>,
        W: FnMut(u32, u32) -> bool,
    {
        self.execute_known_pm4_prefix_inner(write_index, read_physical, write_physical, None)
    }

    fn execute_known_pm4_prefix_inner<R, W>(
        &self,
        write_index: u32,
        mut read_physical: R,
        mut write_physical: W,
        physical_context: Option<
            &std::cell::RefCell<&mut crate::physical_memory::GuestPhysicalMemory<'_>>,
        >,
    ) -> GpuCommandProgress
    where
        R: FnMut(u32) -> Option<u32>,
        W: FnMut(u32, u32) -> bool,
    {
        let snapshot = self.snapshot();
        let Some(ring) = snapshot.ring else {
            return self.command_progress();
        };
        let total_dwords = ring.size_bytes / 4;
        let backend = self
            .draw_backend
            .lock()
            .expect("GPU backend poisoned")
            .clone();
        let mut engine = self.command_engine.lock().expect("GPU processor poisoned");
        engine.progress.stalled = None;
        engine.progress.pending_draw = None;
        engine.pending_draw_diagnostic = None;
        // CPU writes to SCRATCH_REGn reach memory through the command processor.
        let scratch_writes = std::mem::take(
            &mut *self
                .pending_scratch_writes
                .lock()
                .expect("GPU scratch writes poisoned"),
        );
        for (physical, word) in scratch_writes {
            if physical > 0x1FFF_FFFF || !write_physical(physical, word) {
                engine.progress.stalled = Some(GpuCommandBlocker::InvalidPhysicalAddress(physical));
                return engine.progress.clone();
            }
        }
        engine.progress.indirect_context_available = None;
        engine.progress.indirect_base = None;
        engine.progress.indirect_dwords = None;
        engine.progress.indirect_position = None;
        engine.progress.indirect_header = None;
        engine.progress.indirect_words.clear();
        if write_index >= total_dwords {
            engine.progress.stalled = Some(GpuCommandBlocker::InvalidWritePointer(write_index));
            return engine.progress.clone();
        }
        // One submission may traverse at most one ring, including wraparound.
        let mut budget = total_dwords;
        while engine.progress.read_index != write_index && budget > 0 {
            let index = engine.progress.read_index;
            let physical = ring.physical_base.checked_add(index * 4);
            let Some(physical) = physical else {
                engine.progress.stalled = Some(GpuCommandBlocker::InvalidPhysicalAddress(index));
                break;
            };
            let Some(header) = read_physical(physical) else {
                engine.progress.stalled = Some(GpuCommandBlocker::InvalidPhysicalAddress(physical));
                break;
            };
            let packet = GpuPm4Packet::from_header(header, index as usize);
            let total_packet_dwords = packet.payload_dwords as u32 + 1;
            let available = if write_index >= index {
                write_index - index
            } else {
                total_dwords - index + write_index
            };
            if total_packet_dwords > available || total_packet_dwords > budget {
                engine.progress.stalled = Some(GpuCommandBlocker::IncompletePacket {
                    read_index: index,
                    header,
                });
                break;
            }
            let mut arguments = Vec::with_capacity(packet.payload_dwords);
            let mut read_failed = None;
            for offset in 1..total_packet_dwords {
                // PM4 payloads may cross the ring boundary. Never read
                // beyond the configured physical ring or outside the WPTR.
                let ring_offset = (index + offset) % total_dwords;
                let at = ring.physical_base.checked_add(ring_offset * 4);
                let value = at.and_then(&mut read_physical);
                match (at, value) {
                    (Some(_), Some(word)) => arguments.push(word),
                    (Some(at), None) => {
                        read_failed = Some(at);
                        break;
                    }
                    (None, _) => {
                        read_failed = Some(index + offset);
                        break;
                    }
                }
            }
            if let Some(at) = read_failed {
                engine.progress.stalled = Some(GpuCommandBlocker::InvalidPhysicalAddress(at));
                break;
            }
            // The physical draw transaction owns RPTR writeback when present.
            // The generic per-packet path must not write it a second time.
            let mut draw_committed_rptr = false;
            // Only publish an upload to the M2 inventory after the normal
            // per-packet RPTR writeback has succeeded.
            let mut uploaded_shader = None;
            let mut surface_less_evidence = None;
            let mut observed_swap_request = None;
            let kind = match packet.kind {
                // The arms below know the packets D3D puts in the ring itself. The others run as
                // an indirect list of one packet, whose decoder knows them all.
                GpuPm4PacketKind::Command { opcode, predicated }
                    if physical_context.is_some()
                        && (predicated
                            || !matches!(
                                opcode,
                                0x10 | 0x21
                                    | 0x22
                                    | 0x27
                                    | 0x2B
                                    | 0x36
                                    | 0x3B
                                    | 0x3C
                                    | 0x3F
                                    | 0x46
                                    | 0x48
                                    | 0x54
                                    | 0x58
                                    | 0x5B
                                    | 0x64
                            )) =>
                {
                    arguments = vec![physical, total_packet_dwords];
                    GpuPm4PacketKind::Command {
                        opcode: 0x3F,
                        predicated: false,
                    }
                }
                kind => kind,
            };
            match kind {
                GpuPm4PacketKind::Nop => {}
                GpuPm4PacketKind::RegisterWrite {
                    base_index,
                    repeated,
                } => {
                    let base_index = base_index as usize;
                    let register_count = XENON_GPU_REGISTER_COUNT;
                    if base_index >= register_count
                        || (!repeated && base_index + arguments.len() > register_count)
                    {
                        engine.progress.stalled =
                            Some(GpuCommandBlocker::InvalidRegister(base_index as u32));
                        break;
                    }
                    let mut registers = self.registers.lock().expect("GPU registers poisoned");
                    if registers.is_empty() {
                        registers.resize(register_count, 0);
                    }
                    let mut scratch_writes = Vec::new();
                    for (i, value) in arguments.iter().copied().enumerate() {
                        let target = base_index + if repeated { 0 } else { i };
                        registers[target] = value;
                        if let Some(write) = scratch_writeback(|index| registers[index], target) {
                            scratch_writes.push(write);
                        }
                    }
                    drop(registers);
                    for (physical, word) in scratch_writes {
                        if physical > 0x1FFF_FFFF || !write_physical(physical, word) {
                            engine.progress.stalled =
                                Some(GpuCommandBlocker::InvalidPhysicalAddress(physical));
                            break;
                        }
                    }
                    if engine.progress.stalled.is_some() {
                        break;
                    }
                }
                GpuPm4PacketKind::TwoRegisters {
                    first_index,
                    second_index,
                } => {
                    let mut registers = self.registers.lock().expect("GPU registers poisoned");
                    if registers.is_empty() {
                        registers.resize(XENON_GPU_REGISTER_COUNT, 0);
                    }
                    registers[first_index as usize] = arguments[0];
                    registers[second_index as usize] = arguments[1];
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x48,
                    predicated: false,
                } => {
                    // Match Canary's ME_INIT: store its exact micro-engine
                    // initialization words, without pretending to draw.
                    engine.micro_engine_data = arguments;
                    engine.progress.micro_engine_words = engine.micro_engine_data.len();
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x21,
                    predicated: false,
                } if arguments.len() == 3 => {
                    // Canary REG_RMW: bits 31/30 select AND/OR operands
                    // from GPU registers rather than immediate constants.
                    let rmw_info = arguments[0];
                    let and_mask = arguments[1];
                    let or_mask = arguments[2];
                    let destination = (rmw_info & 0x1FFF) as usize;
                    let mut registers = self.registers.lock().expect("GPU registers poisoned");
                    if registers.is_empty() {
                        registers.resize(XENON_GPU_REGISTER_COUNT, 0);
                    }
                    let lhs = if rmw_info & 0x8000_0000 != 0 {
                        registers[(and_mask & 0x1FFF) as usize]
                    } else {
                        and_mask
                    };
                    let rhs = if rmw_info & 0x4000_0000 != 0 {
                        registers[(or_mask & 0x1FFF) as usize]
                    } else {
                        or_mask
                    };
                    registers[destination] = (registers[destination] & lhs) | rhs;
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x27,
                    predicated: false,
                } if arguments.len() == 2 => {
                    // Pointer-based IM_LOAD reads shader microcode from guest
                    // physical memory; its address low bits encode the stage.
                    let address_type = arguments[0];
                    let shader_type = address_type & 3;
                    let address = address_type & !3;
                    let start = arguments[1] >> 16;
                    let size = arguments[1] & 0xFFFF;
                    let stage = match shader_type {
                        0 => Some(GpuShaderStage::Vertex),
                        1 => Some(GpuShaderStage::Pixel),
                        _ => None,
                    };
                    let byte_count = size.saturating_mul(4);
                    if start != 0
                        || size == 0
                        || stage.is_none()
                        || address.checked_add(byte_count).is_none_or(|end| {
                            end > crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE
                        })
                    {
                        engine.progress.stalled = Some(GpuCommandBlocker::InvalidShaderPayload {
                            read_index: index,
                            header,
                        });
                        break;
                    }
                    let mut code = Vec::with_capacity(size as usize);
                    let mut failed = None;
                    for dword in 0..size {
                        let physical = address + dword * 4;
                        match read_physical(physical) {
                            Some(value) => code.push(value),
                            None => {
                                failed = Some(physical);
                                break;
                            }
                        }
                    }
                    if let Some(physical) = failed {
                        engine.progress.stalled =
                            Some(GpuCommandBlocker::InvalidPhysicalAddress(physical));
                        break;
                    }
                    let stage = stage.expect("validated IM_LOAD shader stage");
                    match stage {
                        GpuShaderStage::Vertex => {
                            engine.active_vertex_shader = code.clone().into();
                            engine.progress.vertex_shader_dwords = code.len();
                        }
                        GpuShaderStage::Pixel => {
                            engine.active_pixel_shader = code.clone().into();
                            engine.progress.pixel_shader_dwords = code.len();
                        }
                    }
                    dump_shader_if_requested(stage, &code);
                    uploaded_shader = Some(GpuShaderUpload {
                        stage,
                        ring_physical_base: ring.physical_base,
                        read_index: index,
                        microcode: code,
                    });
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x2B,
                    predicated: false,
                } if arguments.len() >= 2 => {
                    // Match Canary's IM_LOAD_IMMEDIATE: the first payload
                    // dword selects vertex (0) or pixel (1), the second
                    // contains start in its high half and instruction count
                    // in its low half. Retain raw microcode; the shader
                    // translator and rasterizer are separate future stages.
                    let shader_type = arguments[0];
                    let start = arguments[1] >> 16;
                    let size = (arguments[1] & 0xFFFF) as usize;
                    if start != 0 || size == 0 || size != arguments.len() - 2 || shader_type > 1 {
                        engine.progress.stalled = Some(GpuCommandBlocker::InvalidShaderPayload {
                            read_index: index,
                            header,
                        });
                        break;
                    }
                    let code = arguments[2..].to_vec();
                    let stage = if shader_type == 0 {
                        engine.active_vertex_shader = code.clone().into();
                        engine.progress.vertex_shader_dwords = size;
                        GpuShaderStage::Vertex
                    } else {
                        engine.active_pixel_shader = code.clone().into();
                        engine.progress.pixel_shader_dwords = size;
                        GpuShaderStage::Pixel
                    };
                    dump_shader_if_requested(stage, &code);
                    uploaded_shader = Some(GpuShaderUpload {
                        stage,
                        ring_physical_base: ring.physical_base,
                        read_index: index,
                        microcode: code,
                    });
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x3B,
                    predicated: false,
                } if arguments.len() == 1 => {
                    // Canary's INVALIDATE_STATE currently consumes a
                    // selective state-invalidation mask without backend
                    // side effects. Preserve the mask for the later renderer.
                    engine.progress.last_invalidation_mask = Some(arguments[0]);
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x10,
                    predicated: false,
                } => {
                    // Type-3 NOP explicitly has no effects.
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x3C,
                    predicated: false,
                } if arguments.len() == 5 => {
                    // WAIT_REG_MEM is asynchronous in hardware. Never spin
                    // the CPU or skip a failed condition: leave RPTR at the
                    // wait packet until the next GPU scheduling opportunity.
                    let wait_info = arguments[0];
                    let location = arguments[1];
                    let reference = arguments[2];
                    let mask = arguments[3];
                    let value = if wait_info & 0x10 != 0 {
                        // Canary translates with TranslatePhysical, which keeps the low 29 bits.
                        let physical = location & !3 & 0x1FFF_FFFF;
                        if physical > 0x1FFF_FFFF {
                            engine.progress.stalled =
                                Some(GpuCommandBlocker::InvalidPhysicalAddress(physical));
                            break;
                        }
                        match read_physical(physical) {
                            Some(guest_word) => {
                                // CPU memory accesses are big-endian,
                                // while Canary's GPU reads host words and
                                // then applies the Xenos endian mode.
                                xenos_gpu_swap32(guest_word.swap_bytes(), location & 3)
                            }
                            None => {
                                engine.progress.stalled =
                                    Some(GpuCommandBlocker::InvalidPhysicalAddress(physical));
                                break;
                            }
                        }
                    } else {
                        let register_index = location as usize;
                        if register_index >= XENON_GPU_REGISTER_COUNT {
                            engine.progress.stalled =
                                Some(GpuCommandBlocker::InvalidRegister(location));
                            break;
                        }
                        // Canary calls MakeCoherent on reads of COHER_STATUS_HOST.
                        // When bit 31 is clear, MakeCoherent immediately
                        // returns without touching any resource cache. The
                        // XSDK wait at RPTR 826 observes 0x01000000 and
                        // masks only bit 31; evaluating it is side-effect
                        // free. When bit 31 is set, cache invalidation is
                        // required and cannot be faked.
                        let observed = self
                            .registers
                            .lock()
                            .expect("GPU registers poisoned")
                            .get(register_index)
                            .copied()
                            .unwrap_or(0);
                        if register_index == 0x0A31 && observed & 0x8000_0000 != 0 {
                            // Reading COHER_STATUS_HOST invokes the Xenos
                            // MakeCoherent side effect. Only retire this wait
                            // after the active renderer has established a
                            // device-memory dependency and completed prior
                            // queue work. Never clear the guest bit on failure.
                            let coherent = match backend.as_ref() {
                                Some(backend) => match backend.make_coherent() {
                                    Ok(()) => true,
                                    Err(error) => {
                                        eprintln!("gpu: MakeCoherent failed: {error:?}");
                                        false
                                    }
                                },
                                None => {
                                    eprintln!("gpu: MakeCoherent without a draw backend");
                                    false
                                }
                            };
                            if !coherent {
                                engine.progress.stalled =
                                    Some(GpuCommandBlocker::UnsupportedPacket {
                                        read_index: index,
                                        header,
                                    });
                                break;
                            }
                            let mut registers =
                                self.registers.lock().expect("GPU registers poisoned");
                            let status = registers
                                .get_mut(register_index)
                                .expect("validated COHER_STATUS_HOST register index");
                            *status &= !0x8000_0000;
                            *status
                        } else {
                            observed
                        }
                    };
                    if !gpu_wait_condition(value & mask, reference, wait_info) {
                        engine.progress.stalled = Some(GpuCommandBlocker::WaitConditionNotMet {
                            read_index: index,
                            header,
                        });
                        break;
                    }
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x3F,
                    predicated: false,
                } if arguments.len() == 2 && arguments[1] & !0x000F_FFFF == 0 => {
                    engine.progress.indirect_context_available = Some(physical_context.is_some());
                    engine.progress.indirect_base = Some(arguments[0]);
                    engine.progress.indirect_dwords = Some(arguments[1]);
                    let Some(context) = physical_context else {
                        engine.progress.stalled = Some(GpuCommandBlocker::UnsupportedPacket {
                            read_index: index,
                            header,
                        });
                        break;
                    };

                    let mut resume =
                        engine
                            .indirect_resume
                            .take()
                            .unwrap_or_else(|| IndirectResume {
                                root_base: arguments[0],
                                root_dwords: arguments[1],
                                base: arguments[0],
                                dwords: arguments[1],
                                cursor: 0,
                                stack: Vec::new(),
                                parent_next_rptr: (index + total_packet_dwords) % total_dwords,
                                pending_draw: None,
                                draw_state: IndirectDrawState::NotSubmitted,
                                event_words: Vec::new(),
                                last_event: None,
                                last_invalidation_mask: None,
                                swap_requests: Vec::new(),
                            });
                    if resume.root_base != arguments[0] || resume.root_dwords != arguments[1] {
                        eprintln!(
                            "gpu: indirect buffer 0x{:08X}/{} arrived while 0x{:08X}/{} is unfinished (cursor {})",
                            arguments[0],
                            arguments[1],
                            resume.root_base,
                            resume.root_dwords,
                            resume.cursor
                        );
                        engine.indirect_resume = Some(resume);
                        engine.progress.stalled = Some(GpuCommandBlocker::UnsupportedPacket {
                            read_index: index,
                            header,
                        });
                        break;
                    }

                    let mut indirect_blocker = None;
                    loop {
                        if let Some(diagnostic) = resume.pending_draw.clone() {
                            let renderer = backend.as_ref();
                            let Some(renderer) = renderer else {
                                engine.progress.pending_draw = Some(diagnostic.draw);
                                engine.pending_draw_diagnostic = Some(diagnostic);
                                indirect_blocker =
                                    Some(GpuCommandBlocker::DrawBackendUnavailable {
                                        read_index: index,
                                        header,
                                    });
                                break;
                            };

                            match resume.draw_state {
                                IndirectDrawState::Submitted { submission_id } => {
                                    match renderer.poll_draw_submission(submission_id) {
                                        GpuDrawCompletionStatus::Pending => {
                                            engine.progress.pending_draw = Some(diagnostic.draw);
                                            engine.pending_draw_diagnostic = Some(diagnostic);
                                            indirect_blocker =
                                                Some(GpuCommandBlocker::DrawSubmissionPending {
                                                    read_index: index,
                                                    header,
                                                    submission_id,
                                                });
                                            break;
                                        }
                                        GpuDrawCompletionStatus::Completed => {
                                            resume.pending_draw = None;
                                            resume.draw_state = IndirectDrawState::NotSubmitted;
                                            engine.progress.packets_executed += 1;
                                            engine.progress.pending_draw = None;
                                            engine.pending_draw_diagnostic = None;
                                            continue;
                                        }
                                        GpuDrawCompletionStatus::Rejected(error) => {
                                            resume.draw_state = IndirectDrawState::Rejected(error);
                                            indirect_blocker =
                                                Some(GpuCommandBlocker::DrawBackendRejected {
                                                    read_index: index,
                                                    header,
                                                    error,
                                                });
                                            break;
                                        }
                                        GpuDrawCompletionStatus::Indeterminate => {
                                            resume.draw_state = IndirectDrawState::Indeterminate;
                                            indirect_blocker =
                                                Some(GpuCommandBlocker::DrawIndeterminate {
                                                    read_index: index,
                                                    header,
                                                });
                                            break;
                                        }
                                    }
                                }
                                IndirectDrawState::Indeterminate => {
                                    engine.progress.pending_draw = Some(diagnostic.draw);
                                    engine.pending_draw_diagnostic = Some(diagnostic);
                                    indirect_blocker = Some(GpuCommandBlocker::DrawIndeterminate {
                                        read_index: index,
                                        header,
                                    });
                                    break;
                                }
                                IndirectDrawState::NotSubmitted
                                | IndirectDrawState::Rejected(_) => {
                                    let indices = if renderer.reads_indices() {
                                        Ok(Vec::new())
                                    } else {
                                        resolve_gpu_draw_indices_from(
                                            &diagnostic.draw,
                                            &context.borrow(),
                                            &mut engine.index_bytes,
                                        )
                                    };
                                    let indices = match indices {
                                        Ok(indices) => indices,
                                        Err(error) => {
                                            engine.progress.pending_draw = Some(diagnostic.draw);
                                            engine.pending_draw_diagnostic = Some(diagnostic);
                                            indirect_blocker =
                                                Some(GpuCommandBlocker::InvalidDrawIndices {
                                                    read_index: index,
                                                    header,
                                                    error,
                                                });
                                            break;
                                        }
                                    };
                                    match renderer.execute_indirect_draw(
                                        &diagnostic.draw,
                                        &diagnostic.vertex_microcode,
                                        &diagnostic.pixel_microcode,
                                        &indices,
                                        &diagnostic.registers,
                                        &mut context.borrow_mut(),
                                        &snapshot,
                                        GpuIndirectBufferSource {
                                            base: resume.base,
                                            dwords: resume.dwords,
                                        },
                                    ) {
                                        GpuDrawSubmissionOutcome::Completed => {
                                            resume.pending_draw = None;
                                            resume.draw_state = IndirectDrawState::NotSubmitted;
                                            engine.progress.packets_executed += 1;
                                            engine.progress.pending_draw = None;
                                            engine.pending_draw_diagnostic = None;
                                            continue;
                                        }
                                        GpuDrawSubmissionOutcome::Submitted { submission_id } => {
                                            resume.draw_state =
                                                IndirectDrawState::Submitted { submission_id };
                                            engine.progress.pending_draw = Some(diagnostic.draw);
                                            engine.pending_draw_diagnostic = Some(diagnostic);
                                            indirect_blocker =
                                                Some(GpuCommandBlocker::DrawSubmissionPending {
                                                    read_index: index,
                                                    header,
                                                    submission_id,
                                                });
                                            break;
                                        }
                                        GpuDrawSubmissionOutcome::Rejected(error) => {
                                            resume.draw_state = IndirectDrawState::Rejected(error);
                                            engine.progress.pending_draw = Some(diagnostic.draw);
                                            engine.pending_draw_diagnostic = Some(diagnostic);
                                            indirect_blocker =
                                                Some(GpuCommandBlocker::DrawBackendRejected {
                                                    read_index: index,
                                                    header,
                                                    error,
                                                });
                                            break;
                                        }
                                        GpuDrawSubmissionOutcome::Indeterminate => {
                                            resume.draw_state = IndirectDrawState::Indeterminate;
                                            engine.progress.pending_draw = Some(diagnostic.draw);
                                            engine.pending_draw_diagnostic = Some(diagnostic);
                                            indirect_blocker =
                                                Some(GpuCommandBlocker::DrawIndeterminate {
                                                    read_index: index,
                                                    header,
                                                });
                                            break;
                                        }
                                    }
                                }
                            }
                        }

                        if resume.cursor == resume.dwords {
                            if let Some((base, dwords, cursor)) = resume.stack.pop() {
                                // A nested buffer finished: carry on with its parent.
                                resume.base = base;
                                resume.dwords = dwords;
                                resume.cursor = cursor;
                                continue;
                            }
                            let mut final_writes = Vec::new();
                            if let Some(writeback) = snapshot.writeback {
                                final_writes
                                    .push((writeback.physical_address, resume.parent_next_rptr));
                            }
                            if !final_writes.is_empty()
                                && context
                                    .borrow_mut()
                                    .write_u32_be_batch_atomic(&final_writes)
                                    .is_err()
                            {
                                indirect_blocker = Some(GpuCommandBlocker::InvalidPhysicalAddress(
                                    snapshot
                                        .writeback
                                        .expect("writeback present")
                                        .physical_address,
                                ));
                                break;
                            }

                            let completed_indirect = GpuIndirectCommit {
                                base: resume.root_base,
                                dwords: resume.root_dwords,
                                parent_rptr: resume.parent_next_rptr,
                                event_words: std::mem::take(&mut resume.event_words),
                            };
                            engine.progress.last_indirect_commit = Some(completed_indirect.clone());
                            if engine.progress.indirect_commit_history.len() < 32 {
                                engine
                                    .progress
                                    .indirect_commit_history
                                    .push(completed_indirect);
                            }
                            if let Some(event) = resume.last_event {
                                engine.progress.last_event_initiator = Some(event);
                            }
                            if let Some(mask) = resume.last_invalidation_mask {
                                engine.progress.last_invalidation_mask = Some(mask);
                            }
                            for (frontbuffer, width, height, texture_fetch) in
                                std::mem::take(&mut resume.swap_requests)
                            {
                                let request = GpuSwapRequest {
                                    ring_physical_base: ring.physical_base,
                                    // The parent INDIRECT_BUFFER packet is the
                                    // ring command whose retirement contains this swap.
                                    read_index: index,
                                    frontbuffer_physical_address: frontbuffer,
                                    width,
                                    height,
                                    texture_fetch,
                                };
                                engine.progress.observed_swap_requests_total += 1;
                                self.signals.swaps.store(
                                    engine.progress.observed_swap_requests_total,
                                    Ordering::Release,
                                );
                                engine.progress.last_swap_request = Some(request);
                                if engine.progress.swap_request_history.len() < 64 {
                                    engine.progress.swap_request_history.push(request);
                                } else {
                                    engine.progress.swap_request_history_truncated = true;
                                }
                                // The parent INDIRECT_BUFFER RPTR was committed
                                // atomically above. Dispatch the nested XE_SWAP
                                // now, using the same fail-closed presentation
                                // contract as a swap found directly in the ring.
                                if let Some(renderer) = backend.as_ref() {
                                    match renderer
                                        .present_swap_request(&request, &mut read_physical)
                                    {
                                        Ok(true) => {
                                            engine.progress.presented_swap_requests_total += 1;
                                            engine.progress.last_presented_swap_request =
                                                Some(request);
                                            engine.progress.last_swap_presentation_error = None;
                                        }
                                        Ok(false) => {}
                                        Err(error) => {
                                            engine.progress.swap_presentation_failures_total += 1;
                                            engine.progress.last_swap_presentation_error =
                                                Some(error);
                                        }
                                    }
                                }
                            }
                            draw_committed_rptr = snapshot.writeback.is_some();
                            break;
                        }

                        let register_snapshot = self
                            .registers
                            .lock()
                            .expect("GPU registers poisoned")
                            .clone();
                        // A packet of the ring itself may continue at the ring's start.
                        let ring_end = ring.physical_base + ring.size_bytes;
                        let in_ring = (ring.physical_base..ring_end).contains(&resume.base);
                        let mut read_list = MemoryListReader {
                            memory: context,
                            ring: in_ring.then_some((ring_end, ring.size_bytes)),
                        };
                        let room = std::mem::take(&mut engine.segment_room);
                        let mut prepared = match prepare_indirect_list_with_bins(
                            resume.base,
                            resume.dwords,
                            resume.cursor,
                            &mut read_list,
                            &register_snapshot,
                            &engine.active_vertex_shader,
                            &engine.active_pixel_shader,
                            engine.bin_words,
                            room,
                        ) {
                            Ok(prepared) => prepared,
                            Err(IndirectDecodeFailure::Physical(address)) => {
                                if address >= resume.base {
                                    engine.progress.indirect_position =
                                        Some((resume.base, (address - resume.base) / 4));
                                }
                                indirect_blocker =
                                    Some(GpuCommandBlocker::InvalidPhysicalAddress(address));
                                break;
                            }
                            Err(IndirectDecodeFailure::Unsupported {
                                offset_dwords,
                                header: nested_header,
                                words,
                            }) => {
                                engine.progress.indirect_words = words;
                                engine.progress.indirect_position =
                                    Some((resume.base, offset_dwords.unwrap_or(resume.cursor)));
                                engine.progress.indirect_header = nested_header;
                                indirect_blocker = Some(GpuCommandBlocker::UnsupportedPacket {
                                    read_index: index,
                                    header,
                                });
                                break;
                            }
                        };

                        // Or the writes below would have to copy the registers.
                        drop(register_snapshot);

                        if prepared.requires_coherence
                            && !backend
                                .as_ref()
                                .is_some_and(|renderer| renderer.make_coherent().is_ok())
                        {
                            indirect_blocker = Some(GpuCommandBlocker::UnsupportedPacket {
                                read_index: index,
                                header,
                            });
                            break;
                        }

                        let counter = self.vblank_counter.load(Ordering::Acquire) as u32;
                        for (slot, endian) in std::mem::take(&mut prepared.counter_writes) {
                            prepared.physical[slot].1 =
                                event_word_for_guest_memory(counter, endian);
                        }
                        for slot in std::mem::take(&mut prepared.sample_reports) {
                            for (target, value) in prepared.physical[slot..slot + 8]
                                .iter_mut()
                                .zip(engine.next_sample_report())
                            {
                                target.1 = value;
                            }
                        }
                        if !prepared.physical.is_empty()
                            && context
                                .borrow_mut()
                                .write_u32_be_batch_atomic(&prepared.physical)
                                .is_err()
                        {
                            indirect_blocker = Some(GpuCommandBlocker::UnsupportedPacket {
                                read_index: index,
                                header,
                            });
                            break;
                        }

                        {
                            let mut registers =
                                self.registers.lock().expect("GPU registers poisoned");
                            if registers.is_empty() {
                                registers.resize(XENON_GPU_REGISTER_COUNT, 0);
                            }
                            if !prepared.registers.is_empty() {
                                prepared.registers.apply(&mut registers);
                            }
                            if let Some(draw) = &mut prepared.pending_draw {
                                draw.registers = registers.clone();
                            }
                        }

                        engine.segment_room = (
                            std::mem::take(&mut prepared.words),
                            std::mem::take(&mut prepared.registers),
                        );
                        for (stage, microcode) in prepared.shaders.drain(..) {
                            match stage {
                                GpuShaderStage::Vertex => {
                                    engine.active_vertex_shader = microcode.clone();
                                    engine.progress.vertex_shader_dwords = microcode.len();
                                }
                                GpuShaderStage::Pixel => {
                                    engine.active_pixel_shader = microcode.clone();
                                    engine.progress.pixel_shader_dwords = microcode.len();
                                }
                            }
                            dump_shader_if_requested(stage, &microcode);
                            engine.progress.shader_uploads_total += 1;
                            if engine.progress.shader_upload_history.len() < 64 {
                                let upload = GpuShaderUpload {
                                    stage,
                                    ring_physical_base: ring.physical_base,
                                    read_index: index,
                                    microcode: microcode.to_vec(),
                                };
                                engine.progress.shader_upload_history.push(upload);
                            } else {
                                engine.progress.shader_uploads_truncated = true;
                            }
                        }

                        for (word, value) in prepared.bin_writes.drain(..) {
                            engine.bin_words[word as usize] = Some(value);
                        }
                        self.signals.interrupt(prepared.interrupts.drain(..));
                        resume.event_words.extend(prepared.physical.iter().copied());
                        resume.last_event = prepared.last_event.or(resume.last_event);
                        resume.last_invalidation_mask = prepared
                            .last_invalidation_mask
                            .or(resume.last_invalidation_mask);
                        resume.swap_requests.extend(prepared.swap_requests);
                        engine.progress.packets_executed +=
                            prepared.packets - u64::from(prepared.pending_draw.is_some());
                        engine.progress.event_writes += prepared.physical.len() as u64;
                        resume.cursor = prepared.next_offset;
                        if let Some(diagnostic) = prepared.pending_draw.take() {
                            resume.pending_draw = Some(diagnostic);
                            resume.draw_state = IndirectDrawState::NotSubmitted;
                        }
                        if let Some((nested_base, nested_dwords)) = prepared.nested.take() {
                            if resume.stack.len() >= 8 || nested_dwords == 0 {
                                indirect_blocker = Some(GpuCommandBlocker::UnsupportedPacket {
                                    read_index: index,
                                    header,
                                });
                                break;
                            }
                            resume
                                .stack
                                .push((resume.base, resume.dwords, resume.cursor));
                            resume.base = nested_base;
                            resume.dwords = nested_dwords;
                            resume.cursor = 0;
                            continue;
                        }
                        if let Some((offset_dwords, nested_header, words)) = prepared.wait.take() {
                            engine.progress.indirect_words = words;
                            engine.progress.indirect_position = Some((resume.base, offset_dwords));
                            engine.progress.indirect_header = Some(nested_header);
                            indirect_blocker = Some(GpuCommandBlocker::WaitConditionNotMet {
                                read_index: index,
                                header,
                            });
                            break;
                        }
                        if resume.cursor == 0 && resume.dwords != 0 {
                            indirect_blocker = Some(GpuCommandBlocker::UnsupportedPacket {
                                read_index: index,
                                header,
                            });
                            break;
                        }
                    }

                    if let Some(blocker) = indirect_blocker {
                        if let Some(diagnostic) = resume.pending_draw.clone() {
                            engine.progress.pending_draw = Some(diagnostic.draw);
                            engine.pending_draw_diagnostic = Some(diagnostic);
                        }
                        if resume.cursor != 0
                            || !resume.stack.is_empty()
                            || resume.pending_draw.is_some()
                            || !resume.event_words.is_empty()
                        {
                            engine.indirect_resume = Some(resume);
                        }
                        engine.progress.stalled = Some(blocker);
                        break;
                    }
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x64,
                    predicated: false,
                } if arguments.len() >= 4 => {
                    // Xenia's VdSwap emits XE_SWAP with the exact "SWAP"
                    // signature followed by physical frontbuffer, width and
                    // height. Canary consumes the first four payload words;
                    // any remaining words are reserved padding.
                    let frontbuffer = arguments[1];
                    let width = arguments[2];
                    let height = arguments[3];
                    if arguments[0] != 0x5357_4150
                        || frontbuffer >= crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE
                        || width == 0
                        || height == 0
                    {
                        engine.progress.stalled = Some(GpuCommandBlocker::InvalidSwapPacket {
                            read_index: index,
                            header,
                        });
                        break;
                    }
                    let texture_fetch = capture_swap_texture_fetch(
                        &self.registers.lock().expect("GPU registers poisoned"),
                    );
                    observed_swap_request = Some(GpuSwapRequest {
                        ring_physical_base: ring.physical_base,
                        read_index: index,
                        frontbuffer_physical_address: frontbuffer,
                        width,
                        height,
                        texture_fetch,
                    });
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x54,
                    predicated: false,
                } if arguments.len() == 1 => {
                    self.signals.interrupt([arguments[0]]);
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x46,
                    predicated: false,
                } if arguments.len() == 1 => {
                    engine.progress.last_event_initiator = Some((arguments[0] & 0x3F) as u8);
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x5B,
                    predicated: false,
                } if arguments.len() == 1 => {
                    let physical = self.registers.lock().expect("GPU registers poisoned")
                        [RB_SAMPLE_COUNT_ADDR]
                        & !3
                        & 0x1FFF_FFFF;
                    let report = engine.next_sample_report();
                    if physical != 0
                        && !report
                            .into_iter()
                            .zip((physical..).step_by(4))
                            .all(|(value, address)| write_physical(address, value))
                    {
                        engine.progress.stalled =
                            Some(GpuCommandBlocker::InvalidPhysicalAddress(physical));
                        break;
                    }
                    engine.progress.last_event_initiator = Some((arguments[0] & 0x3F) as u8);
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x58,
                    predicated: false,
                } if arguments.len() == 3 => {
                    // Canary EVENT_WRITE_SHD writes a physical word after
                    // earlier GPU work has completed: the payload, or with
                    // initiator bit 31 the vblank counter. The payload address's
                    // low two bits are Xenos endianness flags, not part of the
                    // physical offset.
                    let physical = arguments[1] & !3 & 0x1FFF_FFFF;
                    let value = if arguments[0] & 0x8000_0000 != 0 {
                        self.vblank_counter.load(Ordering::Acquire) as u32
                    } else {
                        arguments[2]
                    };
                    if physical > 0x1FFF_FFFF
                        || !write_physical(
                            physical,
                            event_word_for_guest_memory(value, arguments[1] & 3),
                        )
                    {
                        engine.progress.stalled =
                            Some(GpuCommandBlocker::InvalidPhysicalAddress(physical));
                        break;
                    }
                    engine.progress.last_event_initiator = Some((arguments[0] & 0x3F) as u8);
                    engine.progress.event_writes += 1;
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x22 | 0x36,
                    predicated: false,
                } => {
                    // Decoding alone never retires a draw. Only a renderer
                    // reporting completed work may advance past this packet.
                    match decode_gpu_draw_packet(((header >> 8) & 0x7F) as u8, &arguments) {
                        Ok(draw) => {
                            engine.progress.pending_draw = Some(draw);
                            let surface_less = {
                                let registers =
                                    self.registers.lock().expect("GPU registers poisoned");
                                is_surface_less_guest_point(&draw, &registers)
                            };
                            if surface_less {
                                // No raster target exists in authenticated guest state.
                                // The standard PM4 completion writes RPTR, never
                                // Vulkan or a fabricated color/EDRAM generation.
                                engine.progress.pending_draw = None;
                                let regs = self.registers.lock().expect("GPU registers poisoned");
                                surface_less_evidence = Some(GpuSurfaceLessDrawEvidence {
                                    ring_physical_base: ring.physical_base,
                                    read_index: index,
                                    raw_initiator: draw.raw_initiator,
                                    mode: regs[0x2208],
                                    surface_info: regs[0x2000],
                                    color_info: regs[0x2001],
                                });
                            } else if let Some(renderer) = backend.as_ref() {
                                let register_values = self
                                    .registers
                                    .lock()
                                    .expect("GPU registers poisoned")
                                    .clone();
                                let indices =
                                    match resolve_gpu_draw_indices(&draw, &mut read_physical) {
                                        Ok(indices) => indices,
                                        Err(error) => {
                                            engine.progress.stalled =
                                                Some(GpuCommandBlocker::InvalidDrawIndices {
                                                    read_index: index,
                                                    header,
                                                    error,
                                                });
                                            break;
                                        }
                                    };
                                let result = if let Some(context) = physical_context {
                                    // Ring setup and RPTR writeback can be completed by
                                    // guest HLE while this batch is already being drained.
                                    // Refresh at the draw boundary instead of relying on
                                    // the batch-start snapshot.
                                    let draw_snapshot = self.snapshot();
                                    if draw_snapshot.ring != Some(ring) {
                                        engine.progress.stalled = Some(
                                            GpuCommandBlocker::InvalidWritePointer(write_index),
                                        );
                                        break;
                                    }
                                    if draw_snapshot.writeback.is_some() {
                                        // Atomic RPTR+color commit happens inside
                                        // this backend transaction, never after Ok.
                                        draw_committed_rptr = true;
                                        renderer.execute_draw_with_physical_memory_and_rptr(
                                            &draw,
                                            &engine.active_vertex_shader,
                                            &engine.active_pixel_shader,
                                            &indices,
                                            &register_values,
                                            &mut context.borrow_mut(),
                                            &draw_snapshot,
                                            (index + total_packet_dwords) % total_dwords,
                                        )
                                    } else {
                                        renderer.execute_draw_with_physical_memory(
                                            &draw,
                                            &engine.active_vertex_shader,
                                            &engine.active_pixel_shader,
                                            &indices,
                                            &register_values,
                                            &mut context.borrow_mut(),
                                            &draw_snapshot,
                                        )
                                    }
                                } else {
                                    renderer.execute_draw_with_guest_memory(
                                        &draw,
                                        &engine.active_vertex_shader,
                                        &engine.active_pixel_shader,
                                        &indices,
                                        &register_values,
                                        &mut read_physical,
                                    )
                                };
                                match result {
                                    Ok(()) => {
                                        // Only a completed draw is consumed.
                                        engine.progress.pending_draw = None;
                                    }
                                    Err(error) => {
                                        engine.progress.stalled =
                                            Some(GpuCommandBlocker::DrawBackendRejected {
                                                read_index: index,
                                                header,
                                                error,
                                            });
                                        break;
                                    }
                                }
                            } else {
                                engine.progress.stalled =
                                    Some(GpuCommandBlocker::DrawBackendUnavailable {
                                        read_index: index,
                                        header,
                                    });
                                break;
                            }
                        }
                        Err(_) => {
                            engine.progress.stalled = Some(GpuCommandBlocker::InvalidDrawPacket {
                                read_index: index,
                                header,
                            });
                            break;
                        }
                    }
                }
                _ => {
                    engine.progress.stalled = Some(GpuCommandBlocker::UnsupportedPacket {
                        read_index: index,
                        header,
                    });
                    break;
                }
            }
            engine.progress.read_index = (index + total_packet_dwords) % total_dwords;
            engine.progress.packets_executed += 1;
            budget -= total_packet_dwords;
            if let Some(writeback) = snapshot.writeback {
                if !draw_committed_rptr
                    && !write_physical(writeback.physical_address, engine.progress.read_index)
                {
                    engine.progress.stalled = Some(GpuCommandBlocker::InvalidPhysicalAddress(
                        writeback.physical_address,
                    ));
                    break;
                }
            }
            if let Some(evidence) = surface_less_evidence {
                engine.progress.surface_less_draws += 1;
                if engine.progress.surface_less_draw_history.len() < 64 {
                    engine.progress.surface_less_draw_history.push(evidence);
                } else {
                    engine.progress.surface_less_draw_history_truncated = true;
                }
            }
            if let Some(upload) = uploaded_shader {
                engine.progress.shader_uploads_total += 1;
                if engine.progress.shader_upload_history.len() < 64 {
                    engine.progress.shader_upload_history.push(upload);
                } else {
                    engine.progress.shader_uploads_truncated = true;
                }
            }
            if let Some(request) = observed_swap_request {
                engine.progress.observed_swap_requests_total += 1;
                self.signals.swaps.store(
                    engine.progress.observed_swap_requests_total,
                    Ordering::Release,
                );
                engine.progress.last_swap_request = Some(request);
                if engine.progress.swap_request_history.len() < 64 {
                    engine.progress.swap_request_history.push(request);
                } else {
                    engine.progress.swap_request_history_truncated = true;
                }
                // RPTR has been committed above. Host presentation is an
                // optional display side effect and never advances guest
                // fences, IRQs or vblank state.
                if let Some(renderer) = backend.as_ref() {
                    match renderer.present_swap_request(&request, &mut read_physical) {
                        Ok(true) => {
                            engine.progress.presented_swap_requests_total += 1;
                            engine.progress.last_presented_swap_request = Some(request);
                            engine.progress.last_swap_presentation_error = None;
                        }
                        Ok(false) => {}
                        Err(error) => {
                            engine.progress.swap_presentation_failures_total += 1;
                            engine.progress.last_swap_presentation_error = Some(error);
                        }
                    }
                }
            }
        }
        engine.progress.clone()
    }

    /// Execute PM4 against explicitly mapped GPU physical aliases rather
    /// than synthetic per-word callbacks. The memory view is held exclusively
    /// during packet processing; unsupported guest draws remain fail-closed.
    /// This does not convert a diagnostic Vulkan draw into a completed packet.
    pub fn execute_known_pm4_prefix_with_physical_memory(
        &self,
        write_index: u32,
        physical_memory: &mut crate::physical_memory::GuestPhysicalMemory<'_>,
    ) -> GpuCommandProgress {
        // A successfully executed packet must not become visible before its
        // RPTR writeback can be committed. Reject a missing or read-only
        // physical destination before executing any command (including draws
        // and event writes), not after their side effects have happened.
        if let Some(writeback) = self.snapshot().writeback {
            if physical_memory
                .validate_u32_be_batch_writable(&[writeback.physical_address])
                .is_err()
            {
                let mut engine = self.command_engine.lock().expect("GPU processor poisoned");
                engine.progress.stalled = Some(GpuCommandBlocker::InvalidPhysicalAddress(
                    writeback.physical_address,
                ));
                return engine.progress.clone();
            }
        }
        let memory = std::cell::RefCell::new(physical_memory);
        self.execute_known_pm4_prefix_inner(
            write_index,
            |physical| memory.borrow().read_u32_be(physical).ok(),
            |physical, word| {
                memory
                    .borrow_mut()
                    .write_u32_be_batch_atomic(&[(physical, word)])
                    .is_ok()
            },
            Some(&memory),
        )
    }

    pub fn observed_swap_requests(&self) -> u64 {
        self.signals.swaps.load(Ordering::Acquire)
    }

    pub fn command_progress(&self) -> GpuCommandProgress {
        self.command_engine
            .lock()
            .expect("GPU processor poisoned")
            .progress
            .clone()
    }

    /// Capture the unresolved first draw without interpreting a host-only
    /// diagnostic as GPU completion. The lock order matches PM4 execution.
    /// Read-only source microcode; does not accept or retire a PM4 draw.
    /// Read-only pixel microcode, never a guest draw-completion signal.
    pub fn active_pixel_shader_diagnostic(&self) -> Vec<u32> {
        self.command_engine
            .lock()
            .expect("GPU processor poisoned")
            .active_pixel_shader
            .to_vec()
    }

    pub fn active_vertex_shader_diagnostic(&self) -> Vec<u32> {
        self.command_engine
            .lock()
            .expect("GPU processor poisoned")
            .active_vertex_shader
            .to_vec()
    }

    pub fn pending_draw_diagnostic(&self) -> Option<GpuPendingDrawDiagnostic> {
        let engine = self.command_engine.lock().expect("GPU processor poisoned");
        if let Some(diagnostic) = &engine.pending_draw_diagnostic {
            return Some(diagnostic.clone());
        }
        let draw = engine.progress.pending_draw?;
        let registers = self
            .registers
            .lock()
            .expect("GPU registers poisoned")
            .clone();
        Some(GpuPendingDrawDiagnostic {
            draw,
            registers,
            vertex_microcode: engine.active_vertex_shader.clone(),
            pixel_microcode: engine.active_pixel_shader.clone(),
        })
    }

    pub fn snapshot(&self) -> GuestGpuSnapshot {
        self.inner.lock().expect("guest GPU state poisoned").clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    include!("fixtures/xsdk_indirect_112.rs");

    #[test]
    fn xsdk_display_profile_starts_with_observed_kernel_viewport() {
        let gpu = GuestGpuState::default();
        assert_eq!(gpu.scanout_register_baseline()[0], 0);
        gpu.initialize_xsdk_display_profile();
        assert_eq!(gpu.scanout_register_baseline()[0], XSDK_KERNEL_VIEWPORT);
        assert_eq!(gpu.scanout_register_baseline()[1..], [0, 0, 0, 0, 0]);
    }

    #[test]
    fn xsdk_display_hle_completes_lut_and_flip_requests_without_clock_input() {
        let gpu = GuestGpuState::default();
        gpu.initialize_xsdk_display_profile();
        let lut = XENON_GPU_MMIO_BASE + XSDK_LUT_AUTOFILL_REGISTER as u32 * 4;
        let flip = XENON_GPU_MMIO_BASE + XSDK_CRTC_FLIP_CONTROL_REGISTER as u32 * 4;

        // Partial writes are ordinary register writes; only the aligned full
        // word command triggers the explicit HLE completion behavior.
        gpu.write_mmio_bytes(lut + 3, &[1]).unwrap();
        assert_eq!(gpu.read_mmio_bytes(lut, 4).unwrap(), 1_u32.to_be_bytes());
        gpu.write_mmio_bytes(lut, &1_u32.to_be_bytes()).unwrap();
        assert_eq!(gpu.read_mmio_bytes(lut, 4).unwrap(), 2_u32.to_be_bytes());

        gpu.write_mmio_bytes(flip, &1_u32.to_be_bytes()).unwrap();
        assert_eq!(gpu.read_mmio_bytes(flip, 4).unwrap(), 0_u32.to_be_bytes());
        assert_eq!(gpu.scanout_register_baseline()[0], XSDK_KERNEL_VIEWPORT);

        let observations = gpu.display_mmio_observations();
        assert!(observations.iter().any(|entry| {
            entry.register == XSDK_LUT_AUTOFILL_REGISTER as u32
                && entry.last_write == Some(1)
                && entry.last_read == Some(2)
        }));
        assert!(observations.iter().any(|entry| {
            entry.register == XSDK_CRTC_FLIP_CONTROL_REGISTER as u32
                && entry.last_write == Some(1)
                && entry.last_read == Some(0)
        }));
    }

    #[test]
    fn xsdk_display_hle_vblank_counter_tracks_clock_and_wraps_at_total_lines() {
        let gpu = GuestGpuState::default();
        gpu.initialize_xsdk_display_profile();
        let vblank = XENON_GPU_MMIO_BASE + XSDK_CRTC_VBLANK_LINE_COUNTER_REGISTER as u32 * 4;
        let scanout_y_end = XENON_GPU_MMIO_BASE + XSDK_CRTC_SCANOUT_Y_END_REGISTER as u32 * 4;
        gpu.write_mmio_bytes(scanout_y_end, &720_u32.to_be_bytes())
            .unwrap();

        let tick_frequency = 1_000_000_000_u64;
        let frame_ticks = (tick_frequency as u128 + 30) / 60;
        let tick_at_line =
            |line: u128| (frame_ticks * line).div_ceil(750).min(u64::MAX as u128) as u64;

        assert_eq!(
            gpu.read_mmio_bytes_with_clock(vblank, 4, 0, tick_frequency)
                .unwrap(),
            0_u32.to_be_bytes()
        );
        assert_eq!(
            gpu.read_mmio_bytes_with_clock(vblank, 4, tick_at_line(720), tick_frequency)
                .unwrap(),
            720_u32.to_be_bytes()
        );
        assert_eq!(
            gpu.read_mmio_bytes_with_clock(vblank, 4, tick_at_line(749), tick_frequency)
                .unwrap(),
            749_u32.to_be_bytes()
        );
        assert_eq!(
            gpu.read_mmio_bytes_with_clock(vblank, 4, frame_ticks as u64, tick_frequency)
                .unwrap(),
            0_u32.to_be_bytes()
        );

        // Direct register-bank reads without a runtime clock remain literal;
        // the compatibility profile does not fabricate a scanline in tests
        // or callers that have not supplied guest time.
        assert_eq!(gpu.read_mmio_bytes(vblank, 4).unwrap(), [0; 4]);
    }

    #[test]
    fn dma_indices_respect_xenos_16_and_32_bit_endianness() {
        let indices16 = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: GpuDrawIndexSource::Dma {
                physical_address: 0x1002,
                length_bytes: 6,
                endian_mode: 1,
            },
        };
        // Guest physical bytes 0x1002..0x1007: 12 34 AB CD 00 02.
        let words = [0xFFFF_1234, 0xABCD_0002];
        assert_eq!(
            resolve_gpu_draw_indices(&indices16, |address| {
                words.get(((address - 0x1000) / 4) as usize).copied()
            }),
            Ok(vec![0x1234, 0xABCD, 2])
        );

        let indices32 = GpuDrawCommand {
            index_count: 2,
            index_size_bytes: 4,
            index_source: GpuDrawIndexSource::Dma {
                physical_address: 0x2000,
                length_bytes: 8,
                endian_mode: 2,
            },
            ..indices16
        };
        let words32 = [0x0102_0304, 0xA0B0_C0D0];
        assert_eq!(
            resolve_gpu_draw_indices(&indices32, |address| {
                words32.get(((address - 0x2000) / 4) as usize).copied()
            }),
            Ok(vec![0x0102_0304, 0xA0B0_C0D0])
        );
    }

    #[test]
    fn only_a_batch_that_lasts_counts_as_held_up() {
        let watch = BatchWatch::default();
        assert!(!watch.held_up(), "idle");
        watch.begin();
        assert!(!watch.held_up(), "just begun");
        std::thread::sleep(BatchWatch::HELD_UP);
        assert!(watch.held_up());
        watch.end();
        assert!(!watch.held_up(), "done");
    }

    #[test]
    fn whole_index_buffers_read_like_single_words() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        let mut space = GuestAddressSpace::new();
        space
            .map(
                crate::memory::GuestAddress(0xA000_1000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let mut memory = crate::physical_memory::GuestPhysicalMemory::new(&mut space);
        let words: Vec<_> = (0..1024_u32)
            .map(|index| (0x1000 + index * 4, index.wrapping_mul(0x9E37_79B9)))
            .collect();
        memory.write_u32_be_batch_atomic(&words).unwrap();
        for (index_size_bytes, endian_mode, physical_address, index_count) in [
            (2, 0, 0x1002, 77),
            (2, 1, 0x1006, 78),
            (2, 2, 0x1000, 4),
            (4, 0, 0x1004, 33),
            (4, 1, 0x1006, 33),
            (4, 2, 0x1008, 33),
            (4, 3, 0x1000, 33),
            // Runs out of mapped memory.
            (2, 1, 0x1FF0, 100),
        ] {
            let draw = GpuDrawCommand {
                header_opcode: 0x22,
                index_count,
                index_size_bytes,
                index_source: GpuDrawIndexSource::Dma {
                    physical_address,
                    length_bytes: 4096,
                    endian_mode,
                },
                raw_initiator: 0,
                primitive_type: 4,
                major_mode_explicit: false,
                not_end_of_packet: false,
                viz_query_condition: None,
            };
            assert_eq!(
                resolve_gpu_draw_indices_from(&draw, &memory, &mut Vec::new()),
                resolve_gpu_draw_indices(&draw, |physical| memory.read_u32_be(physical).ok()),
            );
        }
    }

    #[test]
    fn dma_unreadable_or_short_index_buffer_never_retires_draw() {
        struct StrictRenderer;
        impl GpuDrawBackend for StrictRenderer {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                panic!("unreadable guest index buffer must never reach renderer");
            }
        }
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.set_draw_backend(Some(Arc::new(StrictRenderer)));
        // 32-bit, DMA source, three indices; physical base 0x8000,
        // DMA_SIZE supplies only two 32-bit index words.
        let ring = [0xC002_3600, 0x0003_0804, 0x8000, 2];
        let blocked = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(blocked.read_index, 0);
        assert_eq!(
            blocked.stalled,
            Some(GpuCommandBlocker::InvalidDrawIndices {
                read_index: 0,
                header: ring[0],
                error: GpuDrawIndexError::TruncatedBuffer,
            })
        );
        let ring = [0xC002_3600, 0x0003_0804, 0x8000, 3];
        let blocked = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(blocked.read_index, 0);
        assert_eq!(
            blocked.stalled,
            Some(GpuCommandBlocker::InvalidDrawIndices {
                read_index: 0,
                header: ring[0],
                error: GpuDrawIndexError::InvalidPhysicalAddress(0x8000),
            })
        );
        assert!(blocked.pending_draw.is_some());
    }

    #[test]
    fn indirect_im_load_immediate_updates_shader_stage_for_following_draw() {
        let base = 0x0002_0000;
        let words = [0xC004_2B00, 0, 3, 0xDEAD_BEEF, 0xABCD_0123, 0x1020_3040];
        let prepared = prepare_indirect_list(
            base,
            words.len() as u32,
            0,
            &mut |address| {
                let offset = address.checked_sub(base)? / 4;
                words.get(offset as usize).copied()
            },
            &[],
            &[],
            &[],
        )
        .unwrap();

        assert_eq!(prepared.shaders.len(), 1);
        assert!(matches!(prepared.shaders[0].0, GpuShaderStage::Vertex));
        assert_eq!(
            **prepared.shaders[0].1,
            [0xDEAD_BEEF, 0xABCD_0123, 0x1020_3040]
        );
        assert!(prepared.pending_draw.is_none());
    }

    #[test]
    fn indirect_reg_rmw_applies_to_the_local_register_view() {
        let base = 0x0002_0000;
        // reg 0x81: (old & 0xFFFF_FFFF) | 0x8001_0000; then reg 0x82 takes its AND operand from
        // register 0x81 (flag bit 31) and ORs 0x4.
        let words = [
            0xC002_2100,
            0x81,
            0xFFFF_FFFF,
            0x8001_0000,
            0xC002_2100,
            0x8000_0082,
            0x81,
            0x4,
        ];
        let mut snapshot = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        snapshot[0x81] = 0x0000_00F0;
        snapshot[0x82] = 0xFFFF_FFFF;
        let prepared = prepare_indirect_list(
            base,
            words.len() as u32,
            0,
            &mut |address| {
                let offset = address.checked_sub(base)? / 4;
                words.get(offset as usize).copied()
            },
            &snapshot,
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(
            prepared.registers.list(),
            [(0x81, 0x8001_00F0), (0x82, 0x8001_00F0 | 0x4)]
        );
    }

    #[test]
    fn scratch_register_writes_reach_memory_and_a_wait_sees_them_and_parks_the_list() {
        let base = 0x0002_0000;
        // SCRATCH_REG1 = 1 (type 0, reg 0x579), PM4_INTERRUPT(mask 4), then a memory wait on
        // scratch word 1 == 1 (satisfied by the pending write) and one on word 0 == 7 (not yet).
        let words = [
            0x0000_0579,
            1,
            0xC000_5400,
            4,
            0xC004_3C00,
            0x13,
            0x0000_3006,
            1,
            0xFFFF_FFFF,
            0x100,
            0xC004_3C00,
            0x13,
            0x0000_3002,
            7,
            0xFFFF_FFFF,
            0x100,
            0xDEAD_BEEF,
        ];
        let mut snapshot = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        snapshot[GPU_SCRATCH_UMSK] = 0b10;
        snapshot[GPU_SCRATCH_ADDR] = 0x3000;
        let prepared = prepare_indirect_list(
            base,
            words.len() as u32,
            0,
            &mut |address| {
                if address >= base {
                    return words.get(((address - base) / 4) as usize).copied();
                }
                Some(0)
            },
            &snapshot,
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(prepared.physical, [(0x3004, 1)]);
        assert_eq!(prepared.interrupts, [4]);
        // The first wait held, the second did not: the list parks on it.
        let (offset, header, _) = prepared.wait.clone().unwrap();
        assert_eq!((offset, header), (10, 0xC004_3C00));
        assert_eq!(prepared.next_offset, 10);
    }

    #[test]
    fn cond_write_and_counter_event_write_take_effect_in_an_indirect_list() {
        let base = 0x0002_0000;
        // COND_WRITE: register 0x100 (== 0 under mask) then write 7 to register 0x101.
        // A second one whose condition fails writes nothing. EVENT_WRITE_SHD with bit 31 stores
        // the vblank counter slot (filled at commit).
        let words = [
            0xC005_4500,
            0x0000_0003,
            0x0000_0100,
            0,
            0xFFFF_FFFF,
            0x0000_0101,
            7,
            0xC005_4500,
            0x0000_0003,
            0x0000_0100,
            9,
            0xFFFF_FFFF,
            0x0000_0102,
            8,
            0xC002_5800,
            0x8000_0003,
            0x0000_2040,
            0xDEAD_BEEF,
        ];
        let snapshot = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        let prepared = prepare_indirect_list(
            base,
            words.len() as u32,
            0,
            &mut |address| words.get(((address - base) / 4) as usize).copied(),
            &snapshot,
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(prepared.registers.list(), [(0x101, 7)]);
        assert_eq!(prepared.counter_writes, [(0, 0)]);
        assert_eq!(prepared.physical.len(), 1);
        assert_eq!(prepared.physical[0].0, 0x2040);
    }

    #[test]
    fn register_writes_keep_their_order_across_runs() {
        let mut writes = RegisterWrites::default();
        writes.push_run(10, &[1, 2, 3]);
        writes.push(13, 4);
        writes.push_run(11, &[]);
        writes.push_run(11, &[5, 6]);
        writes.push(11, 7);
        assert_eq!(writes.runs, [(10, 4), (11, 2), (11, 1)]);
        let last = [10, 11, 12, 13, 14].map(|register| writes.last(register));
        assert_eq!(last, [Some(1), Some(7), Some(6), Some(4), None]);
        let mut registers = vec![0; 15];
        writes.apply(&mut registers);
        assert_eq!(registers[9..], [0, 1, 7, 6, 4, 0]);
    }

    #[test]
    fn scratch_writeback_needs_the_umsk_bit() {
        let mut registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        registers[GPU_SCRATCH_ADDR] = 0x1FCA_7000;
        registers[GPU_SCRATCH_REG0 + 3] = 0x0BAD_F00D;
        assert_eq!(
            scratch_writeback(|index| registers[index], GPU_SCRATCH_REG0 + 3),
            None
        );
        registers[GPU_SCRATCH_UMSK] = 1 << 3;
        assert_eq!(
            scratch_writeback(|index| registers[index], GPU_SCRATCH_REG0 + 3),
            Some((0x1FCA_700C, 0x0BAD_F00D))
        );
        assert_eq!(
            scratch_writeback(|index| registers[index], GPU_SCRATCH_REG0 + 8),
            None
        );
        assert_eq!(scratch_writeback(|index| registers[index], 0x100), None);
    }

    #[test]
    fn scratch_writeback_keeps_the_low_29_bits_like_translate_physical() {
        let mut registers = vec![0_u32; XENON_GPU_REGISTER_COUNT];
        registers[GPU_SCRATCH_UMSK] = 1;
        registers[GPU_SCRATCH_ADDR] = 0xC000_0100;
        registers[GPU_SCRATCH_REG0] = 7;
        assert_eq!(
            scratch_writeback(|index| registers[index], GPU_SCRATCH_REG0),
            Some((0x0000_0100, 7))
        );
    }

    #[test]
    fn indirect_list_stops_at_a_nested_indirect_buffer_and_reports_it() {
        let base = 0x0002_0000;
        // reg write, then INDIRECT_BUFFER(0x0004_0000, 7), then a packet that must not be read.
        let words = [
            0x0000_0D02,
            0x0001_0800,
            0xC001_3F00,
            0x0004_0000,
            7,
            0xDEAD_BEEF,
        ];
        let prepared = prepare_indirect_list(
            base,
            words.len() as u32,
            0,
            &mut |address| {
                let offset = address.checked_sub(base)? / 4;
                words.get(offset as usize).copied()
            },
            &[],
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(prepared.nested, Some((0x0004_0000, 7)));
        assert_eq!(prepared.registers.list(), [(0xD02, 0x0001_0800)]);
        // The cursor sits just after the nested packet, where the parent resumes.
        assert_eq!(prepared.next_offset, 5);
    }

    #[test]
    fn indirect_64_bit_bin_packets_put_the_high_dword_first() {
        let base = 0x0002_0000;
        // SET_BIN_MASK (0x50) hi=1 lo=2, SET_BIN_SELECT (0x51) hi=3 lo=4.
        let words = [0xC001_5000, 1, 2, 0xC001_5100, 3, 4];
        let prepared = prepare_indirect_list(
            base,
            words.len() as u32,
            0,
            &mut |address| {
                words
                    .get((address.checked_sub(base)? / 4) as usize)
                    .copied()
            },
            &[],
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(prepared.bin_writes, [(0, 2), (1, 1), (2, 4), (3, 3)]);
    }

    #[test]
    fn indirect_bin_words_are_reported_in_packet_order() {
        let base = 0x0002_0000;
        let words = [
            0xC000_6000,
            0xFFFF_FFFF,
            0xC000_6100,
            0,
            0xC000_6200,
            0xFFFF_FFFF,
            0xC000_6300,
            0,
        ];
        let prepared = prepare_indirect_list(
            base,
            words.len() as u32,
            0,
            &mut |address| {
                words
                    .get((address.checked_sub(base)? / 4) as usize)
                    .copied()
            },
            &[],
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(
            prepared.bin_writes,
            [(0, 0xFFFF_FFFF), (1, 0), (2, 0xFFFF_FFFF), (3, 0)]
        );
    }

    #[test]
    fn indirect_predicated_packet_runs_only_when_its_bin_is_selected() {
        let base = 0x0002_0000;
        // A predicated register write (type-0 cannot be predicated, so use REG_RMW, opcode
        // 0x21, whose predicated header carries bit 0).
        let rmw = [0xC002_2101, 0x81, 0xFFFF_FFFF, 0x4];
        let run = |bins: [Option<u32>; 4]| {
            prepare_indirect_list_with_bins(
                base,
                rmw.len() as u32,
                0,
                &mut |address: u32| rmw.get((address.checked_sub(base)? / 4) as usize).copied(),
                &[],
                &SharedWords::default(),
                &SharedWords::default(),
                bins,
                Default::default(),
            )
        };
        // Default: every bin selected, so the packet runs.
        assert_eq!(run([None; 4]).unwrap().registers.list(), [(0x81, 0x4)]);
        // Mask and select that do not overlap: Canary skips the packet, with no effect.
        let disjoint = [Some(0xFFFF_FFFF), Some(0), Some(0), Some(0xFFFF_FFFF)];
        let skipped = run(disjoint).unwrap();
        assert!(skipped.registers.is_empty());
        assert_eq!(skipped.next_offset, 4, "the packet is consumed");
        // Overlap only in the high words still selects the bin.
        let high = [Some(0), Some(1), Some(0), Some(1)];
        assert_eq!(run(high).unwrap().registers.list(), [(0x81, 0x4)]);
        // The unwritten state is mask = select = 0x0000_0000_FFFF_FFFF, so a lone select of
        // the high half does not overlap it.
        let select_high_only = [None, None, Some(0), Some(0xFFFF_FFFF)];
        assert!(run(select_high_only).unwrap().registers.is_empty());
    }

    #[test]
    fn indirect_invalidate_state_preserves_mask_for_renderer() {
        let base = 0x0002_0000;
        let words = [0xC000_3B00, 0x0000_00D4];
        let prepared = prepare_indirect_list(
            base,
            words.len() as u32,
            0,
            &mut |address| {
                let offset = address.checked_sub(base)? / 4;
                words.get(offset as usize).copied()
            },
            &[],
            &[],
            &[],
        )
        .unwrap();

        assert_eq!(prepared.last_invalidation_mask, Some(0xD4));
        assert_eq!(prepared.next_offset, words.len() as u32);
    }

    #[test]
    fn indirect_xe_swap_is_validated_and_kept_pending_for_parent_retirement() {
        let base = 0x0002_0000;
        let words = [0xC003_6400, 0x5357_4150, 0x0003_0000, 1280, 720];
        let prepared = prepare_indirect_list(
            base,
            words.len() as u32,
            0,
            &mut |address| {
                let offset = address.checked_sub(base)? / 4;
                words.get(offset as usize).copied()
            },
            &[],
            &[],
            &[],
        )
        .unwrap();

        assert_eq!(prepared.next_offset, words.len() as u32);
        assert_eq!(prepared.swap_requests, [(0x0003_0000, 1280, 720, None)]);
        assert!(prepared.pending_draw.is_none());
    }

    #[test]
    fn the_ring_runs_bin_and_memory_packets_like_a_list_does() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;

        let mut space = GuestAddressSpace::new();
        space
            .map(
                GuestAddress(0xA000_0000),
                0xA000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0x1000, 12).unwrap();
        let ring_dwords = gpu.snapshot().ring.unwrap().size_bytes / 4;
        let packets = [
            0xC000_6000,
            1, // SET_BIN_MASK_LO
            0xC000_6200,
            2, // SET_BIN_SELECT_LO
            0xC001_3D01,
            0x9002,
            7, // predicated MEM_WRITE: no common bin
            0xC000_6200,
            3, // SET_BIN_SELECT_LO
            0xC001_3D01,
            0x9006,
            8, // predicated MEM_WRITE: bin 0
            0xC001_2D00,
            0x0004_0081,
            9, // SET_CONSTANT: register 0x2081
            0xC001_3E00,
            0x2081,
            0x900A, // REG_TO_MEM
        ];
        for (at, word) in packets.iter().enumerate() {
            let address = GuestAddress(0xA000_1000 + at as u32 * 4);
            space.write_u32_be(address, *word).unwrap();
        }
        let mut memory = crate::physical_memory::GuestPhysicalMemory::flat(space.flat_memory());
        let progress =
            gpu.execute_known_pm4_prefix_with_physical_memory(packets.len() as u32, &mut memory);
        assert_eq!(progress.stalled, None);
        assert_eq!(progress.read_index, packets.len() as u32);
        let word = |address| space.read_u32_be(GuestAddress(address)).unwrap();
        assert_eq!(word(0xA000_9000), 0);
        assert_eq!(word(0xA000_9004), 8);
        assert_eq!(word(0xA000_9008), 9);

        // The same across the end of the ring.
        let total = ring_dwords;
        let mut at = packets.len() as u32;
        let mut put = |word: u32| {
            let address = GuestAddress(0xA000_1000 + at % total * 4);
            space.write_u32_be(address, word).unwrap();
            at += 1;
        };
        for _ in packets.len() as u32..total - 1 {
            put(0x8000_0000);
        }
        for word in [0xC001_3D00, 0x900E, 10] {
            put(word);
        }
        let mut memory = crate::physical_memory::GuestPhysicalMemory::flat(space.flat_memory());
        let progress = gpu.execute_known_pm4_prefix_with_physical_memory(2, &mut memory);
        assert_eq!((progress.stalled, progress.read_index), (None, 2));
        assert_eq!(space.read_u32_be(GuestAddress(0xA000_900C)).unwrap(), 10);
    }

    #[test]
    fn the_command_thread_retires_packets_and_stops_with_its_owner() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;

        let wait_until = |what: &str, condition: &dyn Fn() -> bool| {
            let start = std::time::Instant::now();
            while !condition() {
                assert!(start.elapsed().as_secs() < 10, "{what}");
                std::thread::yield_now();
            }
        };
        let mut space = GuestAddressSpace::new();
        space
            .map(
                GuestAddress(0xA000_0000),
                0x9000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0x1000, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();
        assert!(!gpu.submit_to_command_thread(2));
        gpu.start_command_thread(space.flat_memory()).unwrap();
        assert!(!gpu.command_thread_busy());

        // PM4_INTERRUPT for CPU 2, then a packet nobody knows.
        for (address, word) in [
            (0xA000_1000, 0xC000_5400),
            (0xA000_1004, 4),
            (0xA000_1008, 0xC000_7F00),
            (0xA000_100C, 0),
        ] {
            space.write_u32_be(GuestAddress(address), word).unwrap();
        }
        let read_pointer = || space.read_u32_be(GuestAddress(0xA000_0100)).unwrap();
        assert!(gpu.submit_to_command_thread(2));
        wait_until("the interrupt packet retires", &|| read_pointer() == 2);
        assert!(gpu.command_thread_busy(), "the interrupt is outstanding");
        assert_eq!(gpu.take_pending_interrupts(), [4]);

        // Unknown packets stall the thread as they do the synchronous path.
        assert!(gpu.submit_to_command_thread(4));
        wait_until("the thread comes to rest", &|| !gpu.command_thread_busy());
        assert_eq!(read_pointer(), 2);
        assert!(gpu.command_progress().stalled.is_some());

        let arena = Arc::downgrade(space.flat_memory().arena());
        drop(gpu);
        drop(space);
        assert!(arena.upgrade().is_none(), "the thread let go of the memory");
    }

    #[test]
    fn indirect_xe_swap_dispatches_to_presenter_after_parent_rptr_commit() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        struct PresentBackend {
            calls: Arc<AtomicUsize>,
            saw_committed_rptr_and_frontbuffer: Arc<AtomicBool>,
        }

        impl GpuDrawBackend for PresentBackend {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                Err(GpuDrawBackendError::UnsupportedState)
            }

            fn present_swap_request(
                &self,
                request: &GpuSwapRequest,
                read_physical: &mut dyn FnMut(u32) -> Option<u32>,
            ) -> Result<bool, GpuDrawBackendError> {
                let committed_rptr = read_physical(0x100) == Some(3);
                let frontbuffer_ready =
                    read_physical(request.frontbuffer_physical_address) == Some(0x1122_3344);
                self.saw_committed_rptr_and_frontbuffer
                    .store(committed_rptr && frontbuffer_ready, Ordering::SeqCst);
                self.calls.fetch_add(1, Ordering::SeqCst);
                Ok(committed_rptr && frontbuffer_ready)
            }
        }

        let mut space = GuestAddressSpace::new();
        for (address, size) in [
            (0xA000_0000, 0x8000),
            (0xA003_0000, 0x1000),
            (0xA044_0000, 0x1000),
        ] {
            space
                .map(GuestAddress(address), size, MemoryPermissions::READ_WRITE)
                .unwrap();
        }

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();

        let fetch = [
            0x0000_0002 | (20 << 22),
            0x0003_0000 | 6,
            639 | (479 << 13),
            0x0000_0d10,
            0,
            1 << 9,
        ];
        {
            let mut registers = gpu.registers.lock().unwrap();
            registers.resize(XENON_GPU_REGISTER_COUNT, 0);
            registers[XENOS_TEXTURE_FETCH_REGISTER_BASE
                ..XENOS_TEXTURE_FETCH_REGISTER_BASE + fetch.len()]
                .copy_from_slice(&fetch);
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let saw_committed_rptr_and_frontbuffer = Arc::new(AtomicBool::new(false));
        gpu.set_draw_backend(Some(Arc::new(PresentBackend {
            calls: calls.clone(),
            saw_committed_rptr_and_frontbuffer: saw_committed_rptr_and_frontbuffer.clone(),
        })));

        let mut memory = GuestPhysicalMemory::new(&mut space);
        memory
            .write_u32_be_batch_atomic(&[
                (0, 0xC001_3F00),
                (4, 0x0044_0000),
                (8, 5),
                (0x0044_0000, 0xC003_6400),
                (0x0044_0004, 0x5357_4150),
                (0x0044_0008, 0x0003_0000),
                (0x0044_000C, 640),
                (0x0044_0010, 480),
                (0x0003_0000, 0x1122_3344),
            ])
            .unwrap();

        let progress = gpu.execute_known_pm4_prefix_with_physical_memory(3, &mut memory);
        let request = GpuSwapRequest {
            ring_physical_base: 0,
            read_index: 0,
            frontbuffer_physical_address: 0x0003_0000,
            width: 640,
            height: 480,
            texture_fetch: Some(fetch),
        };

        assert_eq!(progress.stalled, None);
        assert_eq!(progress.read_index, 3);
        assert_eq!(progress.observed_swap_requests_total, 1);
        assert_eq!(progress.last_swap_request, Some(request));
        assert_eq!(progress.presented_swap_requests_total, 1);
        assert_eq!(progress.last_presented_swap_request, Some(request));
        assert_eq!(progress.swap_presentation_failures_total, 0);
        assert_eq!(progress.last_swap_presentation_error, None);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(saw_committed_rptr_and_frontbuffer.load(Ordering::SeqCst));
        assert_eq!(memory.read_u32_be(0x100), Ok(3));
    }

    #[test]
    fn indirect_xe_swap_rejects_invalid_signature_without_staging_request() {
        let base = 0x0002_0000;
        let words = [0xC003_6400, 0x4E4F_5045, 0x0003_0000, 1280, 720];
        let result = prepare_indirect_list(
            base,
            words.len() as u32,
            0,
            &mut |address| {
                let offset = address.checked_sub(base)? / 4;
                words.get(offset as usize).copied()
            },
            &[],
            &[],
            &[],
        );

        assert!(matches!(
            result,
            Err(IndirectDecodeFailure::Unsupported {
                offset_dwords: Some(0),
                header: Some(0xC003_6400),
                ..
            })
        ));
    }

    #[test]
    fn pm4_xe_swap_validates_signature_and_records_guest_presentation_request() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let fetch = [
            0x0000_0002 | (20 << 22),
            0x0002_0000 | 6,
            639 | (479 << 13),
            0x0000_0d10,
            0,
            1 << 9,
        ];
        {
            let mut registers = gpu.registers.lock().unwrap();
            registers.resize(XENON_GPU_REGISTER_COUNT, 0);
            registers[XENOS_TEXTURE_FETCH_REGISTER_BASE
                ..XENOS_TEXTURE_FETCH_REGISTER_BASE + fetch.len()]
                .copy_from_slice(&fetch);
        }
        let ring = [0xC003_6400, 0x5357_4150, 0x0002_0000, 640, 480];
        let progress = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(progress.stalled, None);
        assert_eq!(progress.read_index, ring.len() as u32);
        assert_eq!(progress.packets_executed, 1);
        assert_eq!(progress.observed_swap_requests_total, 1);
        let request = GpuSwapRequest {
            ring_physical_base: 0,
            read_index: 0,
            frontbuffer_physical_address: 0x0002_0000,
            width: 640,
            height: 480,
            texture_fetch: Some(fetch),
        };
        assert_eq!(progress.last_swap_request, Some(request));
        assert_eq!(progress.swap_request_history, vec![request]);
        assert_eq!(
            decode_gpu_swap_texture_fetch(&request),
            Ok(GpuSwapTextureFetch {
                physical_base: 0x0002_0000,
                width: 640,
                height: 480,
                format: 6,
                num_format: 0,
                swizzle: 0x0688,
                endianness: 0,
                tiled: false,
                pitch_pixels: 640,
            })
        );
    }

    #[test]
    fn pm4_xe_swap_dispatches_to_presenter_after_rptr_writeback() {
        struct PresentBackend {
            rptr_written: Arc<std::sync::atomic::AtomicBool>,
            saw_committed_rptr: Arc<std::sync::atomic::AtomicBool>,
        }
        impl GpuDrawBackend for PresentBackend {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                Err(GpuDrawBackendError::UnsupportedState)
            }

            fn present_swap_request(
                &self,
                request: &GpuSwapRequest,
                read_physical: &mut dyn FnMut(u32) -> Option<u32>,
            ) -> Result<bool, GpuDrawBackendError> {
                let committed = self.rptr_written.load(Ordering::SeqCst);
                self.saw_committed_rptr.store(committed, Ordering::SeqCst);
                Ok(committed && read_physical(request.frontbuffer_physical_address).is_some())
            }
        }

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let fetch = [
            0x0000_0002 | (20 << 22),
            0x0002_0000 | 6,
            639 | (479 << 13),
            0x0000_0d10,
            0,
            1 << 9,
        ];
        {
            let mut registers = gpu.registers.lock().unwrap();
            registers.resize(XENON_GPU_REGISTER_COUNT, 0);
            registers[XENOS_TEXTURE_FETCH_REGISTER_BASE
                ..XENOS_TEXTURE_FETCH_REGISTER_BASE + fetch.len()]
                .copy_from_slice(&fetch);
        }
        let rptr_written = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let saw_committed_rptr = Arc::new(std::sync::atomic::AtomicBool::new(false));
        gpu.set_draw_backend(Some(Arc::new(PresentBackend {
            rptr_written: rptr_written.clone(),
            saw_committed_rptr: saw_committed_rptr.clone(),
        })));
        let ring = [0xC003_6400, 0x5357_4150, 0x0002_0000, 640, 480];
        let progress = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| match address {
                0x0002_0000 => Some(0x1122_3344),
                _ => ring.get((address / 4) as usize).copied(),
            },
            |address, value| {
                if address == 0x10000 && value == ring.len() as u32 {
                    rptr_written.store(true, Ordering::SeqCst);
                }
                true
            },
        );

        let request = GpuSwapRequest {
            ring_physical_base: 0,
            read_index: 0,
            frontbuffer_physical_address: 0x0002_0000,
            width: 640,
            height: 480,
            texture_fetch: Some(fetch),
        };
        assert_eq!(progress.stalled, None);
        assert_eq!(progress.read_index, ring.len() as u32);
        assert!(saw_committed_rptr.load(Ordering::SeqCst));
        assert_eq!(progress.observed_swap_requests_total, 1);
        assert_eq!(progress.presented_swap_requests_total, 1);
        assert_eq!(progress.last_presented_swap_request, Some(request));
        assert_eq!(progress.swap_presentation_failures_total, 0);
        assert_eq!(progress.last_swap_presentation_error, None);
    }

    #[test]
    fn pm4_xe_swap_rejects_bad_signature_and_invalid_surface_extent() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        for ring in [
            [0xC003_6400, 0x4E4F_5045, 0x0002_0000, 640, 480],
            [0xC003_6400, 0x5357_4150, 0x2000_0000, 640, 480],
            [0xC003_6400, 0x5357_4150, 0x0002_0000, 0, 480],
            [0xC003_6400, 0x5357_4150, 0x0002_0000, 640, 0],
        ] {
            let progress = gpu.execute_known_pm4_prefix(
                ring.len() as u32,
                |address| ring.get((address / 4) as usize).copied(),
                |_, _| true,
            );
            assert_eq!(progress.read_index, 0);
            assert_eq!(progress.packets_executed, 0);
            assert_eq!(
                progress.stalled,
                Some(GpuCommandBlocker::InvalidSwapPacket {
                    read_index: 0,
                    header: ring[0],
                })
            );
            assert_eq!(progress.observed_swap_requests_total, 0);
            assert_eq!(progress.last_swap_request, None);
        }
    }

    #[test]
    fn pm4_xe_swap_is_not_consumed_until_preceding_draw_completes() {
        struct DrawBackend {
            accept: bool,
        }
        impl GpuDrawBackend for DrawBackend {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                if self.accept {
                    Ok(())
                } else {
                    Err(GpuDrawBackendError::UnsupportedState)
                }
            }
        }

        let ring = [
            0xC000_3600, // DRAW_INDX_2: triangle list, auto-indexed 0,1,2
            0x0003_0084,
            0xC003_6400, // XE_SWAP
            0x5357_4150, // SWAP
            0x0002_0000,
            640,
            480,
        ];

        let completed_gpu = GuestGpuState::default();
        completed_gpu.initialize_ring(0, 12).unwrap();
        completed_gpu.set_draw_backend(Some(Arc::new(DrawBackend { accept: true })));
        let completed = completed_gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(completed.stalled, None);
        assert_eq!(completed.read_index, ring.len() as u32);
        assert_eq!(completed.packets_executed, 2);
        assert_eq!(completed.observed_swap_requests_total, 1);
        assert_eq!(
            completed
                .last_swap_request
                .map(|request| request.frontbuffer_physical_address),
            Some(0x0002_0000)
        );

        let rejected_gpu = GuestGpuState::default();
        rejected_gpu.initialize_ring(0, 12).unwrap();
        rejected_gpu.set_draw_backend(Some(Arc::new(DrawBackend { accept: false })));
        let rejected = rejected_gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(rejected.read_index, 0);
        assert_eq!(rejected.observed_swap_requests_total, 0);
        assert_eq!(rejected.last_swap_request, None);
        assert!(matches!(
            rejected.stalled,
            Some(GpuCommandBlocker::DrawBackendRejected { .. })
        ));
    }

    #[test]
    fn pm4_renderer_receives_shaders_and_commits_only_completed_draws() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct VerifiedRenderer(AtomicUsize);
        impl GpuDrawBackend for VerifiedRenderer {
            fn execute_draw(
                &self,
                draw: &GpuDrawCommand,
                vertex_microcode: &[u32],
                pixel_microcode: &[u32],
                indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                assert_eq!(indices, [0, 1, 2]);
                assert_eq!(draw.index_count, 3);
                assert_eq!(draw.index_source, GpuDrawIndexSource::AutoIndex);
                assert_eq!(vertex_microcode, [0xDEAD_BEEF]);
                assert_eq!(pixel_microcode, [0xBEEF_1234]);
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let backend = Arc::new(VerifiedRenderer(AtomicUsize::new(0)));
        gpu.set_draw_backend(Some(backend.clone()));
        let ring = [
            0xC002_2B00,
            0,
            1,
            0xDEAD_BEEF,
            0xC002_2B00,
            1,
            1,
            0xBEEF_1234,
            0xC000_3600,
            0x0003_0084,
            0xC002_5800,
            7,
            0x1000,
            1,
        ];
        let writes = std::cell::RefCell::new(Vec::new());
        let progress = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |address, value| {
                writes.borrow_mut().push((address, value));
                true
            },
        );
        assert_eq!(backend.0.load(Ordering::SeqCst), 1);
        assert_eq!(progress.read_index, ring.len() as u32);
        assert_eq!(progress.packets_executed, 4);
        assert_eq!(progress.pending_draw, None);
        assert_eq!(progress.stalled, None);
        assert_eq!(progress.event_writes, 1);
        assert_eq!(progress.last_event_initiator, Some(7));
        // Endian=kNone stores little-endian host bytes, represented as a
        // big-endian guest word by the memory callback.
        assert_eq!(*writes.borrow(), vec![(0x1000, 0x0100_0000)]);
    }

    #[test]
    fn authentic_xsdk_112_dword_indirect_list_commits_event_and_parent_rptr() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;

        let mut space = GuestAddressSpace::new();
        for (address, size) in [
            (0xA042_0000, 0x8000),
            (0xA044_0000, 0x1000),
            (0xA043_0000, 0x1000),
            (0xA041_0000, 0x1000),
        ] {
            space
                .map(GuestAddress(address), size, MemoryPermissions::READ_WRITE)
                .unwrap();
        }
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0x0042_0000, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x0041_0000, 6).unwrap();
        let ring_command = 0x0042_0000 + 873 * 4;
        let mut content = vec![
            (ring_command, 0xC001_3F00),
            (ring_command + 4, 0x0044_0000),
            (ring_command + 8, 112),
        ];
        content.extend(
            XSDK_INDIRECT_112
                .iter()
                .enumerate()
                .map(|(i, &word)| (0x0044_0000 + i as u32 * 4, word)),
        );
        let mut memory = GuestPhysicalMemory::new(&mut space);
        memory.write_u32_be_batch_atomic(&content).unwrap();
        gpu.command_engine.lock().unwrap().progress.read_index = 873;
        let completed = gpu.execute_known_pm4_prefix_with_physical_memory(876, &mut memory);
        assert_eq!(completed.stalled, None);
        assert_eq!(completed.read_index, 876);
        assert_eq!(completed.packets_executed, 56);
        assert_eq!(completed.event_writes, 1);
        assert_eq!(memory.read_u32_be(0x0041_0000), Ok(876));
        assert_eq!(memory.read_u32_be(0x0043_0020), Ok(2));
        // A physical event does not authorize an unrelated guest fence.
        assert_eq!(memory.read_u32_be(0x0041_0020), Ok(0));
        let commit = completed.last_indirect_commit.unwrap();
        assert_eq!(commit.base, 0x0044_0000);
        assert_eq!(commit.dwords, 112);
        assert_eq!(commit.parent_rptr, 876);
        assert_eq!(commit.event_words, vec![(0x0043_0020, 2)]);
    }

    #[test]
    fn indirect_draw_captures_guest_registers_and_shaders_without_retiring_parent() {
        let registers = vec![0; XENON_GPU_REGISTER_COUNT];
        let list = [
            0x0000_2000,
            0x1234_5678,
            0xC001_2700,
            0x0003_0000,
            0x0000_0002,
            0xC000_3600,
            0x0003_0088,
        ];
        let shader = [0xAABB_CCDD, 0x1122_3344];
        let prepared = prepare_indirect_list(
            0x0002_0000,
            list.len() as u32,
            0,
            &mut |address| {
                if (0x0002_0000..0x0002_001C).contains(&address) {
                    list.get(((address - 0x0002_0000) / 4) as usize).copied()
                } else if (0x0003_0000..0x0003_0008).contains(&address) {
                    shader.get(((address - 0x0003_0000) / 4) as usize).copied()
                } else {
                    None
                }
            },
            &registers,
            &[],
            &[],
        )
        .unwrap();

        let diagnostic = prepared.pending_draw.unwrap();
        assert_eq!(diagnostic.draw.header_opcode, 0x36);
        assert_eq!(diagnostic.draw.primitive_type, 8);
        assert_eq!(diagnostic.draw.index_count, 3);
        assert_eq!(diagnostic.draw.index_source, GpuDrawIndexSource::AutoIndex);
        assert_eq!(diagnostic.registers[0x2000], 0x1234_5678);
        assert_eq!(**diagnostic.vertex_microcode, shader);
        assert!(diagnostic.pixel_microcode.is_empty());
    }

    #[test]
    fn indirect_im_load_reads_guest_microcode_and_prepares_shader_upload() {
        let registers = vec![0; XENON_GPU_REGISTER_COUNT];
        let list = [0xC001_2700, 0x0003_0000, 0x0000_0003];
        let shader = [0x1234_5678, 0x9ABC_DEF0, 0x0BAD_F00D];
        let prepared = prepare_indirect_list(
            0x0002_0000,
            list.len() as u32,
            0,
            &mut |address| {
                if (0x0002_0000..0x0002_000C).contains(&address) {
                    list.get(((address - 0x0002_0000) / 4) as usize).copied()
                } else if (0x0003_0000..0x0003_000C).contains(&address) {
                    shader.get(((address - 0x0003_0000) / 4) as usize).copied()
                } else {
                    None
                }
            },
            &registers,
            &[],
            &[],
        )
        .unwrap();

        assert_eq!(
            prepared.shaders,
            vec![(GpuShaderStage::Vertex, shader.to_vec().into())]
        );
        assert!(prepared.registers.is_empty());
        assert!(prepared.physical.is_empty());
    }

    #[test]
    fn indirect_im_load_rejects_invalid_stage_start_and_unreadable_microcode() {
        let registers = vec![0; XENON_GPU_REGISTER_COUNT];
        for (list, expected_offset) in [
            ([0xC001_2700, 0x0003_0002, 0x0000_0001], 0),
            ([0xC001_2700, 0x0003_0000, 0x0001_0001], 0),
        ] {
            let error = match prepare_indirect_list(
                0x0002_0000,
                list.len() as u32,
                0,
                &mut |address| list.get(((address - 0x0002_0000) / 4) as usize).copied(),
                &registers,
                &[],
                &[],
            ) {
                Err(error) => error,
                Ok(_) => panic!("invalid IM_LOAD packet was accepted"),
            };
            assert!(matches!(
                error,
                IndirectDecodeFailure::Unsupported {
                    offset_dwords: Some(offset),
                    ..
                } if offset == expected_offset
            ));
        }

        let unreadable = [0xC001_2700, 0x0003_0000, 0x0000_0001];
        assert!(matches!(
            prepare_indirect_list(
                0x0002_0000,
                unreadable.len() as u32,
                0,
                &mut |address| {
                    if address < 0x0002_000C {
                        unreadable
                            .get(((address - 0x0002_0000) / 4) as usize)
                            .copied()
                    } else {
                        None
                    }
                },
                &registers,
                &[],
                &[],
            ),
            Err(IndirectDecodeFailure::Physical(0x0003_0000))
        ));
    }

    #[test]
    fn indirect_wait_reg_mem_defers_coher_status_clear_until_backend_barrier() {
        let mut registers = vec![0; XENON_GPU_REGISTER_COUNT];
        registers[0x0A31] = 0x8100_0000;
        let list = [0xC004_3C00, 3, 0x0A31, 0, 0x8000_0000, 8];
        let mut reads = 0;
        let prepared = prepare_indirect_list(
            0x0002_0000,
            list.len() as u32,
            0,
            &mut |address| {
                reads += 1;
                list.get((address - 0x0002_0000) as usize / 4).copied()
            },
            &registers,
            &[],
            &[],
        )
        .unwrap();

        assert_eq!(reads, list.len());
        assert!(prepared.requires_coherence);
        assert_eq!(prepared.registers.list(), vec![(0x0A31, 0x0100_0000)]);
        assert!(prepared.physical.is_empty());
    }

    #[test]
    fn indirect_xsdk_registers_event_and_parent_rptr_commit_together() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;

        let mut space = GuestAddressSpace::new();
        for (address, size) in [
            (0xA000_0000, 0x1000),
            (0xA044_0000, 0x1000),
            (0xA043_0000, 0x1000),
        ] {
            space
                .map(GuestAddress(address), size, MemoryPermissions::READ_WRITE)
                .unwrap();
        }
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();
        let mut memory = GuestPhysicalMemory::new(&mut space);
        memory
            .write_u32_be_batch_atomic(&[
                (0, 0xC001_3F00),
                (4, 0x0044_0000),
                (8, 8),
                (0x0044_0000, 0x0000_2000),
                (0x0044_0004, 0),
                (0x0044_0008, 0x0000_2208),
                (0x0044_000C, 4),
                (0x0044_0010, 0xC002_5800),
                (0x0044_0014, 3),
                (0x0044_0018, 0x0043_0022),
                (0x0044_001C, 2),
            ])
            .unwrap();
        let progress = gpu.execute_known_pm4_prefix_with_physical_memory(3, &mut memory);
        assert_eq!(progress.read_index, 3);
        assert_eq!(progress.stalled, None);
        assert_eq!(progress.packets_executed, 4);
        assert_eq!(progress.event_writes, 1);
        assert_eq!(progress.last_event_initiator, Some(3));
        assert_eq!(
            progress.last_indirect_commit,
            Some(GpuIndirectCommit {
                base: 0x0044_0000,
                dwords: 8,
                parent_rptr: 3,
                event_words: vec![(0x0043_0020, 2)],
            })
        );
        assert_eq!(memory.read_u32_be(0x100), Ok(3));
        assert_eq!(memory.read_u32_be(0x0043_0020), Ok(2));
        assert_eq!(progress.indirect_commit_history.len(), 1);
        gpu.initialize_ring(0, 12).unwrap();
        assert_eq!(gpu.command_progress().read_index, 0);
        assert_eq!(
            gpu.command_progress().indirect_commit_history,
            progress.indirect_commit_history
        );
        assert_eq!(
            u32::from_be_bytes(
                gpu.read_mmio_bytes(XENON_GPU_MMIO_BASE + 0x2208 * 4, 4)
                    .unwrap()
                    .try_into()
                    .unwrap()
            ),
            4
        );
    }

    #[test]
    fn indirect_draw_submission_is_polled_before_later_events_and_parent_rptr() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;
        use std::sync::atomic::AtomicUsize;

        struct AsyncBackend {
            submissions: AtomicUsize,
            polls: AtomicUsize,
        }

        impl GpuDrawBackend for AsyncBackend {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                Err(GpuDrawBackendError::UnsupportedState)
            }

            #[allow(clippy::too_many_arguments)]
            fn execute_draw_with_physical_memory_only(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
                _memory: &mut GuestPhysicalMemory<'_>,
                _snapshot: &GuestGpuSnapshot,
            ) -> GpuDrawSubmissionOutcome {
                self.submissions.fetch_add(1, Ordering::SeqCst);
                GpuDrawSubmissionOutcome::Submitted { submission_id: 7 }
            }

            fn poll_draw_submission(&self, submission_id: u64) -> GpuDrawCompletionStatus {
                assert_eq!(submission_id, 7);
                if self.polls.fetch_add(1, Ordering::SeqCst) == 0 {
                    GpuDrawCompletionStatus::Pending
                } else {
                    GpuDrawCompletionStatus::Completed
                }
            }
        }

        let mut space = GuestAddressSpace::new();
        for (address, size) in [
            (0xA000_0000, 0x1000),
            (0xA044_0000, 0x1000),
            (0xA043_0000, 0x1000),
        ] {
            space
                .map(GuestAddress(address), size, MemoryPermissions::READ_WRITE)
                .unwrap();
        }

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();
        let backend = Arc::new(AsyncBackend {
            submissions: AtomicUsize::new(0),
            polls: AtomicUsize::new(0),
        });
        gpu.set_draw_backend(Some(backend.clone()));

        let mut memory = GuestPhysicalMemory::new(&mut space);
        memory
            .write_u32_be_batch_atomic(&[
                (0, 0xC001_3F00),
                (4, 0x0044_0000),
                (8, 6),
                (0x0044_0000, 0xC000_3600),
                (0x0044_0004, 0x0003_0088),
                (0x0044_0008, 0xC002_5800),
                (0x0044_000C, 3),
                (0x0044_0010, 0x0043_0022),
                (0x0044_0014, 2),
            ])
            .unwrap();

        let submitted = gpu.execute_known_pm4_prefix_with_physical_memory(3, &mut memory);
        assert!(matches!(
            submitted.stalled,
            Some(GpuCommandBlocker::DrawSubmissionPending {
                submission_id: 7,
                ..
            })
        ));
        assert_eq!(submitted.read_index, 0);
        assert_eq!(memory.read_u32_be(0x100), Ok(0));
        assert_eq!(memory.read_u32_be(0x0043_0020), Ok(0));

        let pending = gpu.execute_known_pm4_prefix_with_physical_memory(3, &mut memory);
        assert!(matches!(
            pending.stalled,
            Some(GpuCommandBlocker::DrawSubmissionPending {
                submission_id: 7,
                ..
            })
        ));
        assert_eq!(pending.read_index, 0);
        assert_eq!(memory.read_u32_be(0x100), Ok(0));
        assert_eq!(memory.read_u32_be(0x0043_0020), Ok(0));

        let completed = gpu.execute_known_pm4_prefix_with_physical_memory(3, &mut memory);
        assert_eq!(completed.stalled, None);
        assert_eq!(completed.read_index, 3);
        assert_eq!(completed.packets_executed, 3);
        assert_eq!(completed.event_writes, 1);
        assert_eq!(memory.read_u32_be(0x100), Ok(3));
        assert_eq!(memory.read_u32_be(0x0043_0020), Ok(2));
        assert_eq!(backend.submissions.load(Ordering::SeqCst), 1);
        assert_eq!(backend.polls.load(Ordering::SeqCst), 2);
        let commit = completed.last_indirect_commit.unwrap();
        assert_eq!(commit.parent_rptr, 3);
        assert_eq!(commit.event_words, vec![(0x0043_0020, 2)]);
    }

    #[test]
    fn indirect_unwritable_event_and_unknown_nested_packet_are_fail_closed() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;

        let mut space = GuestAddressSpace::new();
        space
            .map(
                GuestAddress(0xA000_0000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        space
            .map(
                GuestAddress(0xA044_0000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();
        let mut memory = GuestPhysicalMemory::new(&mut space);
        memory
            .write_u32_be_batch_atomic(&[
                (0, 0xC001_3F00),
                (4, 0x0044_0000),
                (8, 8),
                (0x0044_0000, 0x0000_2208),
                (0x0044_0004, 4),
                (0x0044_0008, 0x0000_2104),
                (0x0044_000C, 0xFF),
                (0x0044_0010, 0xC002_5800),
                (0x0044_0014, 3),
                (0x0044_0018, 0x0043_0022),
                (0x0044_001C, 2),
            ])
            .unwrap();
        let blocked = gpu.execute_known_pm4_prefix_with_physical_memory(3, &mut memory);
        assert_eq!(blocked.read_index, 0);
        assert_eq!(blocked.packets_executed, 0);
        assert_eq!(blocked.event_writes, 0);
        assert_eq!(blocked.last_indirect_commit, None);
        assert!(blocked.indirect_commit_history.is_empty());
        assert_eq!(memory.read_u32_be(0x100), Ok(0));
        assert_eq!(
            u32::from_be_bytes(
                gpu.read_mmio_bytes(XENON_GPU_MMIO_BASE + 0x2208 * 4, 4)
                    .unwrap()
                    .try_into()
                    .unwrap()
            ),
            0
        );
        assert_eq!(
            blocked.stalled,
            Some(GpuCommandBlocker::UnsupportedPacket {
                read_index: 0,
                header: 0xC001_3F00,
            })
        );

        // A nested indirect buffer is not authenticated; do not publish
        // any register writes or RPTR from the preceding entries.
        memory
            .write_u32_be_batch_atomic(&[(8, 7), (0x0044_0010, 0xC001_3F00)])
            .unwrap();
        let nested = gpu.execute_known_pm4_prefix_with_physical_memory(3, &mut memory);
        assert_eq!(nested.read_index, 0);
        assert_eq!(memory.read_u32_be(0x100), Ok(0));
        assert_eq!(
            nested.stalled,
            Some(GpuCommandBlocker::UnsupportedPacket {
                read_index: 0,
                header: 0xC001_3F00,
            })
        );
        assert_eq!(nested.indirect_context_available, Some(true));
        assert_eq!(nested.indirect_base, Some(0x0044_0000));
        assert_eq!(nested.indirect_dwords, Some(7));
        assert_eq!(nested.indirect_position, Some((0x0044_0000, 4)));
        assert_eq!(nested.indirect_header, Some(0xC001_3F00));
        assert_eq!(nested.indirect_words.len(), 7);
    }

    #[test]
    fn coher_status_wait_runs_backend_make_coherent_before_clearing_status() {
        struct CoherentBackend(AtomicBool);
        impl GpuDrawBackend for CoherentBackend {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                Err(GpuDrawBackendError::UnsupportedState)
            }

            fn make_coherent(&self) -> Result<(), GpuDrawBackendError> {
                self.0.store(true, Ordering::SeqCst);
                Ok(())
            }
        }

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let register = XENON_GPU_MMIO_BASE + 0x0A31 * 4;
        gpu.write_mmio_bytes(register, &0x8100_0000_u32.to_be_bytes())
            .unwrap();
        let backend = Arc::new(CoherentBackend(AtomicBool::new(false)));
        gpu.set_draw_backend(Some(backend.clone()));
        let ring = [0xC004_3C00, 3, 0x0A31, 0, 0x8000_0000, 8];

        let completed = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |_, _| true,
        );

        assert!(backend.0.load(Ordering::SeqCst));
        assert_eq!(completed.read_index, 6);
        assert_eq!(completed.packets_executed, 1);
        assert_eq!(completed.stalled, None);
        assert_eq!(
            gpu.read_mmio_bytes(register, 4).unwrap(),
            0x0100_0000_u32.to_be_bytes()
        );
    }

    #[test]
    fn pm4_wait_reg_mem_stalls_until_register_condition_is_met() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let register = XENON_GPU_MMIO_BASE + 0x800 * 4;
        gpu.write_mmio_bytes(register, &5_u32.to_be_bytes())
            .unwrap();
        let ring = [0xC004_3C00, 3, 0x800, 6, u32::MAX, 0];
        let blocked = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(blocked.read_index, 0);
        assert_eq!(
            blocked.stalled,
            Some(GpuCommandBlocker::WaitConditionNotMet {
                read_index: 0,
                header: ring[0],
            })
        );
        gpu.write_mmio_bytes(register, &6_u32.to_be_bytes())
            .unwrap();
        let completed = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(completed.read_index, 6);
        assert_eq!(completed.packets_executed, 1);
        assert_eq!(completed.stalled, None);
    }

    #[test]
    fn pm4_wait_reg_mem_matches_guest_memory_endianness_without_fake_coherence() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        // Memory wait, equality comparison, 8-in-32 endian mode.
        let ring = [0xC004_3C00, 0x13, 0x0001_0022, 0x1234_5678, u32::MAX, 0];
        let completed = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| {
                if physical == 0x0001_0020 {
                    Some(0x1234_5678)
                } else {
                    ring.get((physical / 4) as usize).copied()
                }
            },
            |_, _| true,
        );
        assert_eq!(completed.read_index, 6);
        assert_eq!(completed.stalled, None);
        assert_eq!(completed.packets_executed, 1);

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        // Authentic homebrew wait: equality of bit 31 with zero. Canary
        // MakeCoherent has no effect while COHER_STATUS_HOST.status is clear.
        let register = XENON_GPU_MMIO_BASE + 0x0A31 * 4;
        gpu.write_mmio_bytes(register, &0x0100_0000_u32.to_be_bytes())
            .unwrap();
        let coherence_wait = [0xC004_3C00, 3, 0x0A31, 0, 0x8000_0000, 8];
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();
        let writes = std::cell::RefCell::new(Vec::new());
        let completed = gpu.execute_known_pm4_prefix(
            coherence_wait.len() as u32,
            |physical| coherence_wait.get((physical / 4) as usize).copied(),
            |address, value| {
                writes.borrow_mut().push((address, value));
                true
            },
        );
        // The wait only writes the completed RPTR. It must never invent a
        // fence or mutate the COHER_STATUS_HOST register itself.
        assert_eq!(*writes.borrow(), vec![(0x100, 6)]);
        assert_eq!(completed.read_index, 6);
        assert_eq!(completed.packets_executed, 1);
        assert_eq!(completed.stalled, None);
        assert_eq!(
            gpu.read_mmio_bytes(register, 4).unwrap(),
            0x0100_0000_u32.to_be_bytes()
        );

        // A set status bit demands real cache-coherence work. Never clear
        // the bit or retire the packet without performing that work.
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.write_mmio_bytes(register, &0x8100_0000_u32.to_be_bytes())
            .unwrap();
        let blocked = gpu.execute_known_pm4_prefix(
            coherence_wait.len() as u32,
            |physical| coherence_wait.get((physical / 4) as usize).copied(),
            |_, _| panic!("coherence not completed: no guest writeback"),
        );
        assert_eq!(blocked.read_index, 0);
        assert_eq!(blocked.packets_executed, 0);
        assert_eq!(
            blocked.stalled,
            Some(GpuCommandBlocker::UnsupportedPacket {
                read_index: 0,
                header: coherence_wait[0],
            })
        );
        assert_eq!(
            gpu.read_mmio_bytes(register, 4).unwrap(),
            0x8100_0000_u32.to_be_bytes()
        );

        // Side-effect-free register access does not waive the wait predicate.
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.write_mmio_bytes(register, &0x0100_0000_u32.to_be_bytes())
            .unwrap();
        let unsatisfied = [0xC004_3C00, 3, 0x0A31, 0, 0x0100_0000, 8];
        let paused = gpu.execute_known_pm4_prefix(
            unsatisfied.len() as u32,
            |physical| unsatisfied.get((physical / 4) as usize).copied(),
            |_, _| panic!("failed condition cannot write RPTR"),
        );
        assert_eq!(paused.read_index, 0);
        assert_eq!(
            paused.stalled,
            Some(GpuCommandBlocker::WaitConditionNotMet {
                read_index: 0,
                header: unsatisfied[0],
            })
        );
    }

    #[test]
    fn pm4_event_write_shd_respects_endianness_and_memory_failures() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let ring = [0xC002_5800, 3, 0x0001_0022, 0x0102_0304];
        let mut written = None;
        let progress = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |address, value| {
                written = Some((address, value));
                true
            },
        );
        assert_eq!(written, Some((0x0001_0020, 0x0102_0304)));
        assert_eq!(progress.read_index, 4);
        assert_eq!(progress.event_writes, 1);
        assert_eq!(progress.last_event_initiator, Some(3));

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let rejected = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |_, _| false,
        );
        assert_eq!(rejected.read_index, 0);
        assert_eq!(rejected.event_writes, 0);
        assert_eq!(
            rejected.stalled,
            Some(GpuCommandBlocker::InvalidPhysicalAddress(0x0001_0020))
        );
    }

    #[test]
    fn pm4_event_counter_mode_writes_the_published_vblank_counter() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.set_vblank_counter(0x12);
        // Counter mode ignores the payload word.
        let ring = [0xC002_5800, 0x8000_0003, 0x0001_0020, 5];
        let mut written = Vec::new();
        let progress = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |physical, word| {
                written.push((physical, word));
                true
            },
        );
        assert_eq!(progress.stalled, None);
        assert_eq!(progress.event_writes, 1);
        assert_eq!(
            written[0],
            (0x0001_0020, event_word_for_guest_memory(0x12, 0))
        );
    }

    #[test]
    fn pm4_renderer_failure_preserves_pending_draw_and_read_pointer() {
        struct RejectingRenderer;
        impl GpuDrawBackend for RejectingRenderer {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                Err(GpuDrawBackendError::ResourceUnavailable)
            }
        }
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.set_draw_backend(Some(Arc::new(RejectingRenderer)));
        let ring = [0xC000_3600, 0x0003_0084, 0xC002_5800, 7, 0x1000, 1];
        let progress = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(progress.read_index, 0);
        assert_eq!(progress.packets_executed, 0);
        assert!(progress.pending_draw.is_some());
        assert_eq!(
            progress.stalled,
            Some(GpuCommandBlocker::DrawBackendRejected {
                read_index: 0,
                header: ring[0],
                error: GpuDrawBackendError::ResourceUnavailable,
            })
        );
    }

    #[test]
    fn xsdk_surface_less_point_retires_but_nonzero_pitch_and_copy_stall() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();
        let ring = [
            0xC000_3600,
            0x0001_0081,
            0x0000_2000,
            0x0000_0080,
            0xC000_3600,
            0x0001_0081,
        ];
        gpu.write_mmio_bytes(XENON_GPU_MMIO_BASE + 0x2208 * 4, &4_u32.to_be_bytes())
            .unwrap();
        let writes = std::cell::RefCell::new(Vec::new());
        let progress = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |physical, value| {
                writes.borrow_mut().push((physical, value));
                true
            },
        );
        assert_eq!(progress.surface_less_draws, 1);
        assert_eq!(progress.surface_less_draw_history.len(), 1);
        assert_eq!(progress.surface_less_draw_history[0].read_index, 0);
        assert_eq!(
            progress.surface_less_draw_history[0].surface_info & 0x3fff,
            0
        );
        assert_eq!(progress.surface_less_draw_history[0].mode, 4);
        assert!(!progress.surface_less_draw_history_truncated);
        assert_eq!(progress.read_index, 4);
        assert_eq!(progress.packets_executed, 2);
        assert_eq!(*writes.borrow(), vec![(0x100, 2), (0x100, 4)]);
        assert_eq!(
            progress.stalled,
            Some(GpuCommandBlocker::DrawBackendUnavailable {
                read_index: 4,
                header: 0xC000_3600,
            })
        );
        assert_eq!(progress.pending_draw.unwrap().primitive_type, 1);

        let copy = GuestGpuState::default();
        copy.initialize_ring(0, 12).unwrap();
        copy.write_mmio_bytes(XENON_GPU_MMIO_BASE + 0x2208 * 4, &6_u32.to_be_bytes())
            .unwrap();
        let blocked = copy.execute_known_pm4_prefix(
            2,
            |physical| ring.get((physical / 4) as usize).copied(),
            |_, _| panic!("COPY mode cannot retire without a backend"),
        );
        assert_eq!(blocked.read_index, 0);
        assert_eq!(blocked.surface_less_draws, 0);
        assert!(blocked.surface_less_draw_history.is_empty());
        assert_eq!(
            blocked.stalled,
            Some(GpuCommandBlocker::DrawBackendUnavailable {
                read_index: 0,
                header: 0xC000_3600,
            })
        );
    }

    #[test]
    fn m3_no_surface_proof_is_not_committed_without_rptr_writeback() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();
        gpu.write_mmio_bytes(XENON_GPU_MMIO_BASE + 0x2208 * 4, &4_u32.to_be_bytes())
            .unwrap();
        let ring = [0xC000_3600, 0x0001_0081];
        let outcome = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |_, _| false,
        );
        assert_eq!(outcome.surface_less_draws, 0);
        assert!(outcome.surface_less_draw_history.is_empty());
        assert!(outcome.stalled.is_some());
    }

    #[test]
    fn m3_surface_less_evidence_survives_ring_reset_without_claiming_pixels() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();
        gpu.write_mmio_bytes(XENON_GPU_MMIO_BASE + 0x2208 * 4, &4_u32.to_be_bytes())
            .unwrap();
        let ring = [0xC000_3600, 0x0001_0081];
        let result = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(result.surface_less_draws, 1);
        assert_eq!(result.surface_less_draw_history.len(), 1);
        gpu.initialize_ring(0x10000, 12).unwrap();
        let after = gpu.command_progress();
        assert_eq!(after.surface_less_draws, 1);
        assert_eq!(
            after.surface_less_draw_history,
            result.surface_less_draw_history
        );
        assert_eq!(after.read_index, 0);
    }

    #[test]
    fn pm4_draw_indx_2_parses_auto_index_without_consuming_draw() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        // Xenos TriangleList (4), SourceSelect::kAutoIndex (2),
        // three vertices in the upper 16 bits.
        let ring = [0xC000_3600, 0x0003_0084, 0xC002_5800, 7, 0x1000, 1];
        let progress = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(progress.read_index, 0);
        assert_eq!(progress.packets_executed, 0);
        assert_eq!(
            progress.stalled,
            Some(GpuCommandBlocker::DrawBackendUnavailable {
                read_index: 0,
                header: ring[0],
            })
        );
        assert_eq!(
            progress.pending_draw,
            Some(GpuDrawCommand {
                header_opcode: 0x36,
                raw_initiator: 0x0003_0084,
                primitive_type: 4,
                index_count: 3,
                index_size_bytes: 2,
                major_mode_explicit: false,
                not_end_of_packet: false,
                viz_query_condition: None,
                index_source: GpuDrawIndexSource::AutoIndex,
            })
        );
        // A later fence packet must not run before this draw.
        let retry = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |physical| ring.get((physical / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(retry.read_index, 0);
        assert_eq!(retry.packets_executed, 0);
        assert_eq!(retry.pending_draw, progress.pending_draw);
    }

    #[test]
    fn pm4_draw_indx_dma_and_viz_token_follow_canary_abi() {
        // DMA, 32-bit indices, explicit major mode, four vertices.
        let initiator = 0x0004_0904;
        assert_eq!(
            decode_gpu_draw_packet(0x22, &[0xA5, initiator, 0xA000_4001, 0x4000_0006]),
            Ok(GpuDrawCommand {
                header_opcode: 0x22,
                raw_initiator: initiator,
                primitive_type: 4,
                index_count: 4,
                index_size_bytes: 4,
                major_mode_explicit: true,
                not_end_of_packet: false,
                viz_query_condition: Some(0xA5),
                index_source: GpuDrawIndexSource::Dma {
                    physical_address: 0x4001,
                    length_bytes: 24,
                    endian_mode: 1,
                },
            })
        );
        assert_eq!(
            decode_gpu_draw_packet(0x36, &[0x0003_00C4]),
            Err(GpuDrawDecodeError::ReservedIndexSource)
        );
        assert_eq!(
            decode_gpu_draw_packet(0x36, &[0x0003_0004]),
            Err(GpuDrawDecodeError::MissingDmaArguments)
        );
        assert_eq!(
            decode_gpu_draw_packet(0x22, &[]),
            Err(GpuDrawDecodeError::MissingInitiator)
        );
    }

    #[test]
    fn pm4_ring_wraps_packet_payload_and_pointer_writeback() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let ring_dwords = 8192;
        let mut ring = vec![0_u32; ring_dwords];
        ring[ring_dwords - 1] = 0xC002_5800;
        ring[0] = 7;
        ring[1] = 0x1000;
        ring[2] = 0x1234_5678;
        gpu.command_engine.lock().unwrap().progress.read_index = (ring_dwords - 1) as u32;
        let writes = std::cell::RefCell::new(Vec::new());
        let progress = gpu.execute_known_pm4_prefix(
            3,
            |address| ring.get((address / 4) as usize).copied(),
            |address, value| {
                writes.borrow_mut().push((address, value));
                true
            },
        );
        assert_eq!(progress.read_index, 3);
        assert_eq!(progress.packets_executed, 1);
        assert_eq!(progress.event_writes, 1);
        assert_eq!(progress.stalled, None);
        assert_eq!(*writes.borrow(), vec![(0x1000, 0x7856_3412), (0x10000, 3)]);
    }

    #[test]
    fn pm4_ring_rejects_incomplete_wrapped_packet_before_side_effects() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let ring_dwords = 8192;
        let mut ring = vec![0_u32; ring_dwords];
        ring[ring_dwords - 1] = 0xC002_5800;
        ring[0] = 7;
        gpu.command_engine.lock().unwrap().progress.read_index = (ring_dwords - 1) as u32;
        let progress = gpu.execute_known_pm4_prefix(
            1,
            |address| ring.get((address / 4) as usize).copied(),
            |_, _| panic!("truncated command must not issue a GPU memory write"),
        );
        assert_eq!(progress.read_index, (ring_dwords - 1) as u32);
        assert_eq!(progress.packets_executed, 0);
        assert_eq!(progress.event_writes, 0);
        assert_eq!(
            progress.stalled,
            Some(GpuCommandBlocker::IncompletePacket {
                read_index: (ring_dwords - 1) as u32,
                header: 0xC002_5800,
            })
        );
    }

    #[test]
    fn pm4_executor_updates_read_pointer_but_never_skips_unknown_shader_packets() {
        use std::cell::RefCell;
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let mut ring = vec![0xC011_4800];
        ring.extend([0_u32; 18]);
        ring.extend([0x0000_0800, 0x1234_5678, 0x8000_0000]);
        ring.extend([0xC000_3B00, 0, 0xC000_2B00, 0]);
        let physical_writes = RefCell::new(Vec::new());
        let progress = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |address, value| {
                physical_writes.borrow_mut().push((address, value));
                true
            },
        );
        assert_eq!(progress.read_index, 24);
        assert_eq!(progress.packets_executed, 4);
        assert_eq!(progress.last_invalidation_mask, Some(0));
        assert_eq!(progress.micro_engine_words, 18);
        assert_eq!(
            progress.stalled,
            Some(GpuCommandBlocker::UnsupportedPacket {
                read_index: 24,
                header: 0xC000_2B00,
            })
        );
        assert_eq!(
            gpu.read_mmio_bytes(XENON_GPU_MMIO_BASE + 0x800 * 4, 4),
            Ok(vec![0x12, 0x34, 0x56, 0x78])
        );
        assert_eq!(physical_writes.borrow().last(), Some(&(0x10000, 24)));
        // Retrying cannot jump over the unsupported command or fake a fence.
        let again = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(again.read_index, 24);
        assert_eq!(again.packets_executed, 4);
    }

    #[test]
    fn pm4_im_load_immediate_keeps_real_microcode_without_rendering() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let words = [
            0xC003_2B00,
            0,
            2,
            0xDEAD_BEEF,
            0xABCD_0123,
            0xC002_2B00,
            1,
            1,
            0x1020_3040,
        ];
        let progress = gpu.execute_known_pm4_prefix(
            words.len() as u32,
            |address| words.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(progress.read_index, words.len() as u32);
        assert_eq!(progress.packets_executed, 2);
        assert_eq!(progress.vertex_shader_dwords, 2);
        assert_eq!(progress.pixel_shader_dwords, 1);
        assert_eq!(progress.stalled, None);
        let state = gpu.command_engine.lock().unwrap();
        assert_eq!(**state.active_vertex_shader, [0xDEAD_BEEF, 0xABCD_0123]);
        assert_eq!(**state.active_pixel_shader, [0x1020_3040]);
    }

    #[test]
    fn m2_inventory_records_only_committed_uploads_across_ring_reinitialization() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();
        let ring = [
            0xC003_2B00,
            0,
            2,
            0xDEAD_BEEF,
            0xABCD_0123,
            0xC002_2B00,
            1,
            1,
            0x1020_3040,
        ];
        let writes = std::cell::RefCell::new(Vec::new());
        let completed = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |address, word| {
                writes.borrow_mut().push((address, word));
                true
            },
        );
        assert_eq!(completed.read_index, 9);
        assert_eq!(completed.shader_uploads_total, 2);
        assert!(!completed.shader_uploads_truncated);
        assert_eq!(completed.shader_upload_history.len(), 2);
        assert_eq!(
            completed.shader_upload_history[0].stage,
            GpuShaderStage::Vertex
        );
        assert_eq!(
            completed.shader_upload_history[0].microcode,
            [0xDEAD_BEEF, 0xABCD_0123]
        );
        assert_eq!(completed.shader_upload_history[0].read_index, 0);
        assert_eq!(
            completed.shader_upload_history[1].stage,
            GpuShaderStage::Pixel
        );
        assert_eq!(completed.shader_upload_history[1].microcode, [0x1020_3040]);
        assert_eq!(completed.shader_upload_history[1].read_index, 5);
        assert_eq!(*writes.borrow(), vec![(0x100, 5), (0x100, 9)]);
        gpu.initialize_ring(0x10000, 12).unwrap();
        let after_reset = gpu.command_progress();
        assert_eq!(after_reset.read_index, 0);
        assert_eq!(
            after_reset.shader_upload_history,
            completed.shader_upload_history
        );
        assert_eq!(after_reset.shader_uploads_total, 2);
    }

    #[test]
    fn m2_inventory_never_records_invalid_or_uncommitted_upload() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x100, 6).unwrap();
        let valid = [0xC002_2B00, 1, 1, 0x1020_3040];
        let blocked = gpu.execute_known_pm4_prefix(
            valid.len() as u32,
            |address| valid.get((address / 4) as usize).copied(),
            |_, _| false,
        );
        assert_eq!(blocked.shader_uploads_total, 0);
        assert!(blocked.shader_upload_history.is_empty());
        let invalid = [0xC002_2B00, 2, 1, 0x1020_3040];
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let rejected = gpu.execute_known_pm4_prefix(
            invalid.len() as u32,
            |address| invalid.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(rejected.read_index, 0);
        assert_eq!(rejected.shader_uploads_total, 0);
        assert!(rejected.shader_upload_history.is_empty());
    }

    #[test]
    fn pm4_rejects_invalid_shader_upload_without_advancing() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let words = [0xC002_2B00, 2, 1, 0xABCD_0123];
        let progress = gpu.execute_known_pm4_prefix(
            words.len() as u32,
            |address| words.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(progress.read_index, 0);
        assert_eq!(progress.packets_executed, 0);
        assert_eq!(
            progress.stalled,
            Some(GpuCommandBlocker::InvalidShaderPayload {
                read_index: 0,
                header: words[0],
            })
        );
        assert_eq!(progress.vertex_shader_dwords, 0);
        assert_eq!(progress.pixel_shader_dwords, 0);
    }

    #[test]
    fn pm4_reg_rmw_uses_canary_register_and_immediate_operand_selection() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        for (index, value) in [(0x800_u32, 0xF0F0_u32), (0x801, 0x0FF0), (0x802, 0x1001)] {
            gpu.write_mmio_bytes(XENON_GPU_MMIO_BASE + index * 4, &value.to_be_bytes())
                .unwrap();
        }
        let words = [
            0xC002_2100,
            0xC000_0800,
            0x801,
            0x802,
            0xC002_2100,
            0x800,
            0xFFFF,
            0x0F00,
        ];
        let progress = gpu.execute_known_pm4_prefix(
            words.len() as u32,
            |address| words.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(progress.read_index, words.len() as u32);
        assert_eq!(progress.packets_executed, 2);
        assert_eq!(progress.stalled, None);
        assert_eq!(
            gpu.read_mmio_bytes(XENON_GPU_MMIO_BASE + 0x800 * 4, 4),
            Ok(0x1FF1_u32.to_be_bytes().to_vec())
        );
    }

    #[test]
    fn pm4_decoder_identifies_real_xsdk_packets_without_executing_them() {
        // The first packet of the real homebrew ring is an 18-word ME_INIT.
        let mut words = vec![0xC011_4800];
        words.extend([0_u32; 18]);
        // A two-register type-0 write, type-2 NOP, event fence write,
        // and the indirect buffer packet observed in XSDK.
        words.extend([
            0x0001_0800,
            0x1234_5678,
            0x9ABC_DEF0,
            0x8000_0000,
            0xC002_5800,
            3,
            0x0001_0022,
            1,
            0xC001_3F00,
            0x0002_0000,
            0x70,
        ]);
        let packets = decode_pm4_packets(&words).unwrap();
        assert_eq!(packets.len(), 5);
        assert_eq!(packets[0].payload_dwords, 18);
        assert_eq!(
            packets[0].kind,
            GpuPm4PacketKind::Command {
                opcode: 0x48,
                predicated: false,
            }
        );
        assert_eq!(packets[1].offset_dwords, 19);
        assert_eq!(
            packets[1].kind,
            GpuPm4PacketKind::RegisterWrite {
                base_index: 0x800,
                repeated: false,
            }
        );
        assert_eq!(packets[2].kind, GpuPm4PacketKind::Nop);
        assert_eq!(
            packets[3].kind,
            GpuPm4PacketKind::Command {
                opcode: 0x58,
                predicated: false,
            }
        );
        assert_eq!(packets[3].payload_dwords, 3);
        assert_eq!(
            packets[4].kind,
            GpuPm4PacketKind::Command {
                opcode: 0x3F,
                predicated: false,
            }
        );
    }

    #[test]
    fn pm4_decoder_rejects_partial_packets_without_skipping() {
        assert_eq!(
            decode_pm4_packets(&[0xC002_5800, 3, 0x0001_0022]),
            Err(GpuPm4DecodeError::TruncatedPacket {
                offset_dwords: 0,
                payload_dwords: 3,
                remaining_dwords: 2,
            })
        );
        let packets = decode_pm4_packets(&[0x4000_0001, 11, 22]).unwrap();
        assert_eq!(
            packets[0].kind,
            GpuPm4PacketKind::TwoRegisters {
                first_index: 1,
                second_index: 0,
            }
        );
        assert_eq!(packets[0].payload_dwords, 2);
        assert_eq!(decode_pm4_packets(&[]), Ok(Vec::new()));
    }

    #[test]
    fn mmio_register_bank_is_big_endian_and_zero_initialized() {
        let gpu = GuestGpuState::default();
        assert!(GuestGpuState::intersects_mmio(0x7FC8_07D4, 4));
        assert_eq!(gpu.read_mmio_bytes(0x7FC8_07D4, 4), Ok(vec![0; 4]));
        gpu.write_mmio_bytes(0x7FC8_07D4, &[0x12, 0x34, 0x56, 0x78])
            .unwrap();
        assert_eq!(
            gpu.read_mmio_bytes(0x7FC8_07D4, 4),
            Ok(vec![0x12, 0x34, 0x56, 0x78])
        );
        gpu.write_mmio_bytes(0x7FC8_07D5, &[0xAA, 0xBB]).unwrap();
        assert_eq!(
            gpu.read_mmio_bytes(0x7FC8_07D4, 4),
            Ok(vec![0x12, 0xAA, 0xBB, 0x78])
        );
        assert!(!GuestGpuState::intersects_mmio(0x8200_0000, 4));
        assert_eq!(
            gpu.read_mmio_bytes(0x7FC8_FFFF, 4),
            Err(GpuConfigError::InvalidMmioRange)
        );
    }

    #[test]
    fn recorded_console_boot_viewport_is_not_synthesized_by_gpu_or_ring_setup() {
        // Real Xbox 360 capture: XSDK results/2026-10-10-probe-swap-3/xsdk.log
        // records viewport 0x028001E0 (640x480) while output mode is
        // 1280x720. Canary's ReadRegister(0x1961) returns 0x050002D0.
        // Neither is proof that this Rust instance ran the boot/XAM
        // display-controller initialization sequence.
        const VIEWPORT: u32 = XENON_GPU_MMIO_BASE + 0x1961 * 4;
        const LUT: u32 = XENON_GPU_MMIO_BASE + 0x1928 * 4;
        const FLIP: u32 = XENON_GPU_MMIO_BASE + 0x183B * 4;
        let gpu = GuestGpuState::default();
        assert_eq!(gpu.read_mmio_bytes(VIEWPORT, 4).unwrap(), [0; 4]);
        gpu.initialize_ring(0, 12).unwrap();
        assert_eq!(gpu.read_mmio_bytes(VIEWPORT, 4).unwrap(), [0; 4]);
        assert_eq!(gpu.read_mmio_bytes(LUT, 4).unwrap(), [0; 4]);
        assert_eq!(gpu.read_mmio_bytes(FLIP, 4).unwrap(), [0; 4]);
        // An explicit write of the measured console viewport remains
        // observable, but does not magically start LUT/flip/vblank events.
        gpu.write_mmio_bytes(VIEWPORT, &0x0280_01E0_u32.to_be_bytes())
            .unwrap();
        assert_eq!(
            gpu.read_mmio_bytes(VIEWPORT, 4).unwrap(),
            0x0280_01E0_u32.to_be_bytes()
        );
        assert_ne!(0x0280_01E0_u32, 0x0500_02D0_u32);
        assert_eq!(gpu.read_mmio_bytes(LUT, 4).unwrap(), [0; 4]);
        assert_eq!(gpu.read_mmio_bytes(FLIP, 4).unwrap(), [0; 4]);
        assert_eq!(gpu.snapshot().writeback, None);
    }

    #[test]
    fn xsdk_display_controller_remains_unconfigured_without_guest_or_host_evidence() {
        // The authentic XSDK triangle reads D1MODE_VIEWPORT_SIZE (0x1961)
        // before submitting a render-target draw. An unconfigured controller
        // must not fabricate a 720p display or a GPU render target.
        const VIEWPORT: u32 = XENON_GPU_MMIO_BASE + 0x1961 * 4;
        let gpu = GuestGpuState::default();
        assert_eq!(gpu.read_mmio_bytes(VIEWPORT, 4).unwrap(), [0; 4]);
        gpu.initialize_ring(0, 12).unwrap();
        assert_eq!(gpu.read_mmio_bytes(VIEWPORT, 4).unwrap(), [0; 4]);
        // Positive: an explicit register write is observable byte-for-byte.
        // This does not assert a real display controller exists.
        gpu.write_mmio_bytes(VIEWPORT, &0x0500_02D0_u32.to_be_bytes())
            .unwrap();
        assert_eq!(
            gpu.read_mmio_bytes(VIEWPORT, 4).unwrap(),
            0x0500_02D0_u32.to_be_bytes()
        );
    }

    #[test]
    fn xsdk_display_requires_real_controller_events_not_only_a_viewport() {
        // Upstream XSDK display.c: xsdk_display_open checks viewport 0x1961,
        // then waits for DC_LUT_AUTOFILL bit 1 after writing bit 0.
        // Canary hardcodes viewport 1280x720 on read; that constant is
        // not evidence of an initialized guest display controller.
        let gpu = GuestGpuState::default();
        const VIEWPORT: u32 = XENON_GPU_MMIO_BASE + 0x1961 * 4;
        const LUT_AUTOFILL: u32 = XENON_GPU_MMIO_BASE + 0x1928 * 4;
        const FLIP_CONTROL: u32 = XENON_GPU_MMIO_BASE + 0x183B * 4;
        assert_eq!(gpu.read_mmio_bytes(VIEWPORT, 4).unwrap(), [0; 4]);
        assert_eq!(gpu.read_mmio_bytes(LUT_AUTOFILL, 4).unwrap(), [0; 4]);
        assert_eq!(gpu.read_mmio_bytes(FLIP_CONTROL, 4).unwrap(), [0; 4]);
        // Explicit guest configuration is observable, but not enough to
        // invent the asynchronous hardware completion event.
        gpu.write_mmio_bytes(VIEWPORT, &0x0500_02D0_u32.to_be_bytes())
            .unwrap();
        gpu.write_mmio_bytes(LUT_AUTOFILL, &1_u32.to_be_bytes())
            .unwrap();
        assert_eq!(
            gpu.read_mmio_bytes(VIEWPORT, 4).unwrap(),
            0x0500_02D0_u32.to_be_bytes()
        );
        assert_eq!(
            gpu.read_mmio_bytes(LUT_AUTOFILL, 4).unwrap(),
            1_u32.to_be_bytes()
        );
        assert_eq!(gpu.read_mmio_bytes(FLIP_CONTROL, 4).unwrap(), [0; 4]);
        // If the guest clears the request, no phantom done bit appears.
        gpu.write_mmio_bytes(LUT_AUTOFILL, &0_u32.to_be_bytes())
            .unwrap();
        assert_eq!(gpu.read_mmio_bytes(LUT_AUTOFILL, 4).unwrap(), [0; 4]);
    }

    #[test]
    fn xsdk_display_mmio_observer_records_actual_accesses_without_fake_events() {
        const VIEWPORT: u32 = XENON_GPU_MMIO_BASE + 0x1961 * 4;
        const LUT: u32 = XENON_GPU_MMIO_BASE + 0x1928 * 4;
        let gpu = GuestGpuState::default();
        assert!(gpu.display_mmio_observations().is_empty());
        assert_eq!(gpu.read_mmio_bytes(VIEWPORT, 4), Ok(vec![0; 4]));
        gpu.write_mmio_bytes(LUT, &1_u32.to_be_bytes()).unwrap();
        assert_eq!(
            gpu.read_mmio_bytes(LUT, 4),
            Ok(1_u32.to_be_bytes().to_vec())
        );
        let observations = gpu.display_mmio_observations();
        assert_eq!(observations.len(), 2);
        assert_eq!(
            observations
                .iter()
                .find(|entry| entry.register == 0x1961)
                .copied(),
            Some(DisplayMmioObservation {
                register: 0x1961,
                reads: 1,
                last_read: Some(0),
                ..Default::default()
            })
        );
        assert_eq!(
            observations
                .iter()
                .find(|entry| entry.register == 0x1928)
                .copied(),
            Some(DisplayMmioObservation {
                register: 0x1928,
                reads: 1,
                writes: 1,
                last_read: Some(1),
                last_write: Some(1),
            })
        );
        // Telemetry never raises the done bit or modifies the register bank.
        assert_eq!(
            gpu.read_mmio_bytes(LUT, 4),
            Ok(1_u32.to_be_bytes().to_vec())
        );
        assert_eq!(
            gpu.display_mmio_observations()
                .iter()
                .find(|entry| entry.register == 0x1928)
                .unwrap()
                .reads,
            2
        );
        assert_eq!(gpu.snapshot().ring, None);
        assert_eq!(gpu.snapshot().writeback, None);
    }

    #[test]
    fn xam_scanout_source_observer_requires_real_mmio_writes() {
        let gpu = GuestGpuState::default();
        for index in [0x1844, 0x1848, 0x184D, 0x184E, 0x0A10, 0x0A11] {
            assert_eq!(
                gpu.read_mmio_bytes(XENON_GPU_MMIO_BASE + index * 4, 4)
                    .unwrap(),
                [0; 4]
            );
        }
        let observations = gpu.display_mmio_observations();
        assert_eq!(observations.len(), 6);
        assert!(observations.iter().all(|entry| entry.writes == 0));
        assert!(observations.iter().all(|entry| entry.last_read == Some(0)));
        // Physical XSDK Guide logs describe writes to both register groups.
        // The observer must not conjure those writes from a handoff export.
        gpu.record_video_engine_request("VdInitializeEngines");
        assert!(
            gpu.display_mmio_observations()
                .iter()
                .all(|entry| entry.writes == 0)
        );
        gpu.write_mmio_bytes(XENON_GPU_MMIO_BASE + 0x1848 * 4, &640_u32.to_be_bytes())
            .unwrap();
        let pitch = gpu
            .display_mmio_observations()
            .into_iter()
            .find(|entry| entry.register == 0x1848)
            .unwrap();
        assert_eq!(pitch.writes, 1);
        assert_eq!(pitch.last_write, Some(640));
        assert_eq!(gpu.snapshot().writeback, None);
    }

    #[test]
    fn xsdk_display_mmio_observer_rejects_invalid_ranges_without_side_effects() {
        let gpu = GuestGpuState::default();
        assert_eq!(
            gpu.read_mmio_bytes(XENON_GPU_MMIO_BASE + XENON_GPU_MMIO_SIZE - 1, 4),
            Err(GpuConfigError::InvalidMmioRange)
        );
        assert_eq!(
            gpu.write_mmio_bytes(XENON_GPU_MMIO_BASE + XENON_GPU_MMIO_SIZE - 1, &[1, 2, 3, 4]),
            Err(GpuConfigError::InvalidMmioRange)
        );
        assert!(gpu.display_mmio_observations().is_empty());
    }

    #[test]
    fn video_engine_samples_are_read_only_and_preserve_guest_mmio_telemetry() {
        let gpu = GuestGpuState::default();
        assert!(gpu.video_engine_register_samples().is_empty());
        gpu.record_video_engine_request("VdInitializeEngines");
        assert_eq!(
            gpu.video_engine_register_samples(),
            vec![VideoEngineRegisterSample {
                export: "VdInitializeEngines",
                viewport: 0,
                surface_address: 0,
                surface_pitch: 0,
                lut_autofill: 0,
                flip_control: 0,
            }]
        );
        assert!(gpu.display_mmio_observations().is_empty());

        // Positive control: only explicit register writes alter samples.
        gpu.write_mmio_bytes(
            XENON_GPU_MMIO_BASE + 0x1961 * 4,
            &0x0280_01E0_u32.to_be_bytes(),
        )
        .unwrap();
        gpu.write_mmio_bytes(XENON_GPU_MMIO_BASE + 0x1848 * 4, &640_u32.to_be_bytes())
            .unwrap();
        gpu.record_video_engine_request("VdShutdownEngines");
        let samples = gpu.video_engine_register_samples();
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].viewport, 0);
        assert_eq!(samples[1].viewport, 0x0280_01E0);
        assert_eq!(samples[1].surface_pitch, 640);
        assert_eq!(samples[1].lut_autofill, 0);
        assert_eq!(samples[1].flip_control, 0);
        // Both explicitly written viewport and pitch are now tracked.
        assert_eq!(gpu.display_mmio_observations().len(), 2);
        assert!(
            gpu.display_mmio_observations()
                .iter()
                .all(|entry| entry.writes == 1)
        );
        assert_eq!(gpu.snapshot().ring, None);
        assert_eq!(gpu.snapshot().writeback, None);
    }

    #[test]
    fn display_causal_timeline_records_order_without_creating_boot_state() {
        let gpu = GuestGpuState::default();
        assert!(gpu.display_causal_trace().events.is_empty());
        let viewport = XENON_GPU_MMIO_BASE + 0x1961 * 4;
        assert_eq!(gpu.read_mmio_bytes(viewport, 4), Ok(vec![0; 4]));
        gpu.record_video_engine_request("VdInitializeEngines");
        gpu.write_mmio_bytes(viewport, &0x0280_01E0_u32.to_be_bytes())
            .unwrap();
        gpu.record_video_engine_request("VdShutdownEngines");
        assert_eq!(
            gpu.display_causal_trace(),
            DisplayCausalTrace {
                events: vec![
                    DisplayCausalEvent::Mmio {
                        register: 0x1961,
                        value: 0,
                        write: false,
                    },
                    DisplayCausalEvent::EngineExport("VdInitializeEngines"),
                    DisplayCausalEvent::Mmio {
                        register: 0x1961,
                        value: 0x0280_01E0,
                        write: true,
                    },
                    DisplayCausalEvent::EngineExport("VdShutdownEngines"),
                ],
                truncated: false,
            }
        );
        assert_eq!(
            gpu.read_mmio_bytes(viewport, 4),
            Ok(0x0280_01E0_u32.to_be_bytes().to_vec())
        );
        assert_eq!(gpu.snapshot().writeback, None);
        assert_eq!(gpu.snapshot().ring, None);
    }

    #[test]
    fn pre_title_scanout_baseline_is_zero_without_firmware_and_read_only() {
        let gpu = GuestGpuState::default();
        assert_eq!(gpu.scanout_register_baseline(), [0; 6]);
        assert!(gpu.display_mmio_observations().is_empty());
        assert!(gpu.display_causal_trace().events.is_empty());
        gpu.record_video_engine_request("VdInitializeEngines");
        assert_eq!(gpu.scanout_register_baseline(), [0; 6]);
        assert_eq!(gpu.display_causal_trace().events.len(), 1);
        gpu.write_mmio_bytes(XENON_GPU_MMIO_BASE + 0x1848 * 4, &640_u32.to_be_bytes())
            .unwrap();
        assert_eq!(gpu.scanout_register_baseline(), [0, 0, 640, 0, 0, 0]);
        // A deliberate guest write is not evidence of XAM boot or a valid RT.
        assert_eq!(gpu.snapshot().writeback, None);
    }

    #[test]
    fn display_causal_timeline_bounds_events_and_excludes_invalid_accesses() {
        let gpu = GuestGpuState::default();
        let viewport = XENON_GPU_MMIO_BASE + 0x1961 * 4;
        assert_eq!(
            gpu.read_mmio_bytes(XENON_GPU_MMIO_BASE + XENON_GPU_MMIO_SIZE - 1, 4),
            Err(GpuConfigError::InvalidMmioRange)
        );
        assert!(gpu.display_causal_trace().events.is_empty());
        for _ in 0..(MAX_DISPLAY_CAUSAL_EVENTS + 2) {
            gpu.read_mmio_bytes(viewport, 4).unwrap();
        }
        let trace = gpu.display_causal_trace();
        assert_eq!(trace.events.len(), MAX_DISPLAY_CAUSAL_EVENTS);
        assert!(trace.truncated);
        assert!(trace.events.iter().all(|event| {
            matches!(
                event,
                DisplayCausalEvent::Mmio {
                    register: 0x1961,
                    value: 0,
                    write: false,
                }
            )
        }));
        assert_eq!(
            gpu.display_mmio_observations()
                .iter()
                .find(|entry| entry.register == 0x1961)
                .unwrap()
                .reads,
            (MAX_DISPLAY_CAUSAL_EVENTS + 2) as u64
        );
        assert_eq!(gpu.snapshot().writeback, None);
    }

    #[test]
    fn video_ring_configuration_keeps_physical_pointer_and_size() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        gpu.set_interrupt_callback(7, 0x8234_8000, 0xAABB_CCDD);
        assert_eq!(
            gpu.snapshot().ring,
            Some(GpuRingConfig {
                physical_base: 0,
                size_bytes: 32768,
                size_log2: 12,
            })
        );
        assert_eq!(
            gpu.snapshot().writeback,
            Some(GpuWritebackConfig {
                physical_address: 0x10000,
                block_size_log2: 6,
                update_frequency_dwords: 16,
            })
        );
        assert_eq!(
            gpu.snapshot().interrupt,
            Some(GpuInterruptCallback {
                process_id: 7,
                callback: 0x8234_8000,
                argument: 0xAABB_CCDD,
            })
        );
    }

    #[test]
    fn graphics_interrupt_callback_clear_is_scoped_to_registered_process() {
        let gpu = GuestGpuState::default();
        gpu.set_interrupt_callback(7, 0x8234_8000, 0xAABB_CCDD);
        assert!(!gpu.clear_interrupt_callback_for_process(8));
        assert!(gpu.snapshot().interrupt.is_some());
        assert!(gpu.clear_interrupt_callback_for_process(7));
        assert_eq!(gpu.snapshot().interrupt, None);
        assert!(!gpu.clear_interrupt_callback_for_process(7));
    }

    #[test]
    fn video_rejects_invalid_rings_without_updating_state() {
        let gpu = GuestGpuState::default();
        assert_eq!(
            gpu.initialize_ring(0, 0),
            Err(GpuConfigError::InvalidRingSize)
        );
        assert_eq!(
            gpu.initialize_ring(0x101, 12),
            Err(GpuConfigError::MisalignedRingBase)
        );
        assert_eq!(
            gpu.initialize_ring(0x2002, 12),
            Err(GpuConfigError::MisalignedRingBase)
        );
        assert!(gpu.snapshot().ring.is_none());
    }
    #[test]
    fn pm4_physical_guest_memory_executes_nop_and_causal_rptr_writeback() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let mut space = GuestAddressSpace::new();
        space
            .map(
                GuestAddress(0xA000_0000),
                0x8000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        space
            .map(GuestAddress(0xA001_0000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .write_u32_be(GuestAddress(0xA000_0000), 0xC000_1000)
            .unwrap();
        space.write_u32_be(GuestAddress(0xA000_0004), 0).unwrap();
        space
            .write_u32_be(GuestAddress(0xA001_0000), 0xDEAD_BEEF)
            .unwrap();
        let progress = gpu.execute_known_pm4_prefix_with_physical_memory(
            2,
            &mut GuestPhysicalMemory::new(&mut space),
        );
        assert_eq!(progress.read_index, 2);
        assert_eq!(progress.packets_executed, 1);
        assert_eq!(progress.stalled, None);
        assert_eq!(space.read_u32_be(GuestAddress(0xA001_0000)), Ok(2));
    }

    #[test]
    fn pm4_physical_draw_dispatches_exclusive_context_and_preserves_rptr_on_rejection() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct PhysicalOnly(AtomicUsize);
        impl GpuDrawBackend for PhysicalOnly {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                panic!("physical draw must not use legacy entrypoint");
            }

            #[allow(clippy::too_many_arguments)]
            fn execute_draw_with_physical_memory_and_rptr(
                &self,
                draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
                memory: &mut GuestPhysicalMemory<'_>,
                snapshot: &GuestGpuSnapshot,
                next_read_index: u32,
            ) -> Result<(), GpuDrawBackendError> {
                assert_eq!(next_read_index, 2);
                assert_eq!(draw.header_opcode, 0x36);
                assert_eq!(memory.read_u32_be(0x30000), Ok(0x1122_3344));
                assert_eq!(snapshot.writeback.unwrap().physical_address, 0x10000);
                self.0.fetch_add(1, Ordering::SeqCst);
                Err(GpuDrawBackendError::UnsupportedState)
            }
        }

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let renderer = Arc::new(PhysicalOnly(AtomicUsize::new(0)));
        gpu.set_draw_backend(Some(renderer.clone()));
        let mut space = GuestAddressSpace::new();
        space
            .map(
                GuestAddress(0xA000_0000),
                0x8000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        space
            .map(GuestAddress(0xA001_0000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .map(GuestAddress(0xA003_0000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        for (i, word) in [0xC000_3600_u32, 0x0003_0084].into_iter().enumerate() {
            space
                .write_u32_be(GuestAddress(0xA000_0000 + i as u32 * 4), word)
                .unwrap();
        }
        space
            .write_u32_be(GuestAddress(0xA001_0000), 0xDEAD_BEEF)
            .unwrap();
        space
            .write_u32_be(GuestAddress(0xA003_0000), 0x1122_3344)
            .unwrap();
        let blocked = gpu.execute_known_pm4_prefix_with_physical_memory(
            2,
            &mut GuestPhysicalMemory::new(&mut space),
        );
        assert_eq!(renderer.0.load(Ordering::SeqCst), 1);
        assert_eq!(blocked.read_index, 0);
        assert_eq!(blocked.packets_executed, 0);
        assert!(blocked.pending_draw.is_some());
        assert_eq!(
            blocked.stalled,
            Some(GpuCommandBlocker::DrawBackendRejected {
                read_index: 0,
                header: 0xC000_3600,
                error: GpuDrawBackendError::UnsupportedState,
            })
        );
        assert_eq!(
            space.read_u32_be(GuestAddress(0xA001_0000)),
            Ok(0xDEAD_BEEF)
        );
        assert_eq!(
            space.read_u32_be(GuestAddress(0xA003_0000)),
            Ok(0x1122_3344)
        );
    }

    #[test]
    fn pm4_physical_memory_blocks_side_effects_when_rptr_is_unwritable() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingRenderer(AtomicUsize);
        impl GpuDrawBackend for CountingRenderer {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(())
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
                // Model a completed backend transaction containing the RPTR.
                // Production Vulkan requires color words in the SAME batch.
                memory
                    .write_u32_be_batch_atomic(&[(
                        snapshot.writeback.unwrap().physical_address,
                        next_read_index,
                    )])
                    .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
                self.execute_draw(draw, vertex_microcode, pixel_microcode, indices, registers)
            }
        }

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let renderer = Arc::new(CountingRenderer(AtomicUsize::new(0)));
        gpu.set_draw_backend(Some(renderer.clone()));
        let mut space = GuestAddressSpace::new();
        space
            .map(
                GuestAddress(0xA000_0000),
                0x8000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        for (index, word) in [0xC000_3600_u32, 0x0003_0084].into_iter().enumerate() {
            space
                .write_u32_be(GuestAddress(index as u32 * 4 + 0xA000_0000), word)
                .unwrap();
        }

        for permissions in [None, Some(MemoryPermissions::READ_ONLY)] {
            if let Some(permissions) = permissions {
                space
                    .map(GuestAddress(0xA001_0000), 4, permissions)
                    .unwrap();
            }
            let stalled = gpu.execute_known_pm4_prefix_with_physical_memory(
                2,
                &mut GuestPhysicalMemory::new(&mut space),
            );
            assert_eq!(stalled.read_index, 0);
            assert_eq!(stalled.packets_executed, 0);
            assert_eq!(stalled.pending_draw, None);
            assert_eq!(
                stalled.stalled,
                Some(GpuCommandBlocker::InvalidPhysicalAddress(0x10000))
            );
            assert_eq!(renderer.0.load(Ordering::SeqCst), 0);
        }
        space
            .protect(GuestAddress(0xA001_0000), MemoryPermissions::READ_WRITE)
            .unwrap();
        let completed = gpu.execute_known_pm4_prefix_with_physical_memory(
            2,
            &mut GuestPhysicalMemory::new(&mut space),
        );
        assert_eq!(completed.stalled, None);
        assert_eq!(completed.read_index, 2);
        assert_eq!(renderer.0.load(Ordering::SeqCst), 1);
        assert_eq!(space.read_u32_be(GuestAddress(0xA001_0000)), Ok(2));
    }

    #[test]
    fn pm4_draw_refreshes_rptr_writeback_enabled_during_batch_drain() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;
        use std::cell::RefCell;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct RetiringBackend(AtomicUsize);
        impl GpuDrawBackend for RetiringBackend {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                panic!("physical draw must not use legacy entrypoint");
            }

            #[allow(clippy::too_many_arguments)]
            fn execute_draw_with_physical_memory_and_rptr(
                &self,
                draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
                memory: &mut GuestPhysicalMemory<'_>,
                snapshot: &GuestGpuSnapshot,
                next_read_index: u32,
            ) -> Result<(), GpuDrawBackendError> {
                assert_eq!(draw.header_opcode, 0x36);
                assert_eq!(next_read_index, 2);
                assert_eq!(snapshot.ring.unwrap().physical_base, 0);
                let writeback = snapshot.writeback.unwrap();
                assert_eq!(writeback.physical_address, 0x10000);
                memory
                    .write_u32_be_batch_atomic(&[(writeback.physical_address, next_read_index)])
                    .map_err(|_| GpuDrawBackendError::ResourceUnavailable)?;
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }

            #[allow(clippy::too_many_arguments)]
            fn execute_draw_with_physical_memory(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
                _memory: &mut GuestPhysicalMemory<'_>,
                _snapshot: &GuestGpuSnapshot,
            ) -> Result<(), GpuDrawBackendError> {
                panic!("fresh RPTR writeback snapshot must select atomic retirement path");
            }
        }

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let backend = Arc::new(RetiringBackend(AtomicUsize::new(0)));
        gpu.set_draw_backend(Some(backend.clone()));

        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0xA001_0000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .write_u32_be(GuestAddress(0xA001_0000), 0xDEAD_BEEF)
            .unwrap();
        let mut memory = GuestPhysicalMemory::new(&mut space);
        let context = RefCell::new(&mut memory);
        let mut first_read = true;

        // The batch snapshot is captured before this callback runs. Model the
        // guest enabling RPTR writeback while the already-started ring drain
        // is reading its first packet.
        let progress = gpu.execute_known_pm4_prefix_inner(
            2,
            |address| {
                if first_read {
                    gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
                    first_read = false;
                }
                match address {
                    0 => Some(0xC000_3600),
                    4 => Some(0x0003_0084),
                    _ => None,
                }
            },
            |_, _| true,
            Some(&context),
        );

        assert_eq!(progress.stalled, None);
        assert_eq!(progress.read_index, 2);
        assert_eq!(progress.packets_executed, 1);
        assert_eq!(backend.0.load(Ordering::SeqCst), 1);
        assert_eq!(context.borrow().read_u32_be(0x10000), Ok(2));
    }

    #[test]
    fn physical_draw_legacy_success_never_retires_rptr_without_atomic_contract() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct LegacySuccess(AtomicUsize);
        impl GpuDrawBackend for LegacySuccess {
            fn execute_draw(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
            ) -> Result<(), GpuDrawBackendError> {
                Ok(())
            }
            #[allow(clippy::too_many_arguments)]
            fn execute_draw_with_physical_memory(
                &self,
                _draw: &GpuDrawCommand,
                _vertex_microcode: &[u32],
                _pixel_microcode: &[u32],
                _indices: &[u32],
                _registers: &[u32],
                _memory: &mut GuestPhysicalMemory<'_>,
                _snapshot: &GuestGpuSnapshot,
            ) -> Result<(), GpuDrawBackendError> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }

        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let legacy = Arc::new(LegacySuccess(AtomicUsize::new(0)));
        gpu.set_draw_backend(Some(legacy.clone()));
        let mut space = GuestAddressSpace::new();
        space
            .map(
                GuestAddress(0xA000_0000),
                0x8000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        space
            .map(GuestAddress(0xA001_0000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        for (i, word) in [0xC000_3600_u32, 0x0003_0084].into_iter().enumerate() {
            space
                .write_u32_be(GuestAddress(0xA000_0000 + i as u32 * 4), word)
                .unwrap();
        }
        space
            .write_u32_be(GuestAddress(0xA001_0000), 0xFEED_CAFE)
            .unwrap();
        let result = gpu.execute_known_pm4_prefix_with_physical_memory(
            2,
            &mut GuestPhysicalMemory::new(&mut space),
        );
        assert_eq!(legacy.0.load(Ordering::SeqCst), 0);
        assert_eq!(result.read_index, 0);
        assert_eq!(result.packets_executed, 0);
        assert!(result.pending_draw.is_some());
        assert_eq!(
            result.stalled,
            Some(GpuCommandBlocker::DrawBackendRejected {
                read_index: 0,
                header: 0xC000_3600,
                error: GpuDrawBackendError::UnsupportedState,
            })
        );
        assert_eq!(
            space.read_u32_be(GuestAddress(0xA001_0000)),
            Ok(0xFEED_CAFE)
        );
    }

    #[test]
    fn pm4_physical_guest_memory_never_signals_rptr_after_unverified_draw() {
        use crate::address_space::{GuestAddressSpace, MemoryPermissions};
        use crate::memory::GuestAddress;
        use crate::physical_memory::GuestPhysicalMemory;
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let mut space = GuestAddressSpace::new();
        space
            .map(
                GuestAddress(0xA000_0000),
                0x8000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        space
            .map(GuestAddress(0xA001_0000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        for (index, word) in [0xC000_3600_u32, 0x0003_0084, 0xC002_5800, 7, 0x1000, 1]
            .into_iter()
            .enumerate()
        {
            space
                .write_u32_be(GuestAddress(0xA000_0000 + index as u32 * 4), word)
                .unwrap();
        }
        space
            .write_u32_be(GuestAddress(0xA001_0000), 0xDEAD_BEEF)
            .unwrap();
        let blocked = gpu.execute_known_pm4_prefix_with_physical_memory(
            6,
            &mut GuestPhysicalMemory::new(&mut space),
        );
        assert_eq!(blocked.read_index, 0);
        assert_eq!(blocked.packets_executed, 0);
        assert_eq!(blocked.event_writes, 0);
        assert!(blocked.pending_draw.is_some());
        assert_eq!(
            space.read_u32_be(GuestAddress(0xA001_0000)),
            Ok(0xDEAD_BEEF)
        );
        let retried = gpu.execute_known_pm4_prefix_with_physical_memory(
            6,
            &mut GuestPhysicalMemory::new(&mut space),
        );
        assert_eq!(retried.read_index, 0);
        assert_eq!(
            space.read_u32_be(GuestAddress(0xA001_0000)),
            Ok(0xDEAD_BEEF)
        );
    }

    #[test]
    fn ring_initialization_validates_physical_aperture_and_hardware_alignment() {
        let gpu = GuestGpuState::default();
        // CP_RB_BASE carries address bits [31:2], so 4-byte alignment is
        // sufficient; the base need not be aligned to the ring capacity.
        gpu.initialize_ring(0x1000, 12).unwrap();
        assert_eq!(gpu.snapshot().ring.unwrap().size_bytes, 32 * 1024);

        assert_eq!(
            gpu.initialize_ring(0x1002, 12),
            Err(GpuConfigError::MisalignedRingBase)
        );
        assert_eq!(
            gpu.initialize_ring(0x1FFF_9000, 12),
            Err(GpuConfigError::InvalidRingRange)
        );
        assert_eq!(gpu.snapshot().ring.unwrap().physical_base, 0x1000);
    }

    #[test]
    fn rptr_writeback_configuration_validates_address_and_block_without_mutating_state() {
        let gpu = GuestGpuState::default();
        assert_eq!(gpu.enable_read_pointer_writeback(0x1000, 6), Ok(()));
        let original = gpu.snapshot().writeback;
        assert_eq!(
            gpu.enable_read_pointer_writeback(0x1002, 6),
            Err(GpuConfigError::InvalidWritebackAddress)
        );
        assert_eq!(
            gpu.enable_read_pointer_writeback(
                crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE - 2,
                6
            ),
            Err(GpuConfigError::InvalidWritebackAddress)
        );
        assert_eq!(
            gpu.enable_read_pointer_writeback(
                crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE - 4,
                6
            ),
            Ok(())
        );
        assert_eq!(
            gpu.enable_read_pointer_writeback(0x2000, 20),
            Err(GpuConfigError::InvalidWritebackBlock)
        );
        assert_eq!(
            gpu.enable_read_pointer_writeback(0x2000, 0),
            Err(GpuConfigError::InvalidWritebackBlock)
        );
        assert_eq!(
            gpu.snapshot().writeback.unwrap().physical_address,
            crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE - 4
        );
        // The rejected address/block calls above never overwrite a valid
        // configuration; the last valid call intentionally does.
        assert_ne!(gpu.snapshot().writeback, original);
    }

    #[test]
    fn rptr_writeback_block_size_matches_xenia_frequency_conversion() {
        let gpu = GuestGpuState::default();
        gpu.enable_read_pointer_writeback(0x1000, 6).unwrap();
        let config = gpu.snapshot().writeback.unwrap();
        assert_eq!(config.block_size_log2, 6);
        assert_eq!(config.update_frequency_dwords, 16);
        gpu.enable_read_pointer_writeback(0x1000, 19).unwrap();
        assert_eq!(
            gpu.snapshot().writeback.unwrap().update_frequency_dwords,
            (1_u32 << 19) >> 2
        );
    }

    #[test]
    fn indirect_segment_cursor_counts_only_consumed_packets_and_stops_at_draw() {
        let base = 0x20_000;
        let words = [
            0x8000_0000_u32, // NOP before draw
            0xC000_3600,     // DRAW_INDX, one argument
            0x0003_0084,     // auto-index draw
            0x8000_0000,     // NOP after draw, not part of this segment
        ];
        let mut reads = Vec::new();
        let mut read = |address: u32| {
            reads.push(address);
            let offset = address.checked_sub(base)? as usize;
            words.get(offset / 4).copied()
        };
        let registers = vec![0; XENON_GPU_REGISTER_COUNT];
        let segment =
            prepare_indirect_list(base, words.len() as u32, 0, &mut read, &registers, &[], &[])
                .expect("well-formed indirect segment");
        drop(read);

        assert_eq!(segment.packets, 2);
        assert_eq!(segment.next_offset, 3);
        assert!(segment.pending_draw.is_some());
        assert_eq!(reads, vec![base, base + 4, base + 8]);
    }

    #[test]
    fn indirect_segment_cursor_resumes_at_requested_dword() {
        let base = 0x20_000;
        let words = [0x8000_0000_u32, 0x8000_0000];
        let mut read = |address: u32| {
            let offset = address.checked_sub(base)? as usize;
            words.get(offset / 4).copied()
        };
        let registers = vec![0; XENON_GPU_REGISTER_COUNT];
        let segment =
            prepare_indirect_list(base, words.len() as u32, 1, &mut read, &registers, &[], &[])
                .expect("remaining NOP segment");

        assert_eq!(segment.packets, 1);
        assert_eq!(segment.next_offset, 2);
        assert!(segment.pending_draw.is_none());
    }

    #[test]
    fn guest_physical_cpu_write_trace_keeps_guest_pc_and_physical_address() {
        let gpu = GuestGpuState::default();
        gpu.record_guest_physical_cpu_write(0x8200_0000, 0xA000_4100, &[0xFF]);
        assert_eq!(gpu.guest_physical_cpu_write_trace().writes, 0);
        gpu.enable_guest_physical_cpu_write_trace();
        gpu.record_guest_physical_cpu_write(0x8200_1234, 0xA000_4200, &[0x12, 0x34, 0x56, 0x78]);
        gpu.record_guest_physical_cpu_write(0x8200_5678, 0x8200_1000, &[0xAA, 0xBB]);

        let trace = gpu.guest_physical_cpu_write_trace();
        assert_eq!(trace.writes, 1);
        assert_eq!(trace.bytes, 4);
        assert_eq!(trace.samples.len(), 1);
        assert_eq!(trace.samples[0].instruction_pc, 0x8200_1234);
        assert_eq!(trace.samples[0].physical_address, 0x4200);
        assert_eq!(trace.samples[0].byte_length, 4);
    }
}
