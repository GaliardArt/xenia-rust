//! General Vulkan renderer for titles: persistent render targets, a full shader translator and
//! texture/pipeline caches. The proven per-draw paths in [`crate::gpu_draw_bridge`] stay the
//! default; this one is opt-in and approximates where they would refuse:
//!
//! * every surface is rendered with one sample per pixel, whatever its guest MSAA mode;
//! * EDRAM is a set of images keyed by base, pitch, samples and format; what a tile holds moves
//!   between them when another surface uses it (see [`edram`]);
//! * resolves stay on the GPU (as in Canary's default configuration): guest memory is not
//!   written, and a texture fetch from a resolved address samples the resolved image;
//! * memory export and tessellation are ignored.

pub mod backend;
mod blocks;
mod compiler;
mod device;
mod edram;
mod geometry;
pub mod texture;
mod timings;
pub mod translator;

use crate::shader::ShaderStage;
use ash::vk;
use ash::vk::Handle;
use compiler::{Finished, ShaderFiles, Workers};
use device::{Buffer, Frame, Gpu, GpuResult, Image, ImageRequest, Readback, first_layer, whole};
use edram::Edram;
use geometry::{Geometry, KEPT_BYTES, Place};
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use texture::{Conversion, Dimension, TextureKey};
use translator::{FetchDimension, TextureSlot, TranslateError, TranslatedShader, VertexMode};
use xenia_core::GuestSwapFrame;
use xenia_core::fast_hash::{FastHasher, FastMap, FastSet, content_hash};
use xenia_core::gpu::{GpuDrawCommand, GpuDrawIndexSource, GpuSwapRequest, decode_gpu_indices};

const FRAMES: usize = 2;
const SPARE_IMAGES: usize = 24;
const RESOLVE_USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::SAMPLED.as_raw()
        | vk::ImageUsageFlags::TRANSFER_DST.as_raw()
        | vk::ImageUsageFlags::TRANSFER_SRC.as_raw(),
);
/// Where in `Renderer::memory` the data that stays begins: behind the uploads of the frames.
const KEPT_BASE: u64 = FRAMES as u64 * device::UPLOAD_BYTES;
const EDRAM_TILES: u32 = 2048;
const STEADY_FRAMES: u32 = 8;
/// The shaders' `System` block: what comes before its slots, and with all of them.
const SYSTEM_FIXED: usize = 64;
const SLOT_WORDS: usize = 12;
const SYSTEM_WORDS: usize = SYSTEM_FIXED + 48 * SLOT_WORDS;
const MAX_TARGET_HEIGHT: u32 = 2048;
/// The host viewport, in pixels, of every draw whatever its targets are. Titles draw a surface
/// first to depth alone and then to color, and compare depths for equality: were the viewport as
/// large as the targets, it would differ between the two, and so would the rounding of the
/// positions. A power of two scales without rounding at all. The scissor keeps to the targets.
const VIEWPORT: u32 = 8192;

mod register {
    pub const RB_SURFACE_INFO: usize = 0x2000;
    pub const RB_COLOR_INFO: [usize; 4] = [0x2001, 0x2003, 0x2004, 0x2005];
    pub const RB_DEPTH_INFO: usize = 0x2002;
    pub const PA_SC_WINDOW_OFFSET: usize = 0x2080;
    pub const PA_SC_WINDOW_SCISSOR_TL: usize = 0x2081;
    pub const PA_SC_WINDOW_SCISSOR_BR: usize = 0x2082;
    pub const VGT_INDX_OFFSET: usize = 0x2102;
    pub const VGT_MULTI_PRIM_IB_RESET_INDX: usize = 0x2103;
    pub const RB_COLOR_MASK: usize = 0x2104;
    pub const RB_BLEND_RED: usize = 0x2105;
    pub const RB_STENCILREFMASK_BF: usize = 0x210C;
    pub const RB_STENCILREFMASK: usize = 0x210D;
    pub const RB_ALPHA_REF: usize = 0x210E;
    pub const PA_CL_VPORT_XSCALE: usize = 0x210F;
    pub const SQ_PROGRAM_CNTL: usize = 0x2180;
    pub const SQ_CONTEXT_MISC: usize = 0x2181;
    pub const RB_DEPTHCONTROL: usize = 0x2200;
    pub const RB_BLENDCONTROL: [usize; 4] = [0x2201, 0x2209, 0x220A, 0x220B];
    pub const RB_COLORCONTROL: usize = 0x2202;
    pub const PA_CL_CLIP_CNTL: usize = 0x2204;
    pub const PA_SU_SC_MODE_CNTL: usize = 0x2205;
    pub const PA_CL_VTE_CNTL: usize = 0x2206;
    pub const RB_MODECONTROL: usize = 0x2208;
    pub const PA_SU_POINT_SIZE: usize = 0x2280;
    pub const PA_SU_VTX_CNTL: usize = 0x2302;
    pub const RB_COPY_CONTROL: usize = 0x2318;
    pub const RB_COPY_DEST_BASE: usize = 0x2319;
    pub const RB_COPY_DEST_PITCH: usize = 0x231A;
    pub const RB_COPY_DEST_INFO: usize = 0x231B;
    pub const RB_DEPTH_CLEAR: usize = 0x231D;
    pub const RB_COLOR_CLEAR: usize = 0x231E;
    pub const RB_COLOR_CLEAR_LO: usize = 0x231F;
    pub const PA_SU_POLY_OFFSET_FRONT_SCALE: usize = 0x2380;
    pub const VERTEX_CONSTANTS: usize = 0x4000;
    pub const PIXEL_CONSTANTS: usize = 0x4400;
    pub const FETCH_CONSTANTS: usize = 0x4800;
    pub const BOOL_CONSTANTS: usize = 0x4900;
    pub const LOOP_CONSTANTS: usize = 0x4908;
}
use register as reg;

/// Guest physical memory as the renderer needs it: copies bytes, returns how many were mapped.
pub trait GuestBytes {
    /// Copies guest memory from a physical address on; returns how many bytes were there.
    fn read(&self, address: u32, out: &mut [u8]) -> usize;

    /// Hash of a range, or of the part of it that is there.
    fn hash(&self, address: u32, length: u32) -> u64 {
        let mut bytes = vec![0; length as usize];
        let count = self.read(address, &mut bytes);
        content_hash(&bytes[..count])
    }

    /// These bytes will be asked for soon.
    fn expect(&self, _address: u32, _length: u32) {}
}

pub type ReadMemory<'a> = &'a dyn GuestBytes;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct TargetKey {
    base: u32,
    pitch: u32,
    samples: u32,
    /// `None` for depth/stencil.
    color: Option<u8>,
}

struct Resolved {
    image: Image,
    /// Guest format of the destination.
    format: u8,
    swap_red_blue: bool,
    /// 2^exponent the guest applies on resolve; applied when sampling instead.
    scale: f32,
    fingerprint: u64,
    /// Frame that last compared the fingerprint with the memory.
    checked_frame: u64,
    generation: u64,
    /// The same depth as the words in guest memory, for titles that sample it as 8_8_8_8.
    raw: Option<Image>,
    /// Copies with the exact size a fetch constant asks for.
    sized: FastMap<(u32, u32), (Image, u64)>,
}

struct CachedTexture {
    image: Image,
    swizzle: [u8; 4],
    fingerprint: u64,
    /// The brief one.
    samples: u64,
    checked_frame: u64,
    /// For how many frames in a row nothing has changed.
    steady: u32,
    used_frame: u64,
    bytes: u64,
}

struct Shader {
    /// `None` until a worker has made it.
    module: Option<vk::ShaderModule>,
    info: Arc<TranslatedShader>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SamplerKey {
    clamp: [u8; 3],
    mag: u8,
    min: u8,
    mip: u8,
    aniso: u8,
    max_level: u8,
    min_level: u8,
    white_border: bool,
}

type ShaderKey = (u64, ShaderStage2, VertexMode);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PipelineKey {
    vertex: (u64, VertexMode),
    pixel: Option<u64>,
    class: u8,
    colors: [Option<vk::Format>; 4],
    depth: bool,
    blend: [u32; 4],
    mask: u32,
    depth_clamp: bool,
}

struct Layout {
    pipeline: vk::PipelineLayout,
    textures: [vk::DescriptorSetLayout; 2],
}

#[derive(Clone, PartialEq, Eq)]
struct Pass {
    colors: [Option<TargetKey>; 4],
    depth: Option<TargetKey>,
    width: u32,
    height: u32,
}

/// Counters for diagnostics (`XENIA_RENDER_STATS=1` prints them every 60 swaps).
#[derive(Default)]
struct Stats {
    draws: u64,
    resolves: u64,
    skipped: FastMap<&'static str, u64>,
    uploads: u64,
    system_bytes: u64,
    constant_bytes: u64,
    vertex_bytes: u64,
    index_bytes: u64,
}

/// Constants the GPU has already in this frame, and where.
#[derive(Default)]
struct Constants {
    runs: Vec<(u16, u16)>,
    words: Vec<u32>,
    offset: Option<u64>,
}

/// What a draw needs to know about its indices once the GPU has them.
#[derive(Clone, Copy)]
struct IndexList {
    class: u8,
    count: u32,
    low: u32,
    high: u32,
}

/// The index list last found at a guest address.
struct KnownIndices {
    key: (u64, u64),
    list: IndexList,
    /// Frame of the last comparison, and for how many the indices have been the same.
    checked: u64,
    steady: u32,
}

/// Everything the dynamic state of a draw is made from.
#[derive(Clone, Copy, PartialEq, Eq)]
struct DrawState {
    scissor: vk::Rect2D,
    class: u8,
    indexed: bool,
    raster: u32,
    depth: u32,
    stencil: [u32; 2],
    bias: [u32; 2],
    blend: [u32; 4],
}

pub struct Renderer {
    gpu: Gpu,
    frames: Vec<Frame>,
    current: usize,
    frame_number: u64,
    recording: bool,
    pass: Option<Pass>,
    targets: FastMap<TargetKey, Image>,
    /// Whether each depth surface was last used with floating-point depth.
    float_depths: FastMap<TargetKey, bool>,
    edram: Edram,
    textures: FastMap<TextureKey, CachedTexture>,
    texture_bytes: u64,
    resolved: FastMap<u32, Resolved>,
    /// Where the title reads resolved depth as its plain words; only those resolves make them.
    raw_depths: FastSet<u32>,
    generation: u64,
    /// 1x1 black: 2D, 3D, cube.
    fallback: Vec<Image>,
    samplers: FastMap<SamplerKey, vk::Sampler>,
    shaders: FastMap<ShaderKey, Option<Shader>>,
    pipelines: FastMap<PipelineKey, Option<vk::Pipeline>>,
    workers: Workers,
    shader_files: ShaderFiles,
    new_shaders: Finished<(ShaderKey, Result<vk::ShaderModule, TranslateError>)>,
    new_pipelines: Finished<(PipelineKey, Option<vk::Pipeline>)>,
    system_layout: vk::DescriptorSetLayout,
    layouts: FastMap<(usize, usize), Layout>,
    /// What draws read: the uploads of each frame, copied to the GPU's own memory ahead of them,
    /// and the vertices and indices that stay. Shaders fetch vertices again and again, which is
    /// slow across the bus.
    memory: Buffer,
    geometry: Geometry,
    /// Copies of the frame's uploads to where they stay.
    kept_copies: Vec<vk::BufferCopy>,
    /// Per bank: the constants last uploaded in this frame.
    constants: [Constants; 2],
    /// Index lists by the content they were made from, as in [`Geometry`].
    index_lists: FastMap<(u64, u64), IndexList>,
    /// By address, kind and restart index.
    index_sources: FastMap<(u32, u64, u64), KnownIndices>,
    /// Whether `index_bytes` holds the indices of the draw at hand.
    index_loaded: bool,
    /// Room for the shaders' `System` block.
    system: Vec<u32>,
    /// The guest's indices of the present draw.
    index_bytes: Vec<u8>,
    /// Descriptor sets of this frame by the views and samplers in them.
    texture_sets: FastMap<Vec<u64>, [vk::DescriptorSet; 2]>,
    /// What the present command buffer was last told.
    bound: Option<(vk::Pipeline, DrawState)>,
    /// Per stage: the last shader looked up.
    last_shaders: [Option<(Vec<u32>, u64)>; 2],
    stats: Stats,
    print_stats: bool,
    timings: Option<timings::Timings>,
    scratch: Vec<u8>,
    /// Room that every draw uses anew: its vertex ranges (fetch constant, address, start, length,
    /// endianness), its textures by stage, and the key of its descriptor sets.
    ranges: Vec<(u8, u32, u32, u32, u32)>,
    bound_textures: [Vec<(vk::ImageView, vk::Sampler)>; 2],
    set_key: Vec<u64>,
    /// The guest's picture on its way to the host.
    picture: Option<Image>,
    /// Images for resolved surfaces that nothing uses at the moment. Titles resolve surfaces of
    /// different sizes to the same place in every frame.
    spare: Vec<Image>,
    /// Holds depth texels on their way to a color image.
    depth_buffer: Buffer,
    capture: Option<Capture>,
    /// The latest guest frame to have left the GPU, until a swap hands it over.
    finished: Option<GuestSwapFrame>,
}

/// `XENIA_RENDER_CAPTURE=frame,directory`: logs every draw and resolve of one frame to
/// `log.txt`, with the shaders, and saves what each resolve produced. Without a number it is the
/// frame that begins once the directory holds a file named `now`.
struct Capture {
    frame: Option<u64>,
    directory: std::path::PathBuf,
    log: String,
    images: Vec<(String, Buffer, (u32, u32))>,
}

impl TargetKey {
    fn is_wide(self) -> bool {
        matches!(self.color, Some(5 | 7 | 15))
    }

    fn sample_shift(self) -> (u32, u32) {
        (u32::from(self.samples == 2), u32::from(self.samples != 0))
    }

    /// EDRAM tiles (80x16 samples of 32 bits) in one row of the surface.
    fn row_tiles(self) -> u32 {
        ((self.pitch << self.sample_shift().0).div_ceil(80) << u32::from(self.is_wide())).max(1)
    }
}

impl Capture {
    fn from_environment() -> Option<Self> {
        let value = std::env::var("XENIA_RENDER_CAPTURE").ok()?;
        let (frame, directory) = value.split_once(',')?;
        Some(Self {
            frame: match frame {
                "" => None,
                frame => Some(frame.parse().ok()?),
            },
            directory: directory.into(),
            log: String::new(),
            images: Vec::new(),
        })
    }
}

/// `ShaderStage` as a hash key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ShaderStage2 {
    Vertex,
    Pixel,
}

/// A cheap content check of guest ranges: everything if small, spread samples if large; only a
/// few of them if `brief`.
fn fingerprint(ranges: &[(u32, u32)], read: ReadMemory<'_>, brief: bool) -> u64 {
    let (size, count) = if brief { (64, 8) } else { (128, 96) };
    let mut hash = 0_u64;
    let mut add = |part: u64| {
        hash = (hash ^ part)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .rotate_left(29)
    };
    for &(address, length) in ranges {
        if length <= size * count {
            add(read.hash(address, length));
        } else {
            let step = (length - size) / (count - 1);
            let samples = (0..count).map(|sample| (address + sample * step) & !15);
            samples.clone().for_each(|at| read.expect(at, size));
            samples.for_each(|at| add(read.hash(at, size)));
        }
    }
    hash
}

/// Opaque RGBA pixels whose colors are the components of `texels` that `swizzle` names (4 = zero,
/// 5 = one).
fn select_components(texels: &[u8], swizzle: [u8; 4]) -> Vec<u8> {
    let mut fixed = 0xFF00_0000_u32;
    // Per output byte: the texel's byte, or 0x80 for none.
    let mut order = [0x80_u8; 4];
    for (component, select) in swizzle[..3].iter().enumerate() {
        match select {
            0..=3 => order[component] = *select,
            5 => fixed |= 0xFF << (8 * component),
            _ => {}
        }
    }
    let mut pixels = Vec::with_capacity(texels.len());
    let mut done = 0;
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor has AVX2.
        unsafe { shuffle_pixels(texels, order, fixed, &mut pixels) };
        done = pixels.len();
    }
    for texel in texels[done..].chunks_exact(4) {
        let picked = order.map(|at| texel.get(usize::from(at)).copied().unwrap_or(0));
        pixels.extend_from_slice(&(u32::from_le_bytes(picked) | fixed).to_le_bytes());
    }
    pixels
}

