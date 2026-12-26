//! The guest's render target memory (EDRAM). Titles read what one surface left there through
//! another with a different format, sample count or base: depth as color, or a surface as one of
//! half the size with four samples a pixel, to shrink it. Each surface is an image of its own
//! here, so every tile has an owner, and what it holds moves when another surface needs it.

use super::device::{Buffer, Frame, Gpu, GpuResult, Image, first_layer};
use super::{EDRAM_TILES, TargetKey, translator};
use ash::vk;
use xenia_core::fast_hash::FastMap;

/// Words of one tile: 80x16 samples of 32 bits.
const TILE_WORDS: u64 = 80 * 16;
/// Room for every tile as 64-bit texels and stencil bytes, with whole rows around the range.
const TEXEL_BYTES: u64 = 48 << 20;
const DEPTH_FORMAT: u32 = 32;

pub struct Edram {
    owners: Vec<Option<TargetKey>>,
    /// Tiles a clear left with the same word all over, until their owner draws there again.
    fills: Vec<Option<u32>>,
    /// A range of tiles each surface surely owns, to skip looking at them one by one.
    claimed: FastMap<TargetKey, (u32, u32)>,
    memory: Buffer,
    texels: Buffer,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    module: vk::ShaderModule,
    pipeline: vk::Pipeline,
}

/// A range of tiles, counted from the base of a surface, that has to move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Move {
    pub from: TargetKey,
    pub from_tiles: (u32, u32),
    pub to_tiles: (u32, u32),
    /// The word all of the memory holds, if it was cleared and not touched since.
    pub fill: Option<u32>,
}

impl TargetKey {
    /// Pixels in a tile.
    fn tile_pixels(self) -> (u32, u32) {
        let (x, y) = self.sample_shift();
        (80 >> (x + u32::from(self.is_wide())), 16 >> y)
    }

    /// The rows of tiles that pixel rows `top..bottom` touch.
    fn tile_rows(self, (top, bottom): (u32, u32)) -> (u32, u32) {
        let height = self.tile_pixels().1;
        (top / height, bottom.div_ceil(height))
    }
}

impl Edram {
    pub fn new(gpu: &Gpu) -> Result<Self, String> {
        let failed = |error: vk::Result| format!("EDRAM setup: {error}");
        let spirv = translator::compile(include_str!("edram.wgsl"))
            .map_err(|error| format!("EDRAM shader: {error:?}"))?;
        let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let copies = vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
        let binding = |index, kind| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(index)
                .descriptor_type(kind)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let bindings = [
            binding(0, vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC),
            binding(1, vk::DescriptorType::STORAGE_BUFFER),
            binding(2, vk::DescriptorType::STORAGE_BUFFER),
        ];
        let device = &gpu.device;
        // SAFETY: plain creation on a live device from borrowed descriptions.
        unsafe {
            let set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                    None,
                )
                .map_err(failed)?;
            let layouts = [set_layout];
            let layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts),
                    None,
                )
                .map_err(failed)?;
            let module = device
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&spirv), None)
                .map_err(failed)?;
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .name(c"main");
            let pipeline = device
                .create_compute_pipelines(
                    vk::PipelineCache::null(),
                    &[vk::ComputePipelineCreateInfo::default()
                        .stage(stage)
                        .layout(layout)],
                    None,
                )
                .map_err(|(_, error)| failed(error))?[0];
            Ok(Self {
                owners: vec![None; EDRAM_TILES as usize],
                fills: vec![None; EDRAM_TILES as usize],
                claimed: FastMap::default(),
                memory: gpu
                    .local_buffer(u64::from(EDRAM_TILES) * TILE_WORDS * 4, storage)
                    .map_err(failed)?,
                texels: gpu
                    .local_buffer(TEXEL_BYTES, storage | copies)
                    .map_err(failed)?,
                set_layout,
                layout,
                module,
                pipeline,
            })
        }
    }

    /// Makes `key` the owner of the tiles under pixel rows `rows`, up to EDRAM tile `limit` and
    /// but for those in `taken`, and adds them there. Returns what has to be brought from other
    /// surfaces first; with `overwrites`, only what lies under rows of tiles `rows` covers in part.
    pub fn claim(
        &mut self,
        key: TargetKey,
        rows: (u32, u32),
        limit: u32,
        taken: &mut Vec<(u32, u32)>,
        overwrites: bool,
    ) -> Vec<Move> {
        let mut moves = claim(
            &mut self.owners,
            &mut self.fills,
            &mut self.claimed,
            key,
            rows,
            limit,
            taken,
        );
        if overwrites && covers_tiles(key, rows) {
            moves.clear();
        }
        moves
    }

    /// Notes that a clear just left `word` everywhere under pixel rows `rows` of `key`.
    pub fn fill(&mut self, key: TargetKey, rows: (u32, u32), word: u32) {
        fill(
            &self.owners,
            &mut self.fills,
            &mut self.claimed,
            key,
            rows,
            word,
        );
    }

    /// The descriptor set of one frame.
    pub fn frame_set(&self, gpu: &Gpu, frame: &Frame) -> GpuResult<vk::DescriptorSet> {
        let layouts = [self.set_layout];
        let info = |buffer, range| {
            [vk::DescriptorBufferInfo::default()
                .buffer(buffer)
                .range(range)]
        };
        let job = info(frame.upload.buffer, 48);
        let texels = info(self.texels.buffer, vk::WHOLE_SIZE);
        let memory = info(self.memory.buffer, vk::WHOLE_SIZE);
        // SAFETY: the pool was just reset; the infos cover live buffers.
        unsafe {
            let set = gpu.device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(frame.descriptors)
                    .set_layouts(&layouts),
            )?[0];
            let write = |binding, kind, info| {
                vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(binding)
                    .descriptor_type(kind)
                    .buffer_info(info)
            };
            let storage = vk::DescriptorType::STORAGE_BUFFER;
            gpu.device.update_descriptor_sets(
                &[
                    write(0, vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC, &job),
                    write(1, storage, &texels),
                    write(2, storage, &memory),
                ],
                &[],
            );
            Ok(set)
        }
    }

    /// The rectangles of `image` that hold tiles `first..last` of `key`, as buffer copies.
    pub fn regions(
        key: TargetKey,
        (first, last): (u32, u32),
        image: &Image,
    ) -> Vec<(u64, vk::Rect2D)> {
        let (width, height) = key.tile_pixels();
        let row_tiles = key.row_tiles();
        let top = first / row_tiles;
        let mut regions = Vec::new();
        let mut tile = first;
        while tile < last {
            let (row, column) = (tile / row_tiles, tile % row_tiles);
            // Whole rows go together.
            let rows = if column == 0 {
                ((last - tile) / row_tiles).max(1)
            } else {
                1
            };
            let end = last.min(tile - column + rows * row_tiles);
            let columns = if rows > 1 { row_tiles } else { end - tile };
            let (x, y) = (column * width, row * height);
            if x < image.width && y < image.height {
                let extent = vk::Extent2D {
                    width: (columns * width).min(image.width - x),
                    height: (rows * height).min(image.height - y),
                };
                let texel = (row - top) * height * row_tiles * width + x;
                let offset = vk::Offset2D {
                    x: x as i32,
                    y: y as i32,
                };
                regions.push((u64::from(texel), vk::Rect2D { offset, extent }));
            }
            tile = end;
        }
        regions
    }

    /// Records the copies between `image` and the texel buffer, by aspect.
    fn copies(&self, key: TargetKey, tiles: (u32, u32), image: &Image) -> Vec<vk::BufferImageCopy> {
        let row_length = key.row_tiles() * key.tile_pixels().0;
        let (bytes, stencil) = (texel_bytes(key), Self::stencil_offset(key, tiles));
        let mut copies = Vec::new();
        for (texel, area) in Self::regions(key, tiles, image) {
            let mut copy = |aspect, offset| {
                copies.push(vk::BufferImageCopy {
                    buffer_offset: offset,
                    buffer_row_length: row_length,
                    buffer_image_height: 0,
                    image_subresource: first_layer(aspect),
                    image_offset: vk::Offset3D {
                        x: area.offset.x,
                        y: area.offset.y,
                        z: 0,
                    },
                    image_extent: vk::Extent3D {
                        width: area.extent.width,
                        height: area.extent.height,
                        depth: 1,
                    },
                });
            };
            if key.color.is_some() {
                copy(vk::ImageAspectFlags::COLOR, texel * bytes);
            } else {
                copy(vk::ImageAspectFlags::DEPTH, texel * bytes);
                copy(vk::ImageAspectFlags::STENCIL, stencil + texel);
            }
        }
        copies
    }

    /// Where the stencil bytes follow the depths of a range, in bytes.
    fn stencil_offset(key: TargetKey, (first, last): (u32, u32)) -> u64 {
        let rows = (last - 1) / key.row_tiles() - first / key.row_tiles() + 1;
        u64::from(rows * key.row_tiles()) * TILE_WORDS * 4
    }

    /// Records the conversion of tiles `tiles` of `key` between texels and EDRAM.
    #[allow(clippy::too_many_arguments)]
    fn convert(
        &self,
        gpu: &Gpu,
        frame: &mut Frame,
        key: TargetKey,
        tiles: (u32, u32),
        load: bool,
        float_depth: bool,
        swap_halves: bool,
    ) {
        let (shift_x, shift_y) = key.sample_shift();
        let job = [
            u32::from(load),
            key.color.map_or(DEPTH_FORMAT, u32::from),
            u32::from(float_depth),
            u32::from(swap_halves),
            key.base,
            key.row_tiles(),
            tiles.0,
            tiles.1 - tiles.0,
            shift_x,
            shift_y,
            u32::from(key.is_wide()),
            (Self::stencil_offset(key, tiles) / 4) as u32,
        ];
        let offset = frame.upload_words(&job, 256) as u32;
        let (width, height) = key.tile_pixels();
        let commands = frame.draws;
        // SAFETY: outside a pass; the set matches the layout and lives as long as the frame.
        unsafe {
            gpu.device
                .cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.pipeline);
            gpu.device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &[frame.edram_set],
                &[offset],
            );
            gpu.device.cmd_dispatch(
                commands,
                width.div_ceil(16),
                height.div_ceil(4),
                (tiles.1 - tiles.0).div_ceil(8),
            );
        }
        barrier(gpu, commands);
    }

    /// Writes tiles of a surface to EDRAM. Outside a pass.
    pub fn store(
        &self,
        gpu: &Gpu,
        frame: &mut Frame,
        key: TargetKey,
        image: &Image,
        tiles: (u32, u32),
        float_depth: bool,
    ) {
        let copies = self.copies(key, tiles, image);
        if copies.is_empty() {
            return;
        }
        // SAFETY: the regions lie inside the general-layout image and the buffer.
        unsafe {
            gpu.device.cmd_copy_image_to_buffer(
                frame.draws,
                image.image,
                vk::ImageLayout::GENERAL,
                self.texels.buffer,
                &copies,
            );
        }
        barrier(gpu, frame.draws);
        let depth = key.color.is_none();
        self.convert(gpu, frame, key, tiles, false, float_depth, depth);
    }

    /// Reads tiles of a surface from EDRAM. Outside a pass.
    pub fn load(
        &self,
        gpu: &Gpu,
        frame: &mut Frame,
        key: TargetKey,
        image: &Image,
        tiles: (u32, u32),
        float_depth: bool,
    ) {
        let copies = self.copies(key, tiles, image);
        if copies.is_empty() {
            return;
        }
        let depth = key.color.is_none();
        self.convert(gpu, frame, key, tiles, true, float_depth, depth);
        // SAFETY: the regions lie inside the general-layout image and the buffer.
        unsafe {
            gpu.device.cmd_copy_buffer_to_image(
                frame.draws,
                self.texels.buffer,
                image.image,
                vk::ImageLayout::GENERAL,
                &copies,
            );
        }
        barrier(gpu, frame.draws);
    }

    /// Copies a rectangle of a depth surface to an 8_8_8_8 image as the raw words a title sees
    /// when it samples the resolved depth in that format. Outside a pass.
    #[allow(clippy::too_many_arguments)]
    pub fn copy_raw_depth(
        &self,
        gpu: &Gpu,
        frame: &mut Frame,
        key: TargetKey,
        source: &Image,
        target: &Image,
        origin: (u32, u32),
        position: (u32, u32),
        extent: (u32, u32),
        float_depth: bool,
    ) {
        let rows = key.tile_rows((origin.1, origin.1 + extent.1));
        let limit = EDRAM_TILES - key.base;
        let tiles = (
            (rows.0 * key.row_tiles()).min(limit),
            (rows.1 * key.row_tiles()).min(limit),
        );
        if tiles.0 >= tiles.1 {
            return;
        }
        self.store(gpu, frame, key, source, tiles, float_depth);
        let raw = TargetKey {
            color: Some(0),
            ..key
        };
        self.convert(gpu, frame, raw, tiles, true, false, true);
        let (width, height) = key.tile_pixels();
        let row_length = key.row_tiles() * width;
        let texel = (origin.1 - rows.0 * height) * row_length + origin.0;
        let copy = [vk::BufferImageCopy {
            buffer_offset: u64::from(texel) * 4,
            buffer_row_length: row_length,
            buffer_image_height: 0,
            image_subresource: first_layer(vk::ImageAspectFlags::COLOR),
            image_offset: vk::Offset3D {
                x: position.0 as i32,
                y: position.1 as i32,
                z: 0,
            },
            image_extent: vk::Extent3D {
                width: extent.0,
                height: extent.1,
                depth: 1,
            },
        }];
        // SAFETY: callers keep the rectangle inside both images; its rows are in the buffer.
        unsafe {
            gpu.device.cmd_copy_buffer_to_image(
                frame.draws,
                self.texels.buffer,
                target.image,
                vk::ImageLayout::GENERAL,
                &copy,
            );
        }
        barrier(gpu, frame.draws);
    }

    pub fn destroy(&self, gpu: &Gpu) {
        // SAFETY: called once, with the device idle.
        unsafe {
            gpu.device.destroy_pipeline(self.pipeline, None);
            gpu.device.destroy_shader_module(self.module, None);
            gpu.device.destroy_pipeline_layout(self.layout, None);
            gpu.device
                .destroy_descriptor_set_layout(self.set_layout, None);
        }
        gpu.destroy_buffer(&self.memory);
        gpu.destroy_buffer(&self.texels);
    }
}