/// As much of [`select_components`] as fits whole blocks of eight pixels.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn shuffle_pixels(texels: &[u8], order: [u8; 4], fixed: u32, pixels: &mut Vec<u8>) {
    use std::arch::x86_64::*;
    let blocks = texels.len() / 32;
    pixels.reserve(blocks * 32);
    let lane: [u8; 16] = std::array::from_fn(|at| match order[at % 4] {
        0x80 => 0x80,
        from => from + (at as u8 & !3),
    });
    // SAFETY: loads stay inside `lane` and `texels`; stores inside the room just reserved, all of
    // which is written before the length says so.
    unsafe {
        let order = _mm256_broadcastsi128_si256(_mm_loadu_si128(lane.as_ptr().cast()));
        let fixed = _mm256_set1_epi32(fixed as i32);
        for block in 0..blocks {
            let source = _mm256_loadu_si256(texels.as_ptr().add(block * 32).cast());
            let picked = _mm256_or_si256(_mm256_shuffle_epi8(source, order), fixed);
            _mm256_storeu_si256(pixels.as_mut_ptr().add(block * 32).cast(), picked);
        }
        pixels.set_len(blocks * 32);
    }
}

/// Hash of a few places all over a range, to notice that something else is there now.
fn sample_hash(address: u32, length: u32, read: ReadMemory<'_>) -> u64 {
    const SAMPLES: u64 = 24;
    const SIZE: u32 = 32;
    let last = u64::from(length.saturating_sub(SIZE));
    let samples = (0..SAMPLES).map(|index| address + ((last * index / (SAMPLES - 1)) as u32 & !3));
    let size = SIZE.min(length);
    samples.clone().for_each(|at| read.expect(at, size));
    samples.fold(0, |hash, at| {
        let sample = read.hash(at, size);
        (hash ^ sample)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .rotate_left(29)
    })
}

fn sign_extend(value: u32, bits: u32) -> i32 {
    ((value << (32 - bits)) as i32) >> (32 - bits)
}

/// Render target format without its gamma and blending variants.
fn storage_format(format: u32) -> u8 {
    match format & 0xF {
        1 => 0,
        10 => 2,
        12 => 3,
        other => other as u8,
    }
}

fn color_format(format: u8) -> vk::Format {
    match format {
        2 => vk::Format::A2B10G10R10_UNORM_PACK32,
        4 | 6 => vk::Format::R16G16_SFLOAT,
        3 | 5 | 7 => vk::Format::R16G16B16A16_SFLOAT,
        14 => vk::Format::R32_SFLOAT,
        15 => vk::Format::R32G32_SFLOAT,
        _ => vk::Format::R8G8B8A8_UNORM,
    }
}

fn float_7e3(value: u32) -> f32 {
    let (exponent, mantissa) = (value >> 7 & 7, value & 0x7F);
    if exponent == 0 {
        mantissa as f32 / 128.0 / 4.0
    } else {
        (1.0 + mantissa as f32 / 128.0) * f32::from(exponent as u16).exp2() / 8.0
    }
}

fn component_swizzle(select: u8) -> vk::ComponentSwizzle {
    match select {
        0 => vk::ComponentSwizzle::R,
        1 => vk::ComponentSwizzle::G,
        2 => vk::ComponentSwizzle::B,
        3 => vk::ComponentSwizzle::A,
        5 => vk::ComponentSwizzle::ONE,
        _ => vk::ComponentSwizzle::ZERO,
    }
}

fn mapping(swizzle: [u8; 4]) -> vk::ComponentMapping {
    vk::ComponentMapping {
        r: component_swizzle(swizzle[0]),
        g: component_swizzle(swizzle[1]),
        b: component_swizzle(swizzle[2]),
        a: component_swizzle(swizzle[3]),
    }
}

const IDENTITY: [u8; 4] = [0, 1, 2, 3];

/// Triangle, line or point indices after decomposing strips, fans and quads.
/// The index that ends a strip or fan, where the title uses one.
fn restart_index(command: &GpuDrawCommand, registers: &[u32]) -> Option<u32> {
    let index = registers[reg::VGT_MULTI_PRIM_IB_RESET_INDX];
    (registers[reg::PA_SU_SC_MODE_CNTL] >> 21 & 1 != 0).then_some(
        if command.index_size_bytes == 2 {
            index & 0xFFFF
        } else {
            index
        },
    )
}

/// The primitive class and host index list of a draw, from the `indices` given with it, from the
/// `bytes` read from guest memory, or counted up.
fn decode_indices(
    command: &GpuDrawCommand,
    indices: &[u32],
    registers: &[u32],
    bytes: &[u8],
) -> Option<(u8, Vec<u32>)> {
    let made;
    let indices = match command.index_source {
        _ if !indices.is_empty() => indices,
        GpuDrawIndexSource::Dma { endian_mode, .. } => {
            made = decode_gpu_indices(bytes, u32::from(command.index_size_bytes), endian_mode);
            &made
        }
        GpuDrawIndexSource::AutoIndex => {
            made = (0..u32::from(command.index_count)).collect();
            &made
        }
        GpuDrawIndexSource::Immediate => return None,
    };
    let (class, list) = list_indices(
        command.primitive_type,
        indices,
        restart_index(command, registers),
    )?;
    Some((class, list.into_owned()))
}

fn list_indices(
    primitive: u8,
    indices: &[u32],
    reset: Option<u32>,
) -> Option<(u8, Cow<'_, [u32]>)> {
    // Lists, most of what titles draw, are taken as they are.
    let listed = match primitive {
        1 => Some((0, indices.len())),
        2 => Some((1, indices.len() & !1)),
        4 | 8 => Some((2, indices.len() / 3 * 3)),
        _ => None,
    };
    if let Some((class, count)) = listed {
        return Some((class, Cow::Borrowed(&indices[..count])));
    }
    let mut out = Vec::with_capacity(indices.len() * 3);
    let runs = |index: &u32| Some(*index) == reset;
    match primitive {
        3 | 12 => {
            for run in indices.split(runs) {
                for pair in run.windows(2) {
                    out.extend_from_slice(pair);
                }
                if primitive == 12 && run.len() > 2 {
                    out.extend_from_slice(&[run[run.len() - 1], run[0]]);
                }
            }
        }
        5 => {
            for run in indices.split(runs).filter(|run| run.len() > 2) {
                for pair in run[1..].windows(2) {
                    out.extend_from_slice(&[run[0], pair[0], pair[1]]);
                }
            }
        }
        6 => {
            for run in indices.split(runs) {
                for (at, triangle) in run.windows(3).enumerate() {
                    let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
                    out.extend_from_slice(&if at % 2 == 0 { [a, b, c] } else { [b, a, c] });
                }
            }
        }
        13 => {
            for quad in indices.chunks_exact(4) {
                out.extend_from_slice(&[quad[0], quad[1], quad[2], quad[0], quad[2], quad[3]]);
            }
        }
        14 => {
            for run in indices.split(runs).filter(|run| run.len() > 3) {
                for at in (0..run.len() - 3).step_by(2) {
                    let [a, b, c, d] = [run[at], run[at + 1], run[at + 2], run[at + 3]];
                    out.extend_from_slice(&[a, b, d, a, d, c]);
                }
            }
        }
        _ => return None,
    }
    let class = match primitive {
        3 | 12 => 1,
        _ => 2,
    };
    Some((class, Cow::Owned(out)))
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        let gpu = Gpu::new()?;
        let failed = |error: vk::Result| format!("renderer setup: {error}");
        let mut frames = Vec::new();
        for _ in 0..FRAMES {
            frames.push(
                gpu.frame(frames.len() as u64 * device::UPLOAD_BYTES)
                    .map_err(failed)?,
            );
        }
        let timings = timings::Timings::from_environment(&gpu, FRAMES).map_err(failed)?;
        let kinds = [
            vk::ImageViewType::TYPE_2D,
            vk::ImageViewType::TYPE_3D,
            vk::ImageViewType::CUBE,
        ];
        let mut fallback = Vec::new();
        for kind in kinds {
            fallback.push(
                gpu.image(&ImageRequest {
                    format: vk::Format::R8G8B8A8_UNORM,
                    width: 1,
                    height: 1,
                    depth: 1,
                    kind,
                    levels: 1,
                    usage: vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
                })
                .map_err(failed)?,
            );
        }
        let stages = vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT;
        let binding = |index, kind| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(index)
                .descriptor_type(kind)
                .descriptor_count(1)
                .stage_flags(stages)
        };
        let dynamic = vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC;
        let bindings = [
            binding(0, dynamic),
            binding(1, dynamic),
            binding(2, dynamic),
            binding(3, vk::DescriptorType::STORAGE_BUFFER),
        ];
        // SAFETY: a live device and a borrowed binding array.
        let system_layout = unsafe {
            gpu.device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )
        }
        .map_err(failed)?;
        let memory = gpu
            .local_buffer(
                KEPT_BASE + KEPT_BYTES,
                vk::BufferUsageFlags::UNIFORM_BUFFER
                    | vk::BufferUsageFlags::STORAGE_BUFFER
                    | vk::BufferUsageFlags::INDEX_BUFFER
                    | vk::BufferUsageFlags::TRANSFER_DST,
            )
            .map_err(failed)?;
        let depth_buffer = gpu
            .buffer(
                32 << 20,
                vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
                false,
            )
            .map_err(failed)?;
        let edram = Edram::new(&gpu)?;
        let mut renderer = Self {
            depth_buffer,
            gpu,
            frames,
            current: 0,
            frame_number: 0,
            recording: false,
            pass: None,
            targets: FastMap::default(),
            float_depths: FastMap::default(),
            edram,
            textures: FastMap::default(),
            texture_bytes: 0,
            resolved: FastMap::default(),
            raw_depths: FastSet::default(),
            generation: 0,
            fallback,
            samplers: FastMap::default(),
            shaders: FastMap::default(),
            pipelines: FastMap::default(),
            workers: Workers::new(),
            shader_files: ShaderFiles::new(),
            new_shaders: Finished::new(),
            new_pipelines: Finished::new(),
            system_layout,
            layouts: FastMap::default(),
            memory,
            geometry: Geometry::new(KEPT_BASE),
            kept_copies: Vec::new(),
            constants: Default::default(),
            index_lists: FastMap::default(),
            index_sources: FastMap::default(),
            index_loaded: false,
            system: Vec::new(),
            index_bytes: Vec::new(),
            texture_sets: FastMap::default(),
            bound: None,
            last_shaders: [None, None],
            stats: Stats::default(),
            timings,
            print_stats: std::env::var_os("XENIA_RENDER_STATS").is_some(),
            picture: None,
            spare: Vec::new(),
            scratch: Vec::new(),
            ranges: Vec::new(),
            bound_textures: Default::default(),
            set_key: Vec::new(),
            capture: Capture::from_environment(),
            finished: None,
        };
        renderer.begin().map_err(failed)?;
        for index in 0..3 {
            let (image, format) = (
                renderer.fallback[index].image,
                renderer.fallback[index].format,
            );
            renderer.clear_new(image, format);
        }
        Ok(renderer)
    }

    pub fn device_name(&self) -> &str {
        &self.gpu.name
    }

    fn draws(&self) -> vk::CommandBuffer {
        self.frames[self.current].draws
    }

    fn begin(&mut self) -> GpuResult<()> {
        if self.recording {
            return Ok(());
        }
        let device = &self.gpu.device;
        let frame = &mut self.frames[self.current];
        // SAFETY: the frame's previous submission has completed before its objects are reset.
        unsafe {
            if frame.submitted {
                xenia_core::stall::watch("wait for GPU", 0, || {
                    device.wait_for_fences(&[frame.fence], true, u64::MAX)
                })?;
                device.reset_fences(&[frame.fence])?;
                frame.submitted = false;
            }
        }
        self.collect(self.current);
        let device = &self.gpu.device;
        let frame = &mut self.frames[self.current];
        // SAFETY: as above, the frame's objects are idle.
        unsafe {
            device.reset_command_pool(frame.pool, vk::CommandPoolResetFlags::empty())?;
            device
                .reset_descriptor_pool(frame.descriptors, vk::DescriptorPoolResetFlags::empty())?;
            let once = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device.begin_command_buffer(frame.uploads, &once)?;
            device.begin_command_buffer(frame.draws, &once)?;
        }
        for image in std::mem::take(&mut frame.garbage) {
            if image.usage == RESOLVE_USAGE {
                self.spare.push(image);
            } else {
                self.gpu.destroy_image(image);
            }
        }
        // The oldest go first.
        for image in self
            .spare
            .drain(..self.spare.len().saturating_sub(SPARE_IMAGES))
        {
            self.gpu.destroy_image(image);
        }
        (frame.used, frame.sets, frame.images) = (0, 2, 0);
        if let Some(timings) = &mut self.timings {
            timings.begin(&self.gpu, self.current, frame.uploads);
            timings.mark(&self.gpu, self.current, frame.uploads, "uploads".to_owned());
        }
        frame.edram_set = self.edram.frame_set(&self.gpu, frame)?;
        let layouts = [self.system_layout];
        // SAFETY: the pool was reset above; the buffer infos cover live ranges of `upload`.
        unsafe {
            frame.system_set = device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(frame.descriptors)
                    .set_layouts(&layouts),
            )?[0];
            let info = |range| {
                [vk::DescriptorBufferInfo::default()
                    .buffer(self.memory.buffer)
                    .offset(0)
                    .range(range)]
            };
            let (system, constants, guest) = (
                info(SYSTEM_WORDS as u64 * 4),
                info(4096),
                info(vk::WHOLE_SIZE),
            );
            let write = |binding, kind, info| {
                vk::WriteDescriptorSet::default()
                    .dst_set(frame.system_set)
                    .dst_binding(binding)
                    .descriptor_type(kind)
                    .buffer_info(info)
            };
            let dynamic = vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC;
            device.update_descriptor_sets(
                &[
                    write(0, dynamic, &system),
                    write(1, dynamic, &constants),
                    write(2, dynamic, &constants),
                    write(3, vk::DescriptorType::STORAGE_BUFFER, &guest),
                ],
                &[],
            );
        }
        if self.geometry.begin() {
            // SAFETY: nothing is being recorded that uses what was kept.
            unsafe { self.gpu.device.device_wait_idle()? };
        }
        self.mark(|| "other".to_owned());
        for bank in &mut self.constants {
            bank.offset = None;
        }
        self.texture_sets.clear();
        self.bound = None;
        self.recording = true;
        Ok(())
    }

    /// Submits what was recorded and moves on to the next frame's resources.
    fn submit(&mut self) -> GpuResult<()> {
        if !self.recording {
            return Ok(());
        }
        self.end_pass();
        self.mark(|| "end".to_owned());
        let frame = &self.frames[self.current];
        if frame.used != 0 {
            self.kept_copies.push(
                vk::BufferCopy::default()
                    .dst_offset(frame.base)
                    .size(frame.used),
            );
            // SAFETY: both buffers are larger; the commands run ahead of every draw.
            unsafe {
                self.gpu.device.cmd_copy_buffer(
                    frame.uploads,
                    frame.upload.buffer,
                    self.memory.buffer,
                    &self.kept_copies,
                );
            }
            self.kept_copies.clear();
            self.barrier(frame.uploads);
        }
        let device = &self.gpu.device;
        let frame = &mut self.frames[self.current];
        // SAFETY: both command buffers are in the recording state and outside a pass.
        unsafe {
            device.end_command_buffer(frame.uploads)?;
            device.end_command_buffer(frame.draws)?;
            let buffers = [frame.uploads, frame.draws];
            let submit = vk::SubmitInfo::default().command_buffers(&buffers);
            device.queue_submit(self.gpu.queue, &[submit], frame.fence)?;
        }
        frame.submitted = true;
        self.recording = false;
        self.current = (self.current + 1) % FRAMES;
        Ok(())
    }

    fn barrier(&self, commands: vk::CommandBuffer) {
        let barrier = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
        let all = vk::PipelineStageFlags::ALL_COMMANDS;
        // SAFETY: recording command buffer, outside a pass.
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(
                commands,
                all,
                all,
                vk::DependencyFlags::empty(),
                &barrier,
                &[],
                &[],
            );
        }
    }

    fn transition(
        &self,
        commands: vk::CommandBuffer,
        image: vk::Image,
        format: vk::Format,
        from: vk::ImageLayout,
        to: vk::ImageLayout,
    ) {
        let barrier = [vk::ImageMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
            .old_layout(from)
            .new_layout(to)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(whole(format))];
        let all = vk::PipelineStageFlags::ALL_COMMANDS;
        // SAFETY: recording command buffer, outside a pass.
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(
                commands,
                all,
                all,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &barrier,
            );
        }
    }

    /// Moves a new image to the general layout and zeroes it, ahead of this frame's draws.
    fn clear_new(&self, image: vk::Image, format: vk::Format) {
        let commands = self.frames[self.current].uploads;
        let general = vk::ImageLayout::GENERAL;
        self.transition(commands, image, format, vk::ImageLayout::UNDEFINED, general);
        let range = [whole(format)];
        // SAFETY: the image was just moved to the general layout and allows transfers.
        unsafe {
            if format == vk::Format::D32_SFLOAT_S8_UINT {
                self.gpu.device.cmd_clear_depth_stencil_image(
                    commands,
                    image,
                    general,
                    &vk::ClearDepthStencilValue::default(),
                    &range,
                );
            } else {
                self.gpu.device.cmd_clear_color_image(
                    commands,
                    image,
                    general,
                    &vk::ClearColorValue::default(),
                    &range,
                );
            }
        }
        self.barrier(commands);
    }

    fn end_pass(&mut self) {
        if self.pass.take().is_some() {
            let commands = self.draws();
            // SAFETY: a rendering pass is active in this command buffer.
            unsafe { self.gpu.device.cmd_end_rendering(commands) };
            self.barrier(commands);
            self.mark(|| "other".to_owned());
        }
    }

    /// Names the GPU work recorded from here on, for `XENIA_RENDER_GPU_TIMES`.
    fn mark(&mut self, label: impl FnOnce() -> String) {
        if let Some(timings) = &mut self.timings {
            let commands = self.frames[self.current].draws;
            timings.mark(&self.gpu, self.current, commands, label());
        }
    }

    fn discard(&mut self, image: Image) {
        self.frames[self.current].garbage.push(image);
    }

    // ----- Render targets -------------------------------------------------------------------

    fn target_key(registers: &[u32], color: Option<usize>) -> TargetKey {
        let surface = registers[reg::RB_SURFACE_INFO];
        let (base, format) = match color {
            Some(index) => {
                let info = registers[reg::RB_COLOR_INFO[index]];
                (info & 0xFFF, Some(storage_format(info >> 16)))
            }
            None => (registers[reg::RB_DEPTH_INFO] & 0xFFF, None),
        };
        TargetKey {
            base: base % EDRAM_TILES,
            pitch: (surface & 0x3FFF).max(1),
            samples: (surface >> 16 & 3).min(2),
            color: format,
        }
    }

    /// Creates the image of `key` if needed.
    fn target(&mut self, key: TargetKey) -> GpuResult<()> {
        if !self.targets.contains_key(&key) {
            let rows = (EDRAM_TILES - key.base).div_ceil(key.row_tiles());
            let height = ((rows * 16) >> u32::from(key.samples != 0)).clamp(16, MAX_TARGET_HEIGHT);
            let usage = if key.color.is_some() {
                vk::ImageUsageFlags::COLOR_ATTACHMENT
            } else {
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
            };
            let format = key
                .color
                .map_or(vk::Format::D32_SFLOAT_S8_UINT, color_format);
            let image = self.gpu.image(&ImageRequest {
                format,
                width: key.pitch.next_multiple_of(8),
                height,
                depth: 1,
                kind: vk::ImageViewType::TYPE_2D,
                levels: 1,
                usage: usage
                    | vk::ImageUsageFlags::TRANSFER_SRC
                    | vk::ImageUsageFlags::TRANSFER_DST
                    | vk::ImageUsageFlags::SAMPLED,
            })?;
            self.clear_new(image.image, format);
            self.targets.insert(key, image);
        }
        Ok(())
    }

    /// Gives the surfaces of one operation the EDRAM under pixel rows `rows`, bringing what other
    /// surfaces left there, unless the operation `overwrites` all of it. Their images exist already.
    fn claim(
        &mut self,
        keys: &[TargetKey],
        rows: (u32, u32),
        registers: &[u32],
        overwrites: bool,
    ) -> GpuResult<()> {
        let mut taken = Vec::new();
        for key in keys {
            if key.color.is_none() {
                let float = registers[reg::RB_DEPTH_INFO] >> 16 & 1 != 0;
                self.float_depths.insert(*key, float);
            }
            // A scissor may reach past the surface, into the next one of the same draw.
            let limit = keys
                .iter()
                .map(|other| other.base)
                .filter(|base| *base > key.base)
                .min()
                .unwrap_or(EDRAM_TILES);
            let moves = self.edram.claim(*key, rows, limit, &mut taken, overwrites);
            if moves.is_empty() {
                continue;
            }
            for step in moves {
                if self.capturing() {
                    self.capture_line(&format!("move {step:?} to {key:?}"));
                }
                // Fixed-point formats have no clear value here; their contents still move.
                if let Some(word) = step.fill.filter(|_| !matches!(key.color, Some(4 | 5))) {
                    self.fill_tiles(*key, step.to_tiles, word)?;
                    continue;
                }
                self.end_pass();
                self.mark(|| {
                    let (from, tiles) = (step.from, step.to_tiles);
                    format!("move {from:?} to {key:?}: {} tiles", tiles.1 - tiles.0)
                });
                if !self.frames[self.current].has_room(4096) {
                    self.submit()?;
                    self.begin()?;
                }
                let float = |key: &TargetKey| self.float_depths.get(key).copied().unwrap_or(false);
                let (from_float, to_float) = (float(&step.from), float(key));
                let frame = &mut self.frames[self.current];
                let from = &self.targets[&step.from];
                self.edram.store(
                    &self.gpu,
                    frame,
                    step.from,
                    from,
                    step.from_tiles,
                    from_float,
                );
                let to = &self.targets[key];
                self.edram
                    .load(&self.gpu, frame, *key, to, step.to_tiles, to_float);
            }
        }
        Ok(())
    }

    /// Clears tiles of a surface to what guest memory full of `word` means there.
    fn fill_tiles(&mut self, key: TargetKey, tiles: (u32, u32), word: u32) -> GpuResult<()> {
        let image = &self.targets[&key];
        let rectangles: Vec<_> = Edram::regions(key, tiles, image)
            .into_iter()
            .map(|(_, rect)| vk::ClearRect {
                rect,
                base_array_layer: 0,
                layer_count: 1,
            })
            .collect();
        if rectangles.is_empty() {
            return Ok(());
        }
        let (width, height) = (image.width, image.height);
        let clear = if let Some(format) = key.color {
            vk::ClearAttachment {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                color_attachment: 0,
                clear_value: vk::ClearValue {
                    color: vk::ClearColorValue {
                        float32: clear_color(format, word, word),
                    },
                },
            }
        } else {
            let float = self.float_depths.get(&key).copied().unwrap_or(false);
            depth_clear(word, float)
        };
        self.begin_pass(Pass {
            colors: [key.color.map(|_| key), None, None, None],
            depth: key.color.is_none().then_some(key),
            width,
            height,
        })?;
        // SAFETY: a pass with exactly this attachment is active; the rectangles are inside.
        unsafe {
            self.gpu
                .device
                .cmd_clear_attachments(self.draws(), &[clear], &rectangles);
        }
        Ok(())
    }

    /// Copies a rectangle between general-layout color images, converting the format.
    fn blit(
        &self,
        from: &Image,
        to: &Image,
        source: (u32, u32),
        destination: (u32, u32),
        extent: (u32, u32),
    ) {
        let commands = self.draws();
        let corner = |(x, y): (u32, u32), z| vk::Offset3D {
            x: x as i32,
            y: y as i32,
            z,
        };
        let layer = first_layer(vk::ImageAspectFlags::COLOR);
        let region = [vk::ImageBlit {
            src_subresource: layer,
            src_offsets: [
                corner(source, 0),
                corner((source.0 + extent.0, source.1 + extent.1), 1),
            ],
            dst_subresource: layer,
            dst_offsets: [
                corner(destination, 0),
                corner((destination.0 + extent.0, destination.1 + extent.1), 1),
            ],
        }];
        let general = vk::ImageLayout::GENERAL;
        // SAFETY: callers keep the rectangle inside both images and ended the pass.
        unsafe {
            self.gpu.device.cmd_blit_image(
                commands,
                from.image,
                general,
                to.image,
                general,
                &region,
                vk::Filter::NEAREST,
            );
        }
        self.barrier(commands);
    }

    fn begin_pass(&mut self, pass: Pass) -> GpuResult<()> {
        if self.pass.as_ref() == Some(&pass) {
            return Ok(());
        }
        self.end_pass();
        let identity = mapping(IDENTITY);
        let mut views = [vk::ImageView::null(); 5];
        for (slot, key) in pass.colors.iter().chain([&pass.depth]).enumerate() {
            if let Some(image) = key.and_then(|key| self.targets.get_mut(&key)) {
                views[slot] = self.gpu.view(image, identity)?;
            }
        }
        let attachment = |view| {
            vk::RenderingAttachmentInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::GENERAL)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)
        };
        let count = pass
            .colors
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |last| last + 1);
        let colors: Vec<_> = views[..count]
            .iter()
            .map(|view| attachment(*view))
            .collect();
        let depth = attachment(views[4]);
        let mut info = vk::RenderingInfo::default()
            .render_area(vk::Rect2D {
                offset: vk::Offset2D::default(),
                extent: vk::Extent2D {
                    width: pass.width,
                    height: pass.height,
                },
            })
            .layer_count(1)
            .color_attachments(&colors);
        if pass.depth.is_some() {
            info = info.depth_attachment(&depth).stencil_attachment(&depth);
        }
        // SAFETY: attachments are live general-layout images at least as large as the area.
        unsafe { self.gpu.device.cmd_begin_rendering(self.draws(), &info) };
        self.mark(|| {
            let colors: Vec<_> = pass.colors.iter().flatten().collect();
            format!(
                "pass {}x{} colors={colors:?} depth={:?}",
                pass.width,
                pass.height,
                pass.depth.map(|key| key.base)
            )
        });
        self.pass = Some(pass);
        Ok(())
    }

    // ----- Shaders and pipelines ------------------------------------------------------------

    /// Translates and compiles on first use; returns the cache key, or `None` if it failed.
    fn shader(
        &mut self,
        stage: ShaderStage,
        microcode: &[u32],
        mode: VertexMode,
    ) -> Option<(u64, ShaderStage2, VertexMode)> {
        let kind = match stage {
            ShaderStage::Vertex => ShaderStage2::Vertex,
            ShaderStage::Pixel => ShaderStage2::Pixel,
        };
        // Often the shader of the draw before.
        let last = &mut self.last_shaders[usize::from(stage == ShaderStage::Pixel)];
        let hash = match last {
            Some((words, hash)) if words == microcode => *hash,
            _ => {
                let mut hasher = FastHasher::default();
                microcode.hash(&mut hasher);
                let hash = hasher.finish();
                *last = Some((microcode.to_vec(), hash));
                hash
            }
        };
        let key = (hash, kind, mode);
        self.take_compiled();
        if !self.shaders.contains_key(&key) {
            let shader = match translator::translate(stage, microcode, mode) {
                Ok(info) => {
                    let module = self
                        .shader_files
                        .load(&info.wgsl)
                        .and_then(|spirv| compiler::module(&self.gpu.device, &spirv));
                    let info = Arc::new(info);
                    if module.is_none() {
                        let (device, files) = (self.gpu.device.clone(), self.shader_files.clone());
                        let (sender, info) = (self.new_shaders.sender(), Arc::clone(&info));
                        self.workers.run(move || {
                            let module = compiler::build(&device, &files, &info.wgsl);
                            let _ = sender.send((key, module));
                        });
                    }
                    Some(Shader { module, info })
                }
                Err(error) => {
                    eprintln!("renderer: {stage:?} shader {:016x}: {error:?}", key.0);
                    None
                }
            };
            self.shaders.insert(key, shader);
        }
        self.shaders[&key].is_some().then_some(key)
    }

    /// Puts what the workers have made into the tables.
    fn take_compiled(&mut self) {
        while let Some((key, module)) = self.new_shaders.take() {
            match module {
                Ok(module) => {
                    if let Some(Some(shader)) = self.shaders.get_mut(&key) {
                        shader.module = Some(module);
                    }
                }
                Err(error) => {
                    eprintln!("renderer: shader {:016x}: {error:?}", key.0);
                    self.shaders.insert(key, None);
                }
            }
        }
        while let Some((key, pipeline)) = self.new_pipelines.take() {
            self.pipelines.insert(key, pipeline);
        }
    }

    fn layout(&mut self, counts: (usize, usize)) -> GpuResult<()> {
        if self.layouts.contains_key(&counts) {
            return Ok(());
        }
        let device = &self.gpu.device;
        let set = |count: usize| {
            let bindings: Vec<_> = (0..count * 2)
                .map(|index| {
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(index as u32)
                        .descriptor_type(if index % 2 == 0 {
                            vk::DescriptorType::SAMPLED_IMAGE
                        } else {
                            vk::DescriptorType::SAMPLER
                        })
                        .descriptor_count(1)
                        .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
                })
                .collect();
            // SAFETY: a live device and a borrowed binding array.
            unsafe {
                device.create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                    None,
                )
            }
        };
        let textures = [set(counts.0)?, set(counts.1)?];
        let sets = [self.system_layout, textures[0], textures[1]];
        // SAFETY: the set layouts were just created on this device.
        let pipeline = unsafe {
            device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().set_layouts(&sets),
                None,
            )?
        };
        self.layouts.insert(counts, Layout { pipeline, textures });
        Ok(())
    }

    /// `None` while its parts are being made, or if that failed.
    fn pipeline(&mut self, key: PipelineKey, layout: vk::PipelineLayout) -> Option<vk::Pipeline> {
        if let Some(pipeline) = self.pipelines.get(&key) {
            return *pipeline;
        }
        let vertex = self.shaders[&(key.vertex.0, ShaderStage2::Vertex, key.vertex.1)]
            .as_ref()?
            .module?;
        let pixel = match key.pixel {
            Some(pixel) => Some(
                self.shaders[&(pixel, ShaderStage2::Pixel, VertexMode::Indexed)]
                    .as_ref()?
                    .module?,
            ),
            None => None,
        };
        // Even asking the driver for what it has from an earlier run can take tens of milliseconds.
        let (device, sender) = (self.gpu.device.clone(), self.new_pipelines.sender());
        self.workers.run(move || {
            let made = create_pipeline(&device, &key, vertex, pixel, layout);
            if let Err(error) = made {
                eprintln!("renderer: pipeline creation failed: {error}");
            }
            let _ = sender.send((key, made.ok()));
        });
        self.pipelines.insert(key, None);
        None
    }

    // ----- Textures -------------------------------------------------------------------------

    fn sampler(
        &mut self,
        words: &[u32; 6],
        slot: &TextureSlot,
        levels: u32,
    ) -> GpuResult<vk::Sampler> {
        let choose = |instruction: u8, constant: u32| {
            if instruction == 3 {
                constant as u8
            } else {
                instruction
            }
        };
        let aniso = if slot.aniso_filter == 7 {
            (words[3] >> 25 & 7) as u8
        } else {
            slot.aniso_filter
        };
        let mip = choose(slot.mip_filter, words[3] >> 23 & 3);
        let key = SamplerKey {
            clamp: [
                (words[0] >> 10 & 7) as u8,
                (words[0] >> 13 & 7) as u8,
                (words[0] >> 16 & 7) as u8,
            ],
            mag: choose(slot.mag_filter, words[3] >> 19 & 3),
            min: choose(slot.min_filter, words[3] >> 21 & 3),
            mip,
            aniso,
            max_level: if mip == 2 { 0 } else { (levels - 1) as u8 },
            min_level: (words[4] >> 2 & 0xF).min(levels - 1) as u8,
            white_border: words[5] & 3 == 1,
        };
        if let Some(sampler) = self.samplers.get(&key) {
            return Ok(*sampler);
        }
        let clamp = |mode| match mode {
            0 => vk::SamplerAddressMode::REPEAT,
            1 => vk::SamplerAddressMode::MIRRORED_REPEAT,
            3 | 5 | 7 => vk::SamplerAddressMode::MIRROR_CLAMP_TO_EDGE,
            6 => vk::SamplerAddressMode::CLAMP_TO_BORDER,
            _ => vk::SamplerAddressMode::CLAMP_TO_EDGE,
        };
        let filter = |mode| {
            if mode == 1 {
                vk::Filter::LINEAR
            } else {
                vk::Filter::NEAREST
            }
        };
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(filter(key.mag))
            .min_filter(filter(key.min))
            .mipmap_mode(if mip == 1 {
                vk::SamplerMipmapMode::LINEAR
            } else {
                vk::SamplerMipmapMode::NEAREST
            })
            .address_mode_u(clamp(key.clamp[0]))
            .address_mode_v(clamp(key.clamp[1]))
            .address_mode_w(clamp(key.clamp[2]))
            .anisotropy_enable((2..=5).contains(&key.aniso) && key.min == 1)
            .max_anisotropy(f32::from(1_u16 << key.aniso.clamp(1, 5) >> 1))
            .min_lod(f32::from(key.min_level))
            .max_lod(f32::from(key.max_level) + 0.25)
            .border_color(if key.white_border {
                vk::BorderColor::FLOAT_OPAQUE_WHITE
            } else {
                vk::BorderColor::FLOAT_TRANSPARENT_BLACK
            });
        // SAFETY: plain creation on a live device with supported features.
        let sampler = unsafe { self.gpu.device.create_sampler(&info, None)? };
        self.samplers.insert(key, sampler);
        Ok(sampler)
    }

    /// Uploads a texture ahead of this frame's draws.
    fn load_texture(
        &mut self,
        key: &TextureKey,
        read: ReadMemory<'_>,
    ) -> GpuResult<Option<CachedTexture>> {
        // Before the data itself: what changes meanwhile is then loaded again.
        let ranges = texture::memory_ranges(key);
        let hash = |brief| fingerprint(&ranges, read, brief);
        let (fingerprint, samples) = (hash(false), hash(true));
        let Some(host) = texture::host_format(key.format, key.signed) else {
            *self.stats.skipped.entry("texture-format").or_default() += 1;
            return Ok(None);
        };
        let mut staging = std::mem::take(&mut self.scratch);
        staging.clear();
        let levels = texture::load(key, &host, &|at, out| read.read(at, out), &mut staging);
        if !self.frames[self.current].has_room(staging.len() as u64) {
            self.scratch = staging;
            return Ok(None);
        }
        let image = self.gpu.image(&ImageRequest {
            format: host.format,
            width: key.width,
            height: key.height,
            depth: key.depth,
            kind: match key.dimension {
                Dimension::D2 => vk::ImageViewType::TYPE_2D,
                Dimension::D3 => vk::ImageViewType::TYPE_3D,
                Dimension::Cube => vk::ImageViewType::CUBE,
            },
            levels: key.levels,
            usage: vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_DST
                | vk::ImageUsageFlags::TRANSFER_SRC,
        })?;
        let (offset, target) = self.frames[self.current].reserve(staging.len(), 16);
        target.copy_from_slice(&staging);
        let expanded = matches!(host.conversion, Conversion::Dxt3Alpha | Conversion::Ctx1);
        let regions: Vec<_> = levels
            .iter()
            .enumerate()
            .map(|(index, level)| {
                let size = |value: u32| (value >> index).max(1);
                let volume = key.dimension == Dimension::D3;
                vk::BufferImageCopy {
                    buffer_offset: offset + level.offset as u64,
                    buffer_row_length: if expanded { level.width } else { 0 },
                    buffer_image_height: if expanded { level.height } else { 0 },
                    image_subresource: vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: index as u32,
                        base_array_layer: 0,
                        layer_count: if volume { 1 } else { level.depth },
                    },
                    image_offset: vk::Offset3D::default(),
                    image_extent: vk::Extent3D {
                        width: size(key.width),
                        height: size(key.height),
                        depth: if volume { level.depth } else { 1 },
                    },
                }
            })
            .collect();
        let commands = self.frames[self.current].uploads;
        let general = vk::ImageLayout::GENERAL;
        let undefined = vk::ImageLayout::UNDEFINED;
        self.transition(commands, image.image, host.format, undefined, general);
        // SAFETY: the regions describe `levels`, which fit the staging range and the image.
        unsafe {
            self.gpu.device.cmd_copy_buffer_to_image(
                commands,
                self.frames[self.current].upload.buffer,
                image.image,
                general,
                &regions,
            );
        }
        self.barrier(commands);
        self.stats.uploads += 1;
        let bytes = staging.len() as u64;
        self.scratch = staging;
        Ok(Some(CachedTexture {
            image,
            swizzle: host.swizzle,
            fingerprint,
            samples,
            checked_frame: self.frame_number,
            steady: 0,
            used_frame: self.frame_number,
            bytes,
        }))
    }

    /// The view a fetch constant selects, its data-component mapping and an extra scale.
    fn texture_view(
        &mut self,
        words: &[u32; 6],
        dimension: FetchDimension,
        read: ReadMemory<'_>,
    ) -> GpuResult<Option<(vk::ImageView, u32, bool, f32)>> {
        let Some(key) = texture::decode_fetch(words) else {
            return Ok(None);
        };
        let compatible = matches!(
            (dimension, key.dimension),
            (FetchDimension::D2, Dimension::D2)
                | (FetchDimension::D3, Dimension::D3)
                | (FetchDimension::Cube, Dimension::Cube)
        );
        if !compatible {
            return Ok(None);
        }
        let guest: [u8; 4] = std::array::from_fn(|index| (words[3] >> (1 + 3 * index) & 7) as u8);
        let compose = |data: [u8; 4]| -> [u8; 4] {
            guest.map(|select| match select {
                0..=3 => data[usize::from(select)],
                other => other,
            })
        };
        if key.dimension == Dimension::D2 {
            let frame = self.frame_number;
            if let Some(resolved) = self.resolved.get_mut(&key.base)
                && resolved.checked_frame != frame
            {
                resolved.checked_frame = frame;
                let range = resolved_range(key.base, &resolved.image, resolved.format);
                if fingerprint(&[range], read, false) != resolved.fingerprint {
                    // The CPU reused the memory for something else.
                    let resolved = self.resolved.remove(&key.base).expect("just found");
                    self.discard_resolved(resolved);
                }
            }
            if self.resolved.contains_key(&key.base) {
                return self.resolved_view(&key, compose);
            }
        }
        let frame = self.frame_number;
        let cached = self.textures.get_mut(&key);
        let stale = match cached {
            Some(cached) => {
                cached.used_frame = frame;
                if cached.checked_frame == frame {
                    false
                } else {
                    cached.checked_frame = frame;
                    let ranges = texture::memory_ranges(&key);
                    // What has not changed for long is mostly looked at in a few places.
                    let brief = cached.steady >= STEADY_FRAMES
                        && (frame ^ u64::from(key.base >> 12)) % STEADY_FRAMES as u64 != 0;
                    let same = if brief {
                        fingerprint(&ranges, read, true) == cached.samples
                    } else {
                        fingerprint(&ranges, read, false) == cached.fingerprint
                    };
                    cached.steady = if same { cached.steady + 1 } else { 0 };
                    !same
                }
            }
            None => true,
        };
        if stale {
            let loaded = xenia_core::stall::watch("texture", key.base.into(), || {
                self.load_texture(&key, read)
            })?;
            let Some(loaded) = loaded else {
                return Ok(None);
            };
            self.texture_bytes += loaded.bytes;
            if let Some(old) = self.textures.insert(key, loaded) {
                self.texture_bytes -= old.bytes;
                self.discard(old.image);
            }
        }
        let cached = self.textures.get_mut(&key).expect("loaded above");
        let components = mapping(compose(cached.swizzle));
        let levels = cached.image.levels;
        let view = self.gpu.view(&mut cached.image, components)?;
        let snorm = key.signed && !matches!(key.format, 3 | 4 | 7 | 15 | 18 | 19 | 20 | 54);
        Ok(Some((view, levels, snorm, 1.0)))
    }

    fn resolved_view(
        &mut self,
        key: &TextureKey,
        compose: impl Fn([u8; 4]) -> [u8; 4],
    ) -> GpuResult<Option<(vk::ImageView, u32, bool, f32)>> {
        let size = (key.width, key.height);
        if key.format == 6 && matches!(self.resolved[&key.base].format, 22 | 23) {
            self.raw_depths.insert(key.base);
        }
        if key.format == 6
            && let Some(raw) = self
                .resolved
                .get_mut(&key.base)
                .and_then(|resolved| resolved.raw.as_mut())
        {
            let view = self.gpu.view(raw, mapping(compose(IDENTITY)))?;
            return Ok(Some((view, 1, false, 1.0)));
        }
        let resolved = &self.resolved[&key.base];
        let exact = (resolved.image.width, resolved.image.height) == size;
        let generation = resolved.generation;
        if !exact
            && resolved
                .sized
                .get(&size)
                .is_none_or(|(_, copied)| *copied != generation)
        {
            self.end_pass();
            if !self.resolved[&key.base].sized.contains_key(&size) {
                let image = self.resolve_image(self.resolved[&key.base].image.format, size)?;
                let resolved = self.resolved.get_mut(&key.base).expect("checked");
                resolved.sized.insert(size, (image, 0));
            }
            let resolved = &self.resolved[&key.base];
            let copy = &resolved.sized[&size].0;
            let extent = (
                size.0.min(resolved.image.width),
                size.1.min(resolved.image.height),
            );
            self.blit(&resolved.image, copy, (0, 0), (0, 0), extent);
            let resolved = self.resolved.get_mut(&key.base).expect("checked");
            resolved.sized.get_mut(&size).expect("inserted").1 = generation;
        }
        let resolved = self.resolved.get_mut(&key.base).expect("checked");
        let host = texture::host_format(resolved.format, false);
        // The image holds decoded components in RGBA order whatever the guest packing was.
        let mut data = match host.map(|host| host.swizzle) {
            Some([0, 0, 0, 0]) => [0; 4],
            Some([0, 1, 1, 1]) => [0, 1, 1, 1],
            _ => IDENTITY,
        };
        if resolved.swap_red_blue {
            data.swap(0, 2);
        }
        let scale = resolved.scale;
        let image = if exact {
            &mut resolved.image
        } else {
            &mut resolved.sized.get_mut(&size).expect("inserted").0
        };
        let view = self.gpu.view(image, mapping(compose(data)))?;
        Ok(Some((view, 1, false, scale)))
    }

    /// A cleared image for a resolved surface.
    fn resolve_image(&mut self, format: vk::Format, size: (u32, u32)) -> GpuResult<Image> {
        let fits = |image: &Image| image.format == format && (image.width, image.height) == size;
        if let Some(at) = self.spare.iter().rposition(fits) {
            let image = self.spare.remove(at);
            self.clear_new(image.image, format);
            return Ok(image);
        }
        let image = self.gpu.image(&ImageRequest {
            format,
            width: size.0,
            height: size.1,
            depth: 1,
            kind: vk::ImageViewType::TYPE_2D,
            levels: 1,
            usage: RESOLVE_USAGE,
        })?;
        self.clear_new(image.image, format);
        Ok(image)
    }

    fn discard_resolved(&mut self, resolved: Resolved) {
        self.discard(resolved.image);
        if let Some(raw) = resolved.raw {
            self.discard(raw);
        }
        for (_, (image, _)) in resolved.sized {
            self.discard(image);
        }
    }

    /// Drops the textures nothing has used for a while: titles load others over them, at the same
    /// addresses or elsewhere, and do not say so.
    fn trim_textures(&mut self) {
        const BUDGET: u64 = 1 << 30;
        const UNUSED_FRAMES: u64 = 1800;
        let kept = if self.texture_bytes >= BUDGET {
            30
        } else if self.frame_number % 64 == 0 {
            UNUSED_FRAMES
        } else {
            return;
        };
        let limit = self.frame_number.saturating_sub(kept);
        let old: Vec<_> = self
            .textures
            .iter()
            .filter(|(_, texture)| texture.used_frame < limit)
            .map(|(key, _)| *key)
            .collect();
        for key in old {
            let texture = self.textures.remove(&key).expect("listed above");
            self.texture_bytes -= texture.bytes;
            self.discard(texture.image);
        }
    }

    // ----- Draws ----------------------------------------------------------------------------

    fn skip(&mut self, reason: &'static str) -> GpuResult<()> {
        *self.stats.skipped.entry(reason).or_default() += 1;
        Ok(())
    }

    pub fn draw(
        &mut self,
        command: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        read: ReadMemory<'_>,
    ) -> GpuResult<()> {
        if registers.len() < reg::LOOP_CONSTANTS + 32 {
            return self.skip("registers");
        }
        match registers[reg::RB_MODECONTROL] & 7 {
            6 => return self.resolve(registers, read),
            4 | 5 => {}
            _ => return self.skip("mode"),
        }
        self.begin()?;
        let raster = registers[reg::PA_SU_SC_MODE_CNTL];
        if registers[reg::RB_SURFACE_INFO] & 0x3FFF == 0 {
            return self.skip("no-surface");
        }
        let (list, list_key) = match self.index_list(command, indices, registers, read) {
            Ok(found) => found,
            Err(reason) => return self.skip(reason),
        };
        if list.count == 0 {
            return Ok(());
        }
        let class = list.class;
        // Both faces culled: nothing but side effects this renderer does not model.
        if class == 2 && command.primitive_type != 8 && raster & 3 == 3 {
            return Ok(());
        }
        let mode = match command.primitive_type {
            1 => VertexMode::Point,
            8 => VertexMode::Rectangle,
            _ => VertexMode::Indexed,
        };
        let Some(vertex) = self.shader(ShaderStage::Vertex, vertex_microcode, mode) else {
            return self.skip("vertex-shader");
        };
        let pixel = if registers[reg::RB_MODECONTROL] & 7 == 4 && !pixel_microcode.is_empty() {
            match self.shader(ShaderStage::Pixel, pixel_microcode, VertexMode::Indexed) {
                Some(key) => Some(key),
                None => return self.skip("pixel-shader"),
            }
        } else {
            None
        };
        // Attachments: only targets the shader exports to and the mask lets through.
        let exports = pixel.map_or(0, |key| {
            self.shaders[&key]
                .as_ref()
                .map_or(0, |shader| shader.info.color_exports)
        });
        let mut pass = Pass {
            colors: [None; 4],
            depth: None,
            width: u32::MAX,
            height: u32::MAX,
        };
        let mut mask = 0;
        for (index, color) in pass.colors.iter_mut().enumerate() {
            let bits = registers[reg::RB_COLOR_MASK] >> (4 * index) & 0xF;
            if bits != 0 && exports >> index & 1 != 0 {
                *color = Some(Self::target_key(registers, Some(index)));
                mask |= bits << (4 * index);
            }
        }
        let depth_control = registers[reg::RB_DEPTHCONTROL];
        if depth_control & 3 != 0 {
            pass.depth = Some(Self::target_key(registers, None));
        }
        let keys = pass.colors.iter().chain([&pass.depth]);
        let keys: Vec<_> = keys.copied().flatten().collect();
        if keys.is_empty() {
            return Ok(());
        }
        for key in keys.iter().copied() {
            self.target(key)?;
            let image = &self.targets[&key];
            pass.width = pass.width.min(image.width);
            pass.height = pass.height.min(image.height);
        }
        let Some(scissor) = scissor(registers, pass.width, pass.height) else {
            return Ok(());
        };

        let top = scissor.offset.y as u32;
        let mut rows = (top, top + scissor.extent.height);
        let vertex_info = Arc::clone(&self.shaders[&vertex].as_ref().expect("checked").info);
        let cleared = if vertex_info.clears && mode == VertexMode::Rectangle {
            let pixel = pixel.map(|key| &*self.shaders[&key].as_ref().expect("checked").info);
            let list = decode_indices(command, indices, registers, &self.index_bytes);
            list.and_then(|(_, list)| clear_draw(registers, &pass, pixel, &list, scissor, read))
        } else {
            None
        };
        if vertex_info.clears && self.capturing() {
            let corners = decode_indices(command, indices, registers, &self.index_bytes)
                .map(|(_, list)| clear_corners(registers, &list, read));
            self.capture_line(&format!("clears {cleared:?} from {corners:?}"));
        }
        if let Some(clear) = &cleared {
            rows = clear.rows;
        }
        let overwrites = cleared.is_some_and(|clear| clear.overwrites);
        self.claim(&keys, rows, registers, overwrites)?;

        // Everything this draw uploads must land in one frame.
        let IndexList { low, high, .. } = list;
        let index_offset = sign_extend(registers[reg::VGT_INDX_OFFSET], 24);
        let mut ranges = std::mem::take(&mut self.ranges);
        ranges.clear();
        let mut bytes = u64::from(list.count) * 4 + 16384;
        for fetch in &vertex_info.vertex_fetches {
            let at = reg::FETCH_CONSTANTS + usize::from(fetch.constant) * 2;
            let (address, info) = (registers[at] & 0x1FFF_FFFC, registers[at + 1]);
            let size = (info >> 2 & 0xFF_FFFF) * 4;
            // Large buffers: only the vertices the indices reach, unless the shader looks elsewhere.
            let (start, end) = if size > 65536 && fetch.stride != 0 && fetch.by_vertex {
                let vertex = |index: u32| {
                    (i64::from(index) + i64::from(index_offset)).max(0) as u64
                        * u64::from(fetch.stride)
                        * 4
                };
                let start = vertex(low).min(u64::from(size)) as u32;
                let end = (vertex(high) + u64::from(fetch.extent) * 4).min(u64::from(size));
                (start, end as u32)
            } else {
                (0, size)
            };
            let length = end.saturating_sub(start);
            bytes += u64::from(length) + 16;
            ranges.push((fetch.constant, address, start, length, info & 3));
        }
        if !self.frames[self.current].has_room(bytes + (64 << 20))
            && self.frames[self.current].used != 0
        {
            self.submit()?;
            self.begin()?;
        }
        if !self.frames[self.current].has_room(bytes) {
            return self.skip("too-large");
        }

        // What is left there from other draws is never read.
        let mut system = std::mem::take(&mut self.system);
        system.resize(SYSTEM_WORDS, 0);
        let mut slots = 0;
        for (constant, address, start, length, endian) in ranges.drain(..) {
            let offset = self.upload_vertices(address + start, length, read);
            let slot = 47 - usize::from(constant / 2);
            slots = slots.max(slot + 1);
            let entry = SYSTEM_FIXED + slot * SLOT_WORDS + usize::from(constant % 2) * 2;
            // Shader addresses count from the start of the whole buffer.
            system[entry] = ((offset / 4) as u32).wrapping_sub(start / 4);
            system[entry + 1] = endian;
        }
        self.ranges = ranges;
        let short = mode == VertexMode::Indexed && high < 0xFFFF;
        let index_base =
            self.upload_indices(list_key, list, command, indices, registers, short, read);

        // Textures come before the pass begins: loading one may have to end it.
        let pixel_info =
            pixel.map(|key| Arc::clone(&self.shaders[&key].as_ref().expect("checked").info));
        let mut bound = std::mem::take(&mut self.bound_textures);
        bound.iter_mut().for_each(Vec::clear);
        let stages = [Some(&*vertex_info), pixel_info.as_deref()];
        for (stage, info) in stages.into_iter().enumerate() {
            for slot in info.map_or(&[][..], |info| &info.textures) {
                slots = slots.max(usize::from(slot.fetch_constant) + 1);
                bound[stage].push(self.bind_texture(registers, slot, &mut system, read)?);
            }
        }
        self.fill_system(
            registers,
            &mut system,
            (VIEWPORT, VIEWPORT),
            index_base,
            index_offset,
        );
        let system_offset = self.frames[self.current].upload_words(
            &system[..SYSTEM_FIXED + slots * SLOT_WORDS],
            self.gpu.uniform_alignment,
        );
        let system_offset = self.frames[self.current].base + system_offset;
        self.system = system;
        self.stats.system_bytes += (SYSTEM_FIXED + slots * SLOT_WORDS) as u64 * 4;
        let constants = [
            self.upload_constants(registers, 0, reg::VERTEX_CONSTANTS, &vertex_info.constants),
            self.upload_constants(
                registers,
                1,
                reg::PIXEL_CONSTANTS,
                pixel_info.as_ref().map_or(&[], |info| &info.constants),
            ),
        ];

        let counts = (bound[0].len(), bound[1].len());
        self.layout(counts)?;
        let layout = self.layouts[&counts].pipeline;
        let key = PipelineKey {
            vertex: (vertex.0, mode),
            pixel: pixel.map(|key| key.0),
            class,
            colors: std::array::from_fn(|index| {
                pass.colors[index]
                    .and_then(|key| key.color)
                    .map(color_format)
            }),
            depth: pass.depth.is_some(),
            blend: std::array::from_fn(|index| {
                if pass.colors[index].is_some() {
                    registers[reg::RB_BLENDCONTROL[index]] & 0x1FFF_1FFF
                } else {
                    0
                }
            }),
            mask,
            depth_clamp: registers[reg::PA_CL_CLIP_CNTL] >> 16 & 1 != 0,
        };
        let Some(pipeline) = self.pipeline(key, layout) else {
            return self.skip("pipeline");
        };
        let sets = self.texture_sets(counts, &bound)?;
        self.bound_textures = bound;
        if self.capturing() {
            let words = |first: usize, count: usize| -> Vec<String> {
                registers[first..first + count]
                    .iter()
                    .map(|word| format!("{word:08x}"))
                    .collect()
            };
            let floats = |first: usize, count: usize| -> Vec<f32> {
                registers[first..first + count]
                    .iter()
                    .map(|word| f32::from_bits(*word))
                    .collect()
            };
            let textures: Vec<_> = stages
                .into_iter()
                .flatten()
                .flat_map(|info| &info.textures)
                .map(|slot| {
                    let at = reg::FETCH_CONSTANTS + usize::from(slot.fetch_constant) * 6;
                    format!(
                        "t{} {:?} {:?}",
                        slot.fetch_constant,
                        slot.dimension,
                        words(at, 6)
                    )
                })
                .collect();
            let line = format!(
                "draw {} prim={} n={} vs={:016x} ps={:016x} colors={:?} depth={:?} mask={mask:04x} blend={:08x} dctl={:08x} raster={:08x} cc={:08x} vte={:08x} vport={:?} scissor={:?} surf={:08x} {textures:?}",
                self.stats.draws,
                command.primitive_type,
                list.count,
                vertex.0,
                pixel.map_or(0, |key| key.0),
                pass.colors.iter().flatten().collect::<Vec<_>>(),
                pass.depth.map(|key| key.base),
                registers[reg::RB_BLENDCONTROL[0]],
                registers[reg::RB_DEPTHCONTROL],
                registers[reg::PA_SU_SC_MODE_CNTL],
                registers[reg::RB_COLORCONTROL],
                registers[reg::PA_CL_VTE_CNTL],
                floats(reg::PA_CL_VPORT_XSCALE, 6),
                scissor,
                registers[reg::RB_SURFACE_INFO],
            );
            self.capture_line(&line);
            // The constants the shaders use, by their own numbers.
            for (name, first, info) in [
                ("vc", reg::VERTEX_CONSTANTS, stages[0]),
                ("pc", reg::PIXEL_CONSTANTS, stages[1]),
            ] {
                let constants: Vec<_> = info
                    .map_or(&[][..], |info| &info.constants)
                    .iter()
                    .flat_map(|(start, count)| usize::from(*start)..usize::from(start + count))
                    .map(|index| format!("c{index}={:?}", floats(first + index * 4, 4)))
                    .collect();
                self.capture_line(&format!("{name} {}", constants.join(" ")));
            }
        }
        let pass_depth = pass.depth;
        self.begin_pass(pass)?;
        let state = DrawState {
            scissor,
            class,
            indexed: mode == VertexMode::Indexed,
            raster,
            depth: depth_control,
            stencil: [
                registers[reg::RB_STENCILREFMASK],
                registers[reg::RB_STENCILREFMASK_BF],
            ],
            // The front offset, or the back one when only back faces use it.
            bias: {
                let back = mode == VertexMode::Indexed && raster >> 11 & 1 == 0;
                let at = reg::PA_SU_POLY_OFFSET_FRONT_SCALE + if back { 2 } else { 0 };
                [registers[at], registers[at + 1]]
            },
            blend: std::array::from_fn(|index| registers[reg::RB_BLEND_RED + index]),
        };
        let bound = self.bound.replace((pipeline, state));
        if bound.is_none_or(|(_, known)| known != state) {
            self.set_state(&state, (VIEWPORT, VIEWPORT));
        }
        let commands = self.draws();
        let frame = &self.frames[self.current];
        let device = &self.gpu.device;
        // SAFETY: a pass is active, and every bound object matches `layout` and stays alive
        // until the frame's fence signals.
        unsafe {
            if bound.is_none_or(|(known, _)| known != pipeline) {
                device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, pipeline);
            }
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::GRAPHICS,
                layout,
                0,
                &[frame.system_set, sets[0], sets[1]],
                &[
                    system_offset as u32,
                    constants[0] as u32,
                    constants[1] as u32,
                ],
            );
            match mode {
                VertexMode::Indexed => {
                    device.cmd_bind_index_buffer(
                        commands,
                        self.memory.buffer,
                        index_base,
                        if short {
                            vk::IndexType::UINT16
                        } else {
                            vk::IndexType::UINT32
                        },
                    );
                    device.cmd_draw_indexed(commands, list.count, 1, 0, 0, 0);
                }
                VertexMode::Rectangle => {
                    device.cmd_draw(commands, list.count / 3 * 6, 1, 0, 0);
                }
                VertexMode::Point => device.cmd_draw(commands, list.count * 6, 1, 0, 0),
            }
        }
        if let (Some(word), Some(key)) = (cleared.and_then(|clear| clear.depth), pass_depth) {
            self.edram.fill(key, rows, word);
        }
        self.stats.draws += 1;
        Ok(())
    }

    fn upload_vertices(&mut self, address: u32, length: u32, read: ReadMemory<'_>) -> u64 {
        // Small buffers are often rewritten between draws and compared for each. Larger ones count
        // as unchanged for the rest of the frame.
        let small = length <= 16384;
        let key = (u64::from(address), u64::from(length));
        // Frame 0 means "never" to `Geometry`.
        let place = self.geometry.find(
            key,
            self.frame_number + 1,
            u64::from(length),
            || read.hash(address, length),
            (!small).then_some(|| sample_hash(address, length, read)),
        );
        if let Place::Present(offset) = place {
            return offset;
        }
        self.load_scratch(address, length, read);
        self.stats.vertex_bytes += u64::from(length);
        self.upload_geometry(key, place)
    }

    /// Copies guest memory to `scratch`; unreadable memory reads as zero.
    fn load_scratch(&mut self, address: u32, length: u32, read: ReadMemory<'_>) {
        self.scratch.resize(length as usize, 0);
        let count = read.read(address, &mut self.scratch);
        self.scratch[count.min(length as usize)..].fill(0);
    }

    /// Uploads `scratch` to where [`Geometry::place`] wants it.
    fn upload_geometry(&mut self, key: (u64, u64), place: Place) -> u64 {
        let frame = &mut self.frames[self.current];
        let (offset, target) = frame.reserve(self.scratch.len(), 16);
        target.copy_from_slice(&self.scratch);
        if let Place::Keep(kept) = place {
            if !self.scratch.is_empty() {
                self.kept_copies.push(
                    vk::BufferCopy::default()
                        .src_offset(offset)
                        .dst_offset(kept)
                        .size(self.scratch.len() as u64),
                );
            }
            return kept;
        }
        let offset = frame.base + offset;
        self.geometry.uploaded(key, offset);
        offset
    }

    /// The host's index list of a draw, and its name in [`Geometry`]. Made only once for the same
    /// guest indices: titles draw the same meshes for depth, shadows and color, in every frame.
    fn index_list(
        &mut self,
        command: &GpuDrawCommand,
        indices: &[u32],
        registers: &[u32],
        read: ReadMemory<'_>,
    ) -> Result<(IndexList, (u64, u64)), &'static str> {
        let restart = restart_index(command, registers).map_or(u64::MAX, u64::from);
        let count = u64::from(command.primitive_type) << 16 | u64::from(command.index_count);
        let mut format = 0;
        let mut source = None;
        self.index_loaded = true;
        match command.index_source {
            _ if !indices.is_empty() => {
                self.index_bytes.clear();
                let bytes = indices.iter().flat_map(|index| index.to_le_bytes());
                self.index_bytes.extend(bytes);
            }
            GpuDrawIndexSource::Dma {
                physical_address,
                length_bytes,
                endian_mode,
            } => {
                let width = u32::from(command.index_size_bytes);
                let length = u32::from(command.index_count) * width;
                let endian = if width == 2 { 1 } else { 3 };
                if length > length_bytes || endian_mode > endian {
                    return Err("indices");
                }
                format = width << 8 | u32::from(endian_mode);
                let address = physical_address & !(width - 1);
                let at = (address, u64::from(format) << 32 | count, restart);
                if let Some(known) = self.index_sources.get(&at)
                    && known.checked == self.frame_number
                    && known.steady >= geometry::STEADY
                {
                    self.index_loaded = false;
                    return Ok((known.list, known.key));
                }
                source = Some(at);
                // Whatever the bytes were before, they are all read again.
                self.index_bytes.resize(length as usize, 0);
                if read.read(address, &mut self.index_bytes) != length as usize {
                    return Err("indices");
                }
            }
            GpuDrawIndexSource::AutoIndex => {
                self.index_bytes.clear();
                format = 1 << 16;
            }
            GpuDrawIndexSource::Immediate => return Err("indices"),
        }
        let kind = u64::from(format) << 32 | count;
        let content = [content_hash(&self.index_bytes), kind, restart];
        let content = content.map(u64::to_le_bytes);
        // The high bit tells the key from a vertex range.
        let key = (
            content_hash(content.as_flattened()),
            self.index_bytes.len() as u64 | 1 << 63,
        );
        let list = if let Some(known) = self.index_lists.get(&key) {
            *known
        } else {
            let (class, list) = decode_indices(command, indices, registers, &self.index_bytes)
                .ok_or("primitive")?;
            let known = IndexList {
                class,
                count: list.len() as u32,
                low: list.iter().copied().min().unwrap_or(0),
                high: list.iter().copied().max().unwrap_or(0),
            };
            if self.index_lists.len() > 200_000 {
                self.index_lists.clear();
            }
            self.index_lists.insert(key, known);
            known
        };
        if let Some(source) = source {
            if self.index_sources.len() > 200_000 {
                self.index_sources.clear();
            }
            let frame = self.frame_number;
            let known = self.index_sources.entry(source).or_insert(KnownIndices {
                key,
                list,
                checked: frame,
                steady: 0,
            });
            if known.key != key {
                (known.key, known.list, known.steady) = (key, list, 0);
            } else if known.checked != frame {
                known.steady += 1;
            }
            known.checked = frame;
        }
        Ok((list, key))
    }

    /// Where the GPU finds the index list named `key`, of the draw [`Self::index_list`] saw last.
    #[allow(clippy::too_many_arguments)]
    fn upload_indices(
        &mut self,
        key: (u64, u64),
        known: IndexList,
        command: &GpuDrawCommand,
        indices: &[u32],
        registers: &[u32],
        short: bool,
        read: ReadMemory<'_>,
    ) -> u64 {
        let length = u64::from(known.count) * if short { 2 } else { 4 };
        let samples = None::<fn() -> u64>;
        let place = self
            .geometry
            .find(key, self.frame_number + 1, length, || key.0, samples);
        if let Place::Present(offset) = place {
            return offset;
        }
        if !self.index_loaded
            && let GpuDrawIndexSource::Dma {
                physical_address, ..
            } = command.index_source
        {
            let width = usize::from(command.index_size_bytes);
            self.index_bytes.clear();
            self.index_bytes
                .resize(command.index_count as usize * width, 0);
            read.read(
                physical_address & !(width as u32 - 1),
                &mut self.index_bytes,
            );
        }
        let (_, mut list) =
            decode_indices(command, indices, registers, &self.index_bytes).expect("decoded before");
        // The title may have changed the indices just now; the room is for so many.
        list.resize(known.count as usize, 0);
        self.scratch.clear();
        if short {
            let bytes = list.iter().flat_map(|index| (*index as u16).to_le_bytes());
            self.scratch.extend(bytes);
        } else {
            let bytes = list.iter().flat_map(|index| index.to_le_bytes());
            self.scratch.extend(bytes);
        }
        self.stats.index_bytes += self.scratch.len() as u64;
        self.upload_geometry(key, place)
    }

    /// Uploads the constants of a bank that a shader reads, one run behind the other, unless the
    /// last upload has them already.
    fn upload_constants(
        &mut self,
        registers: &[u32],
        bank: usize,
        first: usize,
        runs: &[(u16, u16)],
    ) -> u64 {
        let run = |(start, count): &(u16, u16)| {
            let start = first + usize::from(*start) * 4;
            &registers[start..start + usize::from(*count) * 4]
        };
        let known = &mut self.constants[bank];
        if let Some(offset) = known.offset
            && known.runs == runs
        {
            let mut rest = &known.words[..];
            let same = runs.iter().map(run).all(|words| {
                let (head, tail) = rest.split_at(words.len());
                rest = tail;
                head == words
            });
            if same {
                return offset;
            }
        }
        known.words.clear();
        for words in runs.iter().map(run) {
            known.words.extend_from_slice(words);
        }
        if known.runs != runs {
            known.runs.clear();
            known.runs.extend_from_slice(runs);
        }
        // The binding always spans a whole bank; the rest of it is never read.
        let frame = &mut self.frames[self.current];
        let offset = frame.base + frame.upload_words(&known.words, self.gpu.uniform_alignment);
        self.stats.constant_bytes += known.words.len() as u64 * 4;
        known.offset = Some(offset);
        offset
    }

    fn bind_texture(
        &mut self,
        registers: &[u32],
        slot: &TextureSlot,
        system: &mut [u32],
        read: ReadMemory<'_>,
    ) -> GpuResult<(vk::ImageView, vk::Sampler)> {
        let constant = usize::from(slot.fetch_constant);
        let at = reg::FETCH_CONSTANTS + constant * 6;
        let words: [u32; 6] = registers[at..at + 6].try_into().expect("six words");
        let (view, levels, snorm, scale) = match self.texture_view(&words, slot.dimension, read)? {
            Some(found) => found,
            None => {
                let index = match slot.dimension {
                    FetchDimension::D2 => 0,
                    FetchDimension::D3 => 1,
                    FetchDimension::Cube => 2,
                };
                let view = self
                    .gpu
                    .view(&mut self.fallback[index], mapping(IDENTITY))?;
                (view, 1, false, 1.0)
            }
        };
        let (width, height, depth) = texture::decode_fetch(&words)
            .map_or((1, 1, 1), |key| (key.width, key.height, key.depth));
        // Component signs follow the data through the swizzle.
        let mut signs = 0;
        for component in 0..4 {
            let select = words[3] >> (1 + 3 * component) & 7;
            if select < 4 {
                let sign = words[0] >> (2 + 2 * select) & 3;
                if sign != 1 || !(snorm || texture::is_float(words[1] as u8 & 0x3F)) {
                    signs |= sign << (2 * component);
                }
            }
        }
        let exponent = sign_extend(words[3] >> 13, 6) as f32;
        let size = SYSTEM_FIXED + constant * SLOT_WORDS + 4;
        system[size] = (width as f32).to_bits();
        system[size + 1] = (height as f32).to_bits();
        system[size + 2] = (depth as f32).to_bits();
        system[size + 3] = (scale * exponent.exp2()).to_bits();
        system[size + 4] = signs;
        system[size + 5] = (sign_extend(words[4] >> 12, 10) as f32 / 32.0).to_bits();
        Ok((view, self.sampler(&words, slot, levels)?))
    }

    fn texture_sets(
        &mut self,
        counts: (usize, usize),
        bound: &[Vec<(vk::ImageView, vk::Sampler)>; 2],
    ) -> GpuResult<[vk::DescriptorSet; 2]> {
        let handles = bound.iter().flatten();
        let handles = handles.flat_map(|(view, sampler)| [view.as_raw(), sampler.as_raw()]);
        self.set_key.clear();
        self.set_key.push(counts.0 as u64);
        self.set_key.extend(handles);
        if let Some(sets) = self.texture_sets.get(&self.set_key) {
            return Ok(*sets);
        }
        let layouts = self.layouts[&counts].textures;
        let frame = &mut self.frames[self.current];
        frame.sets += 2;
        frame.images += (counts.0 + counts.1) as u32;
        // SAFETY: `has_room` keeps the pool from running out.
        let sets = unsafe {
            self.gpu.device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(frame.descriptors)
                    .set_layouts(&layouts),
            )?
        };
        let mut infos = Vec::new();
        for (set, textures) in sets.iter().zip(bound) {
            for (index, (view, sampler)) in textures.iter().enumerate() {
                infos.push((
                    *set,
                    index as u32 * 2,
                    vk::DescriptorType::SAMPLED_IMAGE,
                    [vk::DescriptorImageInfo::default()
                        .image_view(*view)
                        .image_layout(vk::ImageLayout::GENERAL)],
                ));
                infos.push((
                    *set,
                    index as u32 * 2 + 1,
                    vk::DescriptorType::SAMPLER,
                    [vk::DescriptorImageInfo::default().sampler(*sampler)],
                ));
            }
        }
        let writes: Vec<_> = infos
            .iter()
            .map(|(set, binding, kind, info)| {
                vk::WriteDescriptorSet::default()
                    .dst_set(*set)
                    .dst_binding(*binding)
                    .descriptor_type(*kind)
                    .image_info(info)
            })
            .collect();
        // SAFETY: the sets were just allocated and the infos outlive the call.
        unsafe { self.gpu.device.update_descriptor_sets(&writes, &[]) };
        self.texture_sets
            .insert(self.set_key.clone(), [sets[0], sets[1]]);
        Ok([sets[0], sets[1]])
    }

    fn fill_system(
        &self,
        registers: &[u32],
        system: &mut [u32],
        (width, height): (u32, u32),
        index_base: u64,
        index_offset: i32,
    ) {
        let float = |index: usize| f32::from_bits(registers[index]);
        let vte = registers[reg::PA_CL_VTE_CNTL];
        let scale = |bit: u32, index: usize| {
            if vte >> bit & 1 != 0 {
                float(reg::PA_CL_VPORT_XSCALE + index)
            } else {
                1.0
            }
        };
        let offset = |bit: u32, index: usize| {
            if vte >> bit & 1 != 0 {
                float(reg::PA_CL_VPORT_XSCALE + index)
            } else {
                0.0
            }
        };
        let (mut add_x, mut add_y) = window_offset(registers);
        if registers[reg::PA_SU_VTX_CNTL] & 1 == 0 {
            // Direct3D 9 pixel centers sit at integer coordinates.
            add_x += 0.5;
            add_y += 0.5;
        }
        let (pixel_x, pixel_y) = (2.0 / width as f32, 2.0 / height as f32);
        let mut put = |at: usize, values: [f32; 4]| {
            for (target, value) in system[at..at + 4].iter_mut().zip(values) {
                *target = value.to_bits();
            }
        };
        put(
            0,
            [
                scale(0, 0) * pixel_x,
                scale(2, 2) * pixel_y,
                scale(4, 4),
                pixel_x,
            ],
        );
        put(
            4,
            [
                (offset(1, 1) + add_x) * pixel_x - 1.0,
                (offset(3, 3) + add_y) * pixel_y - 1.0,
                offset(5, 5),
                pixel_y,
            ],
        );
        let point = registers[reg::PA_SU_POINT_SIZE];
        let radius = |size: u32, pixel: f32| size as f32 / 16.0 * pixel;
        put(
            12,
            [
                float(reg::RB_ALPHA_REF),
                radius(point >> 16, pixel_x),
                radius(point & 0xFFFF, pixel_y),
                0.0,
            ],
        );
        put(
            16,
            std::array::from_fn(|index| {
                let info = registers[reg::RB_COLOR_INFO[index]];
                (sign_extend(info >> 20, 6) as f32).exp2()
            }),
        );
        let color_control = registers[reg::RB_COLORCONTROL];
        let program = registers[reg::SQ_PROGRAM_CNTL];
        system[8] = vte >> 8 & 7;
        system[9] = if color_control & 8 != 0 {
            color_control & 7
        } else {
            8
        };
        system[10] = (index_base / 4) as u32;
        system[11] = index_offset as u32;
        system[20] = (0..4)
            .filter(|index| registers[reg::RB_COLOR_INFO[*index]] >> 16 & 0xF == 1)
            .fold(0, |mask, index| mask | 1 << index);
        system[21] = if program >> 18 & 1 != 0 {
            registers[reg::SQ_CONTEXT_MISC] >> 8 & 0xFF
        } else {
            255
        };
        system[22] = ((program >> 8 & 0x3F) + 1).min((program >> 20 & 0xF) + 1);
        // Alpha to mask: without it foliage and fences would be opaque.
        system[23] = if color_control & 0x10 != 0 {
            let samples = (registers[reg::RB_SURFACE_INFO] >> 16 & 3).min(2);
            color_control >> 24 | samples << 8 | 1 << 10
        } else {
            0
        };
        system[24..32].copy_from_slice(&registers[reg::BOOL_CONSTANTS..reg::BOOL_CONSTANTS + 8]);
        system[32..64].copy_from_slice(&registers[reg::LOOP_CONSTANTS..reg::LOOP_CONSTANTS + 32]);
    }

    fn set_state(&self, state: &DrawState, (width, height): (u32, u32)) {
        let commands = self.draws();
        let device = &self.gpu.device;
        let (raster, depth) = (state.raster, state.depth);
        // Rectangles and points have no back: they are never culled, and what differs by face is
        // for them as for the front. The two host triangles of a rectangle may face either way.
        let cull = if state.class == 2 && state.indexed {
            vk::CullModeFlags::from_raw(raster & 3)
        } else {
            vk::CullModeFlags::NONE
        };
        let front_face = if raster & 4 != 0 {
            vk::FrontFace::CLOCKWISE
        } else {
            vk::FrontFace::COUNTER_CLOCKWISE
        };
        let z_enable = depth & 2 != 0;
        let biased = state.class == 2 && raster >> 11 & if state.indexed { 3 } else { 4 } != 0;
        let [bias_scale, bias_offset] = state.bias.map(f32::from_bits);
        let stencil = |face, shift: u32, reference: u32| {
            let op = |at: u32| vk::StencilOp::from_raw((depth >> (at + shift) & 7) as i32);
            // SAFETY: recording command buffer; Vulkan's enumerations match the console's.
            unsafe {
                device.cmd_set_stencil_op(
                    commands,
                    face,
                    op(11),
                    op(14),
                    op(17),
                    vk::CompareOp::from_raw((depth >> (8 + shift) & 7) as i32),
                );
                device.cmd_set_stencil_reference(commands, face, reference & 0xFF);
                device.cmd_set_stencil_compare_mask(commands, face, reference >> 8 & 0xFF);
                device.cmd_set_stencil_write_mask(commands, face, reference >> 16 & 0xFF);
            }
        };
        let [front, back] = state.stencil;
        if depth >> 7 & 1 != 0 && state.indexed {
            stencil(vk::StencilFaceFlags::FRONT, 0, front);
            stencil(vk::StencilFaceFlags::BACK, 12, back);
        } else {
            stencil(vk::StencilFaceFlags::FRONT_AND_BACK, 0, front);
        }
        // SAFETY: recording command buffer; all of this is dynamic state of every pipeline.
        unsafe {
            device.cmd_set_viewport(
                commands,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: width as f32,
                    height: height as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            device.cmd_set_scissor(commands, 0, &[state.scissor]);
            device.cmd_set_cull_mode(commands, cull);
            device.cmd_set_front_face(commands, front_face);
            device.cmd_set_depth_test_enable(commands, z_enable);
            device.cmd_set_depth_write_enable(commands, z_enable && depth & 4 != 0);
            device.cmd_set_depth_compare_op(
                commands,
                vk::CompareOp::from_raw((depth >> 4 & 7) as i32),
            );
            device.cmd_set_stencil_test_enable(commands, depth & 1 != 0);
            device.cmd_set_depth_bias_enable(commands, biased);
            // Offsets are in depth units; the constant factor counts float ULPs near one.
            device.cmd_set_depth_bias(commands, bias_offset * 8_388_608.0, 0.0, bias_scale / 16.0);
            device.cmd_set_blend_constants(commands, &state.blend.map(f32::from_bits));
        }
    }

    // ----- Frame capture ---------------------------------------------------------------------

    fn capturing(&self) -> bool {
        self.capture
            .as_ref()
            .is_some_and(|capture| capture.frame == Some(self.frame_number))
    }

    fn capture_line(&mut self, line: &str) {
        if let Some(capture) = self.capture.as_mut() {
            capture.log.push_str(line);
            capture.log.push('\n');
        }
    }

    /// Records a copy of a resolved image, to be saved once the frame has finished.
    fn capture_image(&mut self, address: u32, name: String) -> GpuResult<()> {
        let resolved = &self.resolved[&address].image;
        let size = (resolved.width, resolved.height);
        let staging = self.resolve_image(vk::Format::R8G8B8A8_UNORM, size)?;
        let resolved = &self.resolved[&address].image;
        self.blit(resolved, &staging, (0, 0), (0, 0), size);
        let bytes = u64::from(size.0) * u64::from(size.1) * 4;
        let buffer = self
            .gpu
            .buffer(bytes, vk::BufferUsageFlags::TRANSFER_DST, true)?;
        let region = [vk::BufferImageCopy {
            image_subresource: first_layer(vk::ImageAspectFlags::COLOR),
            image_extent: vk::Extent3D {
                width: size.0,
                height: size.1,
                depth: 1,
            },
            ..Default::default()
        }];
        // SAFETY: the buffer holds `size` texels and the image is in the general layout.
        unsafe {
            self.gpu.device.cmd_copy_image_to_buffer(
                self.draws(),
                staging.image,
                vk::ImageLayout::GENERAL,
                buffer.buffer,
                &region,
            );
        }
        self.barrier(self.draws());
        self.discard(staging);
        if let Some(capture) = self.capture.as_mut() {
            capture.images.push((name, buffer, size));
        }
        Ok(())
    }

    fn save_capture(&mut self) -> GpuResult<()> {
        let Some(capture) = self.capture.take() else {
            return Ok(());
        };
        // SAFETY: waits for the captured frame, after which its buffers are complete.
        unsafe { self.gpu.device.device_wait_idle()? };
        let write = |name: &str, bytes: &[u8]| {
            if let Err(error) = std::fs::write(capture.directory.join(name), bytes) {
                eprintln!("renderer: capture {name}: {error}");
            }
        };
        write("log.txt", capture.log.as_bytes());
        for ((hash, kind, _), shader) in &self.shaders {
            if let Some(shader) = shader {
                let stage = if *kind == ShaderStage2::Vertex {
                    "vs"
                } else {
                    "ps"
                };
                write(
                    &format!("{stage}_{hash:016x}.wgsl"),
                    shader.info.wgsl.as_bytes(),
                );
            }
        }
        for (name, buffer, (width, height)) in &capture.images {
            let length = *width as usize * *height as usize * 4;
            // SAFETY: the GPU is idle and the mapped buffer holds `length` bytes.
            let texels = unsafe { std::slice::from_raw_parts(buffer.mapped, length) };
            let mut file = format!("P6\n{width} {height}\n255\n").into_bytes();
            for texel in texels.chunks_exact(4) {
                file.extend_from_slice(&texel[..3]);
            }
            write(name, &file);
            self.gpu.destroy_buffer(buffer);
        }
        Ok(())
    }

    // ----- Resolves and presentation --------------------------------------------------------

    /// Copies a rectangle of a render target to a texture, then clears it if asked to.
    fn resolve(&mut self, registers: &[u32], read: ReadMemory<'_>) -> GpuResult<()> {
        self.begin()?;
        let Some((x0, y0, x1, y1)) = resolve_rectangle(registers, read) else {
            return self.skip("resolve-rectangle");
        };
        let control = registers[reg::RB_COPY_CONTROL];
        let source = (control & 7) as usize;
        let depth = source >= 4;
        let key = Self::target_key(registers, (!depth).then_some(source));
        self.target(key)?;
        self.end_pass();
        let (width, height) = (self.targets[&key].width, self.targets[&key].height);
        let (x1, y1) = (x1.min(width), y1.min(height));
        if x0 >= x1 || y0 >= y1 {
            return Ok(());
        }
        let extent = (x1 - x0, y1 - y0);
        let copies = control >> 20 & 3 != 3;
        let clears = control & if depth { 0x200 } else { 0x100 } != 0;
        let whole = x0 == 0 && x1 >= key.pitch;
        self.claim(&[key], (y0, y1), registers, !copies && clears && whole)?;
        if control >> 20 & 3 != 3 {
            self.mark(|| format!("resolve {extent:?} color={:?}", key.color));
            self.resolve_copy(registers, key, (x0, y0), extent, read)?;
            self.mark(|| "other".to_owned());
        }
        if control & 0x300 != 0 {
            self.resolve_clear(registers, key, (x0, y0), extent)?;
        }
        self.stats.resolves += 1;
        if self.capturing() {
            let base = registers[reg::RB_COPY_DEST_BASE] & 0x1FFF_FFFF;
            let line = format!(
                "resolve {} {key:?} rect={:?} control={control:08x} dest={base:08x} pitch={:08x} info={:08x} clear={:08x} depth_clear={:08x}",
                self.stats.resolves,
                (x0, y0, x1, y1),
                registers[reg::RB_COPY_DEST_PITCH],
                registers[reg::RB_COPY_DEST_INFO],
                registers[reg::RB_COLOR_CLEAR],
                registers[reg::RB_DEPTH_CLEAR],
            );
            self.capture_line(&line);
            if control >> 20 & 3 != 3 && self.resolved.contains_key(&base) {
                self.end_pass();
                let name = format!("resolve_{:03}_{base:08x}.ppm", self.stats.resolves);
                self.capture_image(base, name)?;
            }
        }
        Ok(())
    }

    fn resolve_copy(
        &mut self,
        registers: &[u32],
        key: TargetKey,
        origin: (u32, u32),
        extent: (u32, u32),
        read: ReadMemory<'_>,
    ) -> GpuResult<()> {
        let info = registers[reg::RB_COPY_DEST_INFO];
        let pitch = registers[reg::RB_COPY_DEST_PITCH];
        let (dest_pitch, dest_height) = (pitch & 0x3FFF, pitch >> 16 & 0x3FFF);
        let base = registers[reg::RB_COPY_DEST_BASE] & 0x1FFF_FFFF;
        if info >> 3 & 1 != 0 {
            return self.skip("resolve-array");
        }
        if base == 0 || dest_pitch == 0 {
            return self.skip("resolve-destination");
        }
        let depth = key.color.is_none();
        let format = if depth {
            22 + (registers[reg::RB_DEPTH_INFO] >> 16 & 1) as u8
        } else {
            (info >> 7 & 0x3F) as u8
        };
        let host = if depth {
            vk::Format::R32_SFLOAT
        } else {
            match texture::host_format(format, false) {
                // Packed 16-bit formats do not need their exact packing on the host.
                Some(host) if host.bytes == 2 && matches!(format, 3 | 4 | 5 | 15) => {
                    vk::Format::R8G8B8A8_UNORM
                }
                Some(host) => host.format,
                None => return self.skip("resolve-format"),
            }
        };
        let size = (dest_pitch, dest_height.max(origin.1 + extent.1));
        // A later tile of a surface resolved in parts lands inside the first one's texture.
        let (_, bytes_log2) = texture::block_layout(format);
        let row_tiles = dest_pitch.div_ceil(32);
        let parent = self.resolved.iter().find_map(|(address, resolved)| {
            let tile = base.checked_sub(*address)? >> (10 + bytes_log2);
            let position = (tile % row_tiles * 32, tile / row_tiles * 32);
            (resolved.format == format
                && resolved.image.width == dest_pitch
                && tile != 0
                && position.0 + origin.0 + extent.0 <= resolved.image.width.next_multiple_of(32)
                && position.1 + origin.1 < resolved.image.height)
                .then_some((*address, position))
        });
        let (address, position) = parent.unwrap_or((base, (0, 0)));
        let reusable = self.resolved.get(&address).is_some_and(|resolved| {
            resolved.format == format
                && resolved.image.width == dest_pitch
                && (address != base || resolved.image.height >= size.1)
        });
        if !reusable {
            let image = self.resolve_image(host, size)?;
            let new = Resolved {
                image,
                format,
                swap_red_blue: false,
                scale: 1.0,
                fingerprint: 0,
                checked_frame: 0,
                generation: 0,
                raw: None,
                sized: FastMap::default(),
            };
            if let Some(old) = self.resolved.insert(address, new) {
                self.discard_resolved(old);
            }
        }
        if depth && self.raw_depths.contains(&address) && self.resolved[&address].raw.is_none() {
            let image = &self.resolved[&address].image;
            let size = (image.width, image.height);
            let raw = self.resolve_image(vk::Format::R8G8B8A8_UNORM, size)?;
            self.resolved.get_mut(&address).expect("checked").raw = Some(raw);
        }
        self.generation += 1;
        let generation = self.generation;
        let resolved = self.resolved.get_mut(&address).expect("inserted above");
        resolved.swap_red_blue = !depth && info >> 24 & 1 != 0;
        resolved.scale = if depth {
            1.0
        } else {
            (sign_extend(info >> 16, 6) as f32).exp2()
        };
        resolved.generation = generation;
        let range = resolved_range(address, &resolved.image, format);
        resolved.fingerprint = fingerprint(&[range], read, false);
        let resolved = &self.resolved[&address];
        let target = &self.targets[&key];
        let to = (position.0 + origin.0, position.1 + origin.1);
        let extent = (
            extent.0.min(resolved.image.width.saturating_sub(to.0)),
            extent.1.min(resolved.image.height.saturating_sub(to.1)),
        );
        if extent.0 == 0 || extent.1 == 0 {
            return Ok(());
        }
        if depth {
            self.copy_depth(target.image, resolved.image.image, origin, to, extent);
            if let Some(raw) = &resolved.raw {
                let float = self.float_depths.get(&key).copied().unwrap_or(false);
                let frame = &mut self.frames[self.current];
                self.edram.copy_raw_depth(
                    &self.gpu, frame, key, target, raw, origin, to, extent, float,
                );
            }
        } else {
            self.blit(target, &resolved.image, origin, to, extent);
        }
        Ok(())
    }

    /// Depth to a 32-bit float color image, through the frame's buffer.
    fn copy_depth(
        &self,
        from: vk::Image,
        to: vk::Image,
        origin: (u32, u32),
        position: (u32, u32),
        extent: (u32, u32),
    ) {
        let region = |aspect, (x, y): (u32, u32)| {
            [vk::BufferImageCopy {
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: first_layer(aspect),
                image_offset: vk::Offset3D {
                    x: x as i32,
                    y: y as i32,
                    z: 0,
                },
                image_extent: vk::Extent3D {
                    width: extent.0,
                    height: extent.1,
                    depth: 1,
                },
            }]
        };
        let general = vk::ImageLayout::GENERAL;
        let commands = self.draws();
        let buffer = &self.depth_buffer;
        if u64::from(extent.0) * u64::from(extent.1) * 4 > buffer.size {
            return;
        }
        // SAFETY: the rectangle lies inside both images and its texels fit the buffer.
        unsafe {
            self.gpu.device.cmd_copy_image_to_buffer(
                commands,
                from,
                general,
                buffer.buffer,
                &region(vk::ImageAspectFlags::DEPTH, origin),
            );
            self.barrier(commands);
            self.gpu.device.cmd_copy_buffer_to_image(
                commands,
                buffer.buffer,
                to,
                general,
                &region(vk::ImageAspectFlags::COLOR, position),
            );
        }
        self.barrier(commands);
    }

    fn resolve_clear(
        &mut self,
        registers: &[u32],
        source: TargetKey,
        origin: (u32, u32),
        extent: (u32, u32),
    ) -> GpuResult<()> {
        let control = registers[reg::RB_COPY_CONTROL];
        let color = source.color.filter(|_| control & 0x100 != 0);
        let depth = (control & 0x200 != 0).then(|| Self::target_key(registers, None));
        if let Some(depth) = depth {
            self.target(depth)?;
            let rows = (origin.1, origin.1 + extent.1);
            let whole = origin.0 == 0 && extent.0 >= depth.pitch;
            self.claim(&[depth], rows, registers, whole)?;
        }
        let mut pass = Pass {
            colors: [color.map(|_| source), None, None, None],
            depth,
            width: u32::MAX,
            height: u32::MAX,
        };
        for key in pass.colors.iter().chain([&pass.depth]).flatten() {
            pass.width = pass.width.min(self.targets[key].width);
            pass.height = pass.height.min(self.targets[key].height);
        }
        if color.is_none() && depth.is_none() {
            return Ok(());
        }
        let (width, height) = (pass.width, pass.height);
        self.begin_pass(pass)?;
        let mut clears = Vec::new();
        if let Some(format) = color {
            let value = clear_color(
                format,
                registers[reg::RB_COLOR_CLEAR],
                registers[reg::RB_COLOR_CLEAR_LO],
            );
            clears.push(vk::ClearAttachment {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                color_attachment: 0,
                clear_value: vk::ClearValue {
                    color: vk::ClearColorValue { float32: value },
                },
            });
        }
        if depth.is_some() {
            let raw = registers[reg::RB_DEPTH_CLEAR];
            let float = registers[reg::RB_DEPTH_INFO] >> 16 & 1 != 0;
            clears.push(depth_clear(raw, float));
        }
        let rectangle = [vk::ClearRect {
            rect: vk::Rect2D {
                offset: vk::Offset2D {
                    x: origin.0 as i32,
                    y: origin.1 as i32,
                },
                extent: vk::Extent2D {
                    width: extent.0.min(width.saturating_sub(origin.0)).max(1),
                    height: extent.1.min(height.saturating_sub(origin.1)).max(1),
                },
            },
            base_array_layer: 0,
            layer_count: 1,
        }];
        // SAFETY: a pass with exactly these attachments is active; the rectangle is inside.
        unsafe {
            self.gpu
                .device
                .cmd_clear_attachments(self.draws(), &clears, &rectangle);
        }
        let rows = (origin.1, origin.1 + extent.1);
        let whole = |key: TargetKey| origin.0 == 0 && extent.0 >= key.pitch;
        if color.is_some() && !source.is_wide() && whole(source) {
            self.edram
                .fill(source, rows, registers[reg::RB_COLOR_CLEAR]);
        }
        if let Some(depth) = depth.filter(|depth| whole(*depth)) {
            self.edram.fill(depth, rows, registers[reg::RB_DEPTH_CLEAR]);
        }
        Ok(())
    }

    /// Ends the frame at a guest swap. Returns the image of the *previous* swap, which has
    /// left the GPU by now, so the CPU rarely waits.
    pub fn swap(
        &mut self,
        request: &GpuSwapRequest,
        read: ReadMemory<'_>,
    ) -> GpuResult<Option<GuestSwapFrame>> {
        self.begin()?;
        self.end_pass();
        let size = (request.width, request.height);
        let address = request.frontbuffer_physical_address;
        let mut select = request.texture_fetch.map_or(IDENTITY, |words| {
            std::array::from_fn(|index| (words[3] >> (1 + 3 * index) & 7) as u8)
        });
        if let Some(resolved) = self.resolved.get(&address) {
            if resolved.swap_red_blue {
                select = select.map(|component| match component {
                    0 => 2,
                    2 => 0,
                    other => other,
                });
            }
            let source = (
                resolved.image.width.min(size.0),
                resolved.image.height.min(size.1),
            );
            self.record_readback(source, size, select, address)?;
        } else {
            let frame = xenia_core::read_guest_swap_frame_rgba8(request, |address| {
                let mut word = [0; 4];
                (read.read(address, &mut word) == 4).then(|| u32::from_be_bytes(word))
            });
            if let Ok(frame) = frame {
                self.finish_frame()?;
                return Ok(Some(frame));
            }
        }
        self.finish_frame()?;
        // `current` now names the older frame, which holds the previous swap.
        let frame = &mut self.frames[self.current];
        if frame.submitted {
            // SAFETY: the fence belongs to that submission; `begin` resets it.
            unsafe {
                self.gpu
                    .device
                    .wait_for_fences(&[frame.fence], true, u64::MAX)?;
            }
        }
        self.collect(self.current);
        Ok(self.finished.take().map(|frame| GuestSwapFrame {
            physical_base: address,
            ..frame
        }))
    }

    /// Takes the picture out of a frame the GPU is done with. A guest frame may need several
    /// submissions, so its picture is not always in the resources used just before.
    fn collect(&mut self, index: usize) {
        let Some(readback) = self.frames[index]
            .readback
            .as_mut()
            .filter(|readback| readback.pending)
        else {
            return;
        };
        readback.pending = false;
        let length = readback.width as usize * readback.height as usize * 4;
        // SAFETY: the GPU has finished writing the mapped, coherent buffer.
        let texels = unsafe { std::slice::from_raw_parts(readback.buffer.mapped, length) };
        let pixels = select_components(texels, readback.swizzle);
        self.finished = Some(GuestSwapFrame {
            physical_base: 0,
            width: readback.width,
            height: readback.height,
            pitch_bytes: readback.width * 4,
            pixels_rgba8: pixels,
        });
    }

    fn finish_frame(&mut self) -> GpuResult<()> {
        let captured = self.capturing();
        self.submit()?;
        if captured {
            self.save_capture()?;
        }
        self.frame_number += 1;
        if let Some(capture) = &mut self.capture
            && capture.frame.is_none()
            && capture.directory.join("now").exists()
        {
            capture.frame = Some(self.frame_number);
        }
        if self.print_stats && self.frame_number % 60 == 0 {
            eprintln!(
                "renderer: frame {}: {} draws, {} resolves, {} texture uploads, {} textures ({} MiB), {} targets, {} pipelines, skipped {:?}",
                self.frame_number,
                self.stats.draws,
                self.stats.resolves,
                self.stats.uploads,
                self.textures.len(),
                self.texture_bytes >> 20,
                self.targets.len(),
                self.pipelines.len(),
                self.stats.skipped,
            );
            eprintln!(
                "renderer: KiB per frame: {} system, {} constants, {} vertices, {} indices",
                self.stats.system_bytes / 60 / 1024,
                self.stats.constant_bytes / 60 / 1024,
                self.stats.vertex_bytes / 60 / 1024,
                self.stats.index_bytes / 60 / 1024,
            );
            self.stats = Stats::default();
        }
        if self.frame_number % 60 == 0
            && let Some(timings) = &mut self.timings
        {
            timings.print(60);
        }
        self.trim_textures();
        Ok(())
    }

    /// Records the copy of the front buffer into this frame's host-visible buffer.
    fn record_readback(
        &mut self,
        source: (u32, u32),
        size: (u32, u32),
        swizzle: [u8; 4],
        address: u32,
    ) -> GpuResult<()> {
        let staging = match self.picture.take() {
            Some(image) if (image.width, image.height) == size => image,
            old => {
                if let Some(old) = old {
                    self.discard(old);
                }
                self.resolve_image(vk::Format::R8G8B8A8_UNORM, size)?
            }
        };
        self.blit(
            &self.resolved[&address].image,
            &staging,
            (0, 0),
            (0, 0),
            source,
        );
        let bytes = u64::from(size.0) * u64::from(size.1) * 4;
        let frame = &mut self.frames[self.current];
        if frame
            .readback
            .as_ref()
            .is_none_or(|readback| readback.buffer.size < bytes)
        {
            if let Some(old) = frame.readback.take() {
                self.gpu.destroy_buffer(&old.buffer);
            }
            frame.readback = Some(Readback {
                buffer: self
                    .gpu
                    .buffer(bytes, vk::BufferUsageFlags::TRANSFER_DST, true)?,
                width: 0,
                height: 0,
                swizzle: IDENTITY,
                pending: false,
            });
        }
        let readback = frame.readback.as_mut().expect("created above");
        (readback.width, readback.height) = size;
        readback.swizzle = swizzle;
        readback.pending = true;
        let region = [vk::BufferImageCopy {
            image_subresource: first_layer(vk::ImageAspectFlags::COLOR),
            image_extent: vk::Extent3D {
                width: size.0,
                height: size.1,
                depth: 1,
            },
            ..Default::default()
        }];
        // SAFETY: the buffer holds `size` texels and the image is in the general layout.
        unsafe {
            self.gpu.device.cmd_copy_image_to_buffer(
                frame.draws,
                staging.image,
                vk::ImageLayout::GENERAL,
                readback.buffer.buffer,
                &region,
            );
        }
        self.barrier(self.draws());
        self.picture = Some(staging);
        Ok(())
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.workers.finish();
        let device = &self.gpu.device;
        // SAFETY: the device is idle before anything is destroyed, each object once.
        unsafe {
            let _ = device.device_wait_idle();
            for (_, module) in std::iter::from_fn(|| self.new_shaders.take()) {
                if let Ok(module) = module {
                    device.destroy_shader_module(module, None);
                }
            }
            for (_, pipeline) in std::iter::from_fn(|| self.new_pipelines.take()) {
                if let Some(pipeline) = pipeline {
                    device.destroy_pipeline(pipeline, None);
                }
            }
            for pipeline in self.pipelines.values().flatten() {
                device.destroy_pipeline(*pipeline, None);
            }
            for layout in self.layouts.values() {
                device.destroy_pipeline_layout(layout.pipeline, None);
                for set in layout.textures {
                    device.destroy_descriptor_set_layout(set, None);
                }
            }
            device.destroy_descriptor_set_layout(self.system_layout, None);
            for shader in self.shaders.values().flatten() {
                if let Some(module) = shader.module {
                    device.destroy_shader_module(module, None);
                }
            }
            for sampler in self.samplers.values() {
                device.destroy_sampler(*sampler, None);
            }
        }
        for (_, image) in self.targets.drain() {
            self.gpu.destroy_image(image);
        }
        for image in {
            let kept = self.fallback.drain(..).chain(self.spare.drain(..));
            kept.chain(self.picture.take())
        } {
            self.gpu.destroy_image(image);
        }
        for (_, texture) in self.textures.drain() {
            self.gpu.destroy_image(texture.image);
        }
        for (_, resolved) in self.resolved.drain() {
            self.gpu.destroy_image(resolved.image);
            if let Some(raw) = resolved.raw {
                self.gpu.destroy_image(raw);
            }
            for (_, (image, _)) in resolved.sized {
                self.gpu.destroy_image(image);
            }
        }
        for frame in self.frames.drain(..) {
            self.gpu.destroy_frame(frame);
        }
        self.gpu.destroy_buffer(&self.depth_buffer);
        self.gpu.destroy_buffer(&self.memory);
        self.edram.destroy(&self.gpu);
        if let Some(timings) = &self.timings {
            timings.destroy(&self.gpu);
        }
    }
}