/// Bytes of one host texel, as `color_format` chooses it.
fn texel_bytes(key: TargetKey) -> u64 {
    if matches!(key.color, Some(3 | 5 | 7 | 15)) {
        8
    } else {
        4
    }
}

fn barrier(gpu: &Gpu, commands: vk::CommandBuffer) {
    let barrier = [vk::MemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
        .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
    let all = vk::PipelineStageFlags::ALL_COMMANDS;
    // SAFETY: recording command buffer, outside a pass.
    unsafe {
        gpu.device.cmd_pipeline_barrier(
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

/// Whether pixel rows `rows` consist of whole tiles.
fn covers_tiles(key: TargetKey, (top, bottom): (u32, u32)) -> bool {
    let height = key.tile_pixels().1;
    top % height == 0 && bottom % height == 0
}

fn fill(
    owners: &[Option<TargetKey>],
    fills: &mut [Option<u32>],
    claimed: &mut FastMap<TargetKey, (u32, u32)>,
    key: TargetKey,
    rows: (u32, u32),
    word: u32,
) {
    if !covers_tiles(key, rows) {
        return;
    }
    let (first, last) = key.tile_rows(rows);
    let place = |row: u32| (key.base + row * key.row_tiles()).min(EDRAM_TILES) as usize;
    for tile in place(first)..place(last) {
        if owners[tile] == Some(key) {
            fills[tile] = Some(word);
        }
    }
    // The next draw to the surface has to look at the tiles again.
    claimed.remove(&key);
}

fn claim(
    owners: &mut [Option<TargetKey>],
    fills: &mut [Option<u32>],
    claimed: &mut FastMap<TargetKey, (u32, u32)>,
    key: TargetKey,
    rows: (u32, u32),
    limit: u32,
    taken: &mut Vec<(u32, u32)>,
) -> Vec<Move> {
    let (first, last) = key.tile_rows(rows);
    let row_tiles = key.row_tiles();
    let start = (key.base + first * row_tiles).min(limit);
    let end = (key.base + last * row_tiles).min(limit);
    let free = !taken.iter().any(|(low, high)| start < *high && *low < end);
    let known = claimed.get(&key).copied();
    let mut moves: Vec<Move> = Vec::new();
    if !(free && known.is_some_and(|(low, high)| low <= start && end <= high)) {
        for place in start..end {
            if taken
                .iter()
                .any(|(low, high)| (*low..*high).contains(&place))
            {
                continue;
            }
            let previous = owners[place as usize].replace(key);
            let fill = fills[place as usize].take();
            let Some(from) = previous.filter(|previous| *previous != key) else {
                continue;
            };
            claimed.remove(&from);
            let (from_tile, tile) = (place - from.base, place - key.base);
            match moves.last_mut() {
                Some(last) if last.from == from && last.to_tiles.1 == tile && last.fill == fill => {
                    last.to_tiles.1 += 1;
                    last.from_tiles.1 += 1;
                }
                _ => moves.push(Move {
                    from,
                    from_tiles: (from_tile, from_tile + 1),
                    to_tiles: (tile, tile + 1),
                    fill,
                }),
            }
        }
        if free {
            let whole = match known {
                Some((low, high)) if low <= end && start <= high => (low.min(start), high.max(end)),
                _ => (start, end),
            };
            claimed.insert(key, whole);
        }
    }
    taken.push((start, end));
    moves
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface(base: u32, pitch: u32, samples: u32, color: Option<u8>) -> TargetKey {
        TargetKey {
            base,
            pitch,
            samples,
            color,
        }
    }

    #[test]
    fn the_transfer_shader_compiles() {
        translator::compile(include_str!("edram.wgsl")).expect("valid WGSL");
    }

    #[test]
    fn tiles_follow_the_surface_that_uses_them() {
        let mut owners = vec![None; EDRAM_TILES as usize];
        let mut fills = vec![None; EDRAM_TILES as usize];
        let mut claimed = FastMap::default();
        let mut take = |key, rows, limit, taken: &mut Vec<_>| {
            claim(
                &mut owners,
                &mut fills,
                &mut claimed,
                key,
                rows,
                limit,
                taken,
            )
        };
        let depth = surface(0, 1280, 0, None);
        let color = surface(720, 1280, 0, Some(3));
        let small = surface(720, 640, 2, Some(3));
        // One draw whose scissor reaches past the depth surface into the color one.
        let mut taken = Vec::new();
        assert_eq!(take(depth, (0, 2048), 720, &mut taken), []);
        assert_eq!(take(color, (0, 720), EDRAM_TILES, &mut taken), []);
        assert_eq!(taken, [(0, 720), (720, 1440)]);
        // The same memory as half the size with four samples a pixel.
        let moved = Move {
            from: color,
            from_tiles: (0, 720),
            to_tiles: (0, 720),
            fill: None,
        };
        assert_eq!(take(small, (0, 360), EDRAM_TILES, &mut Vec::new()), [moved]);
        assert_eq!(take(small, (0, 360), EDRAM_TILES, &mut Vec::new()), []);
        // A clear of everything with four samples, at the base of the depth surface.
        let clear = surface(0, 640, 2, None);
        let moves = take(clear, (0, 720), EDRAM_TILES, &mut Vec::new());
        assert_eq!(moves.len(), 2);
        assert_eq!((moves[0].from, moves[0].to_tiles), (depth, (0, 720)));
        assert_eq!((moves[1].from, moves[1].to_tiles), (small, (720, 1440)));
        assert_eq!(moves[1].from_tiles, (0, 720));
        // The depth surface takes back what it uses.
        let back = take(depth, (0, 720), EDRAM_TILES, &mut Vec::new());
        assert_eq!((back.len(), back[0].from), (1, clear));
    }

    #[test]
    fn cleared_tiles_carry_their_word_until_drawn_to() {
        let mut owners = vec![None; EDRAM_TILES as usize];
        let mut fills = vec![None; EDRAM_TILES as usize];
        let mut claimed = FastMap::default();
        let all = surface(0, 640, 2, None);
        let color = surface(512, 1280, 1, Some(0));
        let depth = surface(0, 1280, 1, None);
        macro_rules! take {
            ($key:expr, $rows:expr) => {
                claim(
                    &mut owners,
                    &mut fills,
                    &mut claimed,
                    $key,
                    $rows,
                    EDRAM_TILES,
                    &mut Vec::new(),
                )
            };
        }
        take!(all, (0, 1024));
        fill(&owners, &mut fills, &mut claimed, all, (0, 1024), 7);
        let moves = take!(color, (0, 256));
        assert_eq!((moves.len(), moves[0].fill), (1, Some(7)));
        // Drawn to since, the color no longer holds the cleared word.
        let moves = take!(all, (0, 1024));
        assert_eq!((moves.len(), moves[0].fill), (1, None));
        assert_eq!(moves[0].to_tiles, (512, 1024));
        // Nor does the rest of the surface that was cleared.
        let moves = take!(depth, (0, 256));
        assert_eq!((moves.len(), moves[0].fill), (1, None));
        // A clear that ends inside a row of tiles leaves nothing uniform to rely on.
        fill(&owners, &mut fills, &mut claimed, depth, (0, 255), 7);
        assert!(fills.iter().all(Option::is_none));
    }
}