fn resolved_range(address: u32, image: &Image, format: u8) -> (u32, u32) {
    let (block, bytes_log2) = texture::block_layout(format);
    let texels = image.width.next_multiple_of(32) * image.height.next_multiple_of(32);
    (address, (texels / (block * block)) << bytes_log2)
}

fn window_offset(registers: &[u32]) -> (f32, f32) {
    if registers[reg::PA_SU_SC_MODE_CNTL] >> 16 & 1 == 0 {
        return (0.0, 0.0);
    }
    let offset = registers[reg::PA_SC_WINDOW_OFFSET];
    (
        sign_extend(offset, 15) as f32,
        sign_extend(offset >> 16, 15) as f32,
    )
}

/// Window scissor with its offset, clamped to the surface; `None` if empty.
fn scissor(registers: &[u32], width: u32, height: u32) -> Option<vk::Rect2D> {
    let (tl, br) = (
        registers[reg::PA_SC_WINDOW_SCISSOR_TL],
        registers[reg::PA_SC_WINDOW_SCISSOR_BR],
    );
    let (offset_x, offset_y) = if tl >> 31 == 0 {
        let offset = registers[reg::PA_SC_WINDOW_OFFSET];
        (sign_extend(offset, 15), sign_extend(offset >> 16, 15))
    } else {
        (0, 0)
    };
    let place = |value: u32, offset: i32, limit: u32| {
        ((value & 0x3FFF) as i32 + offset).clamp(0, limit as i32) as u32
    };
    let (left, top) = (
        place(tl, offset_x, width),
        place(tl >> 16, offset_y, height),
    );
    let (right, bottom) = (
        place(br, offset_x, width),
        place(br >> 16, offset_y, height),
    );
    (left < right && top < bottom).then(|| vk::Rect2D {
        offset: vk::Offset2D {
            x: left as i32,
            y: top as i32,
        },
        extent: vk::Extent2D {
            width: right - left,
            height: bottom - top,
        },
    })
}

/// The pixels a resolve covers: Direct3D 9 writes the rectangle's three vertices to vf0.
fn resolve_rectangle(registers: &[u32], read: ReadMemory<'_>) -> Option<(u32, u32, u32, u32)> {
    let (address, info) = (
        registers[reg::FETCH_CONSTANTS],
        registers[reg::FETCH_CONSTANTS + 1],
    );
    if address & 3 != 3 || info >> 2 & 0xFF_FFFF != 6 {
        return None;
    }
    let mut bytes = [0_u8; 24];
    if read.read(address & 0x1FFF_FFFC, &mut bytes) != 24 {
        return None;
    }
    let half = if registers[reg::PA_SU_VTX_CNTL] & 1 == 0 {
        0.5
    } else {
        0.0
    };
    let (offset_x, offset_y) = window_offset(registers);
    let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
    for (index, word) in bytes.chunks_exact(4).enumerate() {
        let word = [word[0], word[1], word[2], word[3]];
        let value = f32::from_bits(match info & 3 {
            2 => u32::from_be_bytes(word),
            _ => u32::from_le_bytes(word),
        }) + half
            + if index % 2 == 0 { offset_x } else { offset_y };
        low[index % 2] = low[index % 2].min(value);
        high[index % 2] = high[index % 2].max(value);
    }
    // Top-left rule: a pixel is covered when its center is.
    let edge = |value: f32| (value - 0.5).ceil().clamp(0.0, 8192.0) as u32;
    let bounds = scissor(registers, 8192, 8192)?;
    let (left, top) = (bounds.offset.x as u32, bounds.offset.y as u32);
    let (right, bottom) = (left + bounds.extent.width, top + bounds.extent.height);
    let (x0, y0) = (
        edge(low[0]).clamp(left, right),
        edge(low[1]).clamp(top, bottom),
    );
    let (x1, y1) = (
        edge(high[0]).clamp(left, right),
        edge(high[1]).clamp(top, bottom),
    );
    // Resolves work on 8x8 blocks.
    Some((
        x0 & !7,
        y0 & !7,
        x1.next_multiple_of(8),
        y1.next_multiple_of(8),
    ))
}

/// The clear value register interpreted in the render target's own packing.
fn clear_color(format: u8, high: u32, low: u32) -> [f32; 4] {
    let bits = |value: u32, shift: u32, count: u32| value >> shift & ((1 << count) - 1);
    let half = |value: u32| half_to_f32((value & 0xFFFF) as u16);
    match format {
        0 => std::array::from_fn(|index| bits(high, 8 * index as u32, 8) as f32 / 255.0),
        2 => [
            bits(high, 0, 10) as f32 / 1023.0,
            bits(high, 10, 10) as f32 / 1023.0,
            bits(high, 20, 10) as f32 / 1023.0,
            (high >> 30) as f32 / 3.0,
        ],
        3 => [
            float_7e3(bits(high, 0, 10)),
            float_7e3(bits(high, 10, 10)),
            float_7e3(bits(high, 20, 10)),
            (high >> 30) as f32 / 3.0,
        ],
        6 => [half(high), half(high >> 16), 0.0, 0.0],
        7 => [half(high), half(high >> 16), half(low), half(low >> 16)],
        14 => [f32::from_bits(high), 0.0, 0.0, 0.0],
        15 => [f32::from_bits(high), f32::from_bits(low), 0.0, 0.0],
        _ => [0.0; 4],
    }
}

/// Clears depth and stencil to a word of guest memory.
fn depth_clear(raw: u32, float: bool) -> vk::ClearAttachment {
    vk::ClearAttachment {
        aspect_mask: vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL,
        color_attachment: 0,
        clear_value: vk::ClearValue {
            depth_stencil: vk::ClearDepthStencilValue {
                depth: texture::depth24(raw >> 8, float).clamp(0.0, 1.0),
                stencil: raw & 0xFF,
            },
        },
    }
}

/// What a draw of the Direct3D library's clear shader does to its surfaces.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ClearDraw {
    /// The pixel rows it touches.
    rows: (u32, u32),
    /// Nothing the surfaces held in these rows survives.
    overwrites: bool,
    /// The word it leaves all over those rows of the depth surface, if known.
    depth: Option<u32>,
}

/// The positions the clear shader fetches for the vertices of `list`.
fn clear_corners(registers: &[u32], list: &[u32], read: ReadMemory<'_>) -> Option<Vec<[f32; 3]>> {
    let mut corners = vec![[0_f32; 3]; list.len()];
    let fetch = &registers[reg::FETCH_CONSTANTS..reg::FETCH_CONSTANTS + 2];
    let offset = sign_extend(registers[reg::VGT_INDX_OFFSET], 24) as u32;
    for (corner, index) in corners.iter_mut().zip(list) {
        let vertex = index.wrapping_add(offset) & 0xFF_FFFF;
        let mut bytes = [0; 12];
        let address = (fetch[0] & 0x1FFF_FFFC).checked_add(vertex.checked_mul(28)?)?;
        if fetch[1] & 3 != 2 || read.read(address, &mut bytes) != bytes.len() {
            return None;
        }
        for (value, word) in corner.iter_mut().zip(bytes.chunks_exact(4)) {
            *value = f32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
    }
    Some(corners)
}

/// Works out what a rectangle of the clear shader covers from its vertices; `None` for anything
/// out of the ordinary.
fn clear_draw(
    registers: &[u32],
    pass: &Pass,
    pixel: Option<&TranslatedShader>,
    list: &[u32],
    scissor: vk::Rect2D,
    read: ReadMemory<'_>,
) -> Option<ClearDraw> {
    // Positions have to be pixels, without a viewport or a division.
    if list.len() != 3 || registers[reg::PA_CL_VTE_CNTL] & 0x3F != 0 {
        return None;
    }
    let corners: [[f32; 3]; 3] = clear_corners(registers, list, read)?.try_into().ok()?;
    let (mut add_x, mut add_y) = window_offset(registers);
    if registers[reg::PA_SU_VTX_CNTL] & 1 == 0 {
        // Direct3D 9 pixel centers sit at integer coordinates.
        add_x += 0.5;
        add_y += 0.5;
    }
    // The extent along one axis of the upright rectangle the corners belong to.
    let span = |axis: usize, add: f32| {
        let values = corners.map(|corner| corner[axis]);
        let low = values.into_iter().fold(f32::INFINITY, f32::min);
        let high = values.into_iter().fold(f32::NEG_INFINITY, f32::max);
        values
            .iter()
            .all(|value| *value == low || *value == high)
            .then_some((low + add, high + add))
    };
    let ((left, right), (top, bottom)) = (span(0, add_x)?, span(1, add_y)?);
    let first = scissor.offset.y as u32;
    let last = first + scissor.extent.height;
    let rows = (
        first.max(top.floor().max(0.0) as u32),
        last.min(bottom.ceil().max(0.0) as u32),
    );
    if rows.0 >= rows.1 {
        return None;
    }
    let whole_rows = pass
        .colors
        .iter()
        .chain([&pass.depth])
        .flatten()
        .all(|key| {
            scissor.offset.x == 0
                && left <= 0.0
                && scissor.extent.width.min(right as u32) >= key.pitch
        })
        && top.fract() == 0.0
        && bottom.fract() == 0.0;

    let color_control = registers[reg::RB_COLORCONTROL];
    let alpha_test = color_control & 8 != 0 && color_control & 7 != 7;
    let drops = pixel.is_some_and(|info| {
        let tests = info.color_exports & 1 != 0 && (alpha_test || color_control & 0x10 != 0);
        info.writes_depth || info.discards || tests
    });
    let colors = pass.colors.iter().enumerate().all(|(index, key)| {
        key.is_none()
            || registers[reg::RB_COLOR_MASK] >> (4 * index) & 0xF == 0xF
                && registers[reg::RB_BLENDCONTROL[index]] & 0x1FFF_1FFF == 0x0001_0001
    });
    let depth_control = registers[reg::RB_DEPTHCONTROL];
    let stencil = depth_control & 1 != 0;
    let passes = (depth_control & 2 == 0 || depth_control >> 4 & 7 == 7)
        && (!stencil || depth_control >> 8 & 7 == 7);
    let writes_depth = pass.depth.is_none() || depth_control & 6 == 6;
    let clipped = registers[reg::PA_CL_CLIP_CNTL] >> 16 & 1 == 0
        && corners
            .iter()
            .any(|corner| !(0.0..=1.0).contains(&corner[2]));
    let overwrites = whole_rows && !drops && colors && passes && writes_depth && !clipped;

    let depth = corners[0][2];
    let flat = corners.iter().all(|corner| corner[2] == depth);
    let reference = registers[reg::RB_STENCILREFMASK];
    let stencil = match (stencil, depth_control >> 14 & 7) {
        // That memory keeps old bits, which nothing should rely on.
        (false, _) => Some(0),
        (true, 2) if reference >> 16 & 0xFF == 0xFF => Some(reference & 0xFF),
        _ => None,
    };
    let float = registers[reg::RB_DEPTH_INFO] >> 16 & 1 != 0;
    let depth = stencil
        .filter(|_| overwrites && flat && depth.is_finite())
        .map(|stencil| texture::encode_depth24(depth.clamp(0.0, 1.0), float) << 8 | stencil);
    Some(ClearDraw {
        rows,
        overwrites,
        depth,
    })
}

fn half_to_f32(value: u16) -> f32 {
    let sign = if value >> 15 != 0 { -1.0 } else { 1.0 };
    let (exponent, mantissa) = (i32::from(value >> 10 & 31), f32::from(value & 0x3FF));
    if exponent == 0 {
        sign * mantissa * 2_f32.powi(-24)
    } else {
        sign * (1.0 + mantissa / 1024.0) * 2_f32.powi(exponent - 15)
    }
}

fn create_pipeline(
    device: &ash::Device,
    key: &PipelineKey,
    vertex: vk::ShaderModule,
    pixel: Option<vk::ShaderModule>,
    layout: vk::PipelineLayout,
) -> Result<vk::Pipeline, vk::Result> {
    let stage = |stage, module| {
        vk::PipelineShaderStageCreateInfo::default()
            .stage(stage)
            .module(module)
            .name(c"main")
    };
    let mut stages = vec![stage(vk::ShaderStageFlags::VERTEX, vertex)];
    if let Some(pixel) = pixel {
        stages.push(stage(vk::ShaderStageFlags::FRAGMENT, pixel));
    }
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(match key.class {
        1 => vk::PrimitiveTopology::LINE_LIST,
        _ => vk::PrimitiveTopology::TRIANGLE_LIST,
    });
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .depth_clamp_enable(key.depth_clamp)
        .line_width(1.0);
    let samples = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let depth = vk::PipelineDepthStencilStateCreateInfo::default();
    let count = key
        .colors
        .iter()
        .rposition(Option::is_some)
        .map_or(0, |last| last + 1);
    let blends: Vec<_> = (0..count)
        .map(|index| blend_state(key.blend[index], key.mask >> (4 * index) & 0xF))
        .collect();
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blends);
    let dynamic_states = [
        vk::DynamicState::VIEWPORT,
        vk::DynamicState::SCISSOR,
        vk::DynamicState::CULL_MODE,
        vk::DynamicState::FRONT_FACE,
        vk::DynamicState::DEPTH_TEST_ENABLE,
        vk::DynamicState::DEPTH_WRITE_ENABLE,
        vk::DynamicState::DEPTH_COMPARE_OP,
        vk::DynamicState::DEPTH_BIAS_ENABLE,
        vk::DynamicState::DEPTH_BIAS,
        vk::DynamicState::STENCIL_TEST_ENABLE,
        vk::DynamicState::STENCIL_OP,
        vk::DynamicState::STENCIL_COMPARE_MASK,
        vk::DynamicState::STENCIL_WRITE_MASK,
        vk::DynamicState::STENCIL_REFERENCE,
        vk::DynamicState::BLEND_CONSTANTS,
    ];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let formats: Vec<_> = key.colors[..count]
        .iter()
        .map(|format| format.unwrap_or(vk::Format::UNDEFINED))
        .collect();
    let depth_format = if key.depth {
        vk::Format::D32_SFLOAT_S8_UINT
    } else {
        vk::Format::UNDEFINED
    };
    let mut rendering = vk::PipelineRenderingCreateInfo::default()
        .color_attachment_formats(&formats)
        .depth_attachment_format(depth_format)
        .stencil_attachment_format(depth_format);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&samples)
        .depth_stencil_state(&depth)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push_next(&mut rendering);
    // SAFETY: every referenced state object outlives the call; modules match the layout. Modules
    // and layouts are destroyed only after the workers have ended.
    let result =
        unsafe { device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None) };
    match result {
        Ok(pipelines) => Ok(pipelines[0]),
        Err((_, error)) => Err(error),
    }
}

fn blend_state(control: u32, mask: u32) -> vk::PipelineColorBlendAttachmentState {
    let factor = |value: u32| match value & 0x1F {
        1 => vk::BlendFactor::ONE,
        4 => vk::BlendFactor::SRC_COLOR,
        5 => vk::BlendFactor::ONE_MINUS_SRC_COLOR,
        6 => vk::BlendFactor::SRC_ALPHA,
        7 => vk::BlendFactor::ONE_MINUS_SRC_ALPHA,
        8 => vk::BlendFactor::DST_COLOR,
        9 => vk::BlendFactor::ONE_MINUS_DST_COLOR,
        10 => vk::BlendFactor::DST_ALPHA,
        11 => vk::BlendFactor::ONE_MINUS_DST_ALPHA,
        12 => vk::BlendFactor::CONSTANT_COLOR,
        13 => vk::BlendFactor::ONE_MINUS_CONSTANT_COLOR,
        14 => vk::BlendFactor::CONSTANT_ALPHA,
        15 => vk::BlendFactor::ONE_MINUS_CONSTANT_ALPHA,
        16 => vk::BlendFactor::SRC_ALPHA_SATURATE,
        _ => vk::BlendFactor::ZERO,
    };
    let operation = |value: u32| match value & 7 {
        1 => vk::BlendOp::SUBTRACT,
        2 => vk::BlendOp::MIN,
        3 => vk::BlendOp::MAX,
        4 => vk::BlendOp::REVERSE_SUBTRACT,
        _ => vk::BlendOp::ADD,
    };
    vk::PipelineColorBlendAttachmentState {
        // One, zero, add on both halves is a plain write.
        blend_enable: u32::from(control != 0x0001_0001 && control != 0),
        src_color_blend_factor: factor(control),
        dst_color_blend_factor: factor(control >> 8),
        color_blend_op: operation(control >> 5),
        src_alpha_blend_factor: factor(control >> 16),
        dst_alpha_blend_factor: factor(control >> 24),
        alpha_blend_op: operation(control >> 21),
        color_write_mask: vk::ColorComponentFlags::from_raw(mask),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_are_selected_as_the_swizzle_says() {
        let texels = [1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(
            select_components(&texels, [2, 1, 0, 3]),
            [3, 2, 1, 255, 7, 6, 5, 255]
        );
        assert_eq!(
            select_components(&texels, [3, 4, 5, 0]),
            [4, 0, 255, 255, 8, 0, 255, 255]
        );
    }

    #[test]
    fn strips_fans_and_quads_become_lists() {
        let strip = list_indices(6, &[0, 1, 2, 3], None).unwrap();
        assert_eq!((strip.0, &*strip.1), (2, &[0, 1, 2, 2, 1, 3][..]));
        let restarted = list_indices(6, &[0, 1, 2, 0xFFFF, 3, 4, 5], Some(0xFFFF)).unwrap();
        assert_eq!(*restarted.1, [0, 1, 2, 3, 4, 5]);
        assert_eq!(
            *list_indices(5, &[7, 8, 9, 10], None).unwrap().1,
            [7, 8, 9, 7, 9, 10]
        );
        assert_eq!(
            *list_indices(13, &[0, 1, 2, 3], None).unwrap().1,
            [0, 1, 2, 0, 2, 3]
        );
        assert!(list_indices(0x11, &[0], None).is_none());
    }

    #[test]
    fn clear_values_follow_the_target_packing() {
        assert_eq!(clear_color(0, 0xFF00_00FF, 0), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(clear_color(7, 0x3C00_0000, 0x3C00), [0.0, 1.0, 1.0, 0.0]);
        assert_eq!(float_7e3(0x180), 1.0);
    }

    #[test]
    fn the_scissor_follows_the_window_offset() {
        let mut registers = vec![0; 0x5000];
        registers[reg::PA_SC_WINDOW_SCISSOR_BR] = 1280 | 720 << 16;
        let whole = scissor(&registers, 1280, 1024).unwrap();
        assert_eq!((whole.extent.width, whole.extent.height), (1280, 720));
        // A second tile starts 352 lines down.
        registers[reg::PA_SC_WINDOW_OFFSET] = ((-352_i32) as u32 & 0x7FFF) << 16;
        assert_eq!(scissor(&registers, 1280, 1024).unwrap().extent.height, 368);
    }
}
