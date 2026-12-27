//! Guest texture layout: fetch constants, tiled and linear storage, packed mips, formats.
//! Canary's `texture_util.cc`, `texture_address.h` and `vulkan_texture_cache.cc` are the reference.

use ash::vk;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dimension {
    D2,
    D3,
    Cube,
}

/// Everything about a texture fetch constant that decides the image contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureKey {
    pub base: u32,
    pub mips: u32,
    pub format: u8,
    pub endian: u8,
    pub dimension: Dimension,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// Row pitch of the base level in texels.
    pub pitch: u32,
    pub tiled: bool,
    pub packed: bool,
    pub levels: u32,
    /// All color components are signed: the image uses a signed-normalized format.
    pub signed: bool,
}

/// How guest components map to a host format, and how blocks are converted.
#[derive(Clone, Copy, Debug)]
pub struct HostFormat {
    pub format: vk::Format,
    /// Host component read for guest x, y, z, w.
    pub swizzle: [u8; 4],
    pub conversion: Conversion,
    /// Host bytes per block after conversion.
    pub bytes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conversion {
    Copy,
    /// 24-bit depth in the high bits (unorm or 20e4 float) to a 32-bit float.
    Depth24 {
        float: bool,
    },
    /// 11/11/10-bit packed to four 16-bit components.
    Packed11 {
        ten_first: bool,
    },
    /// 4-bit alpha blocks to 8-bit texels (4x4 per block).
    Dxt3Alpha,
    /// Two-channel CTX1 blocks to 8-bit pairs (4x4 per block).
    Ctx1,
}

/// (texels per block side, log2 bytes per block).
pub fn block_layout(format: u8) -> (u32, u32) {
    match format {
        2 | 8 | 9 => (1, 0),
        3 | 4 | 5 | 10 | 15 | 24 | 27 | 30 => (1, 1),
        18 | 51 | 58 | 59 | 60 | 61 => (4, 3),
        19 | 20 | 49 | 52 | 53 => (4, 4),
        21 | 26 | 29 | 32 | 34 | 37 => (1, 3),
        35 | 38 => (1, 4),
        _ => (1, 2),
    }
}

pub fn host_format(format: u8, signed: bool) -> Option<HostFormat> {
    use vk::Format as F;
    const XYZW: [u8; 4] = [0, 1, 2, 3];
    const X: [u8; 4] = [0; 4];
    const XY: [u8; 4] = [0, 1, 1, 1];
    let pick = |unsigned, snorm| if signed { snorm } else { unsigned };
    let copy = |format, swizzle, bytes| {
        Some(HostFormat {
            format,
            swizzle,
            conversion: Conversion::Copy,
            bytes,
        })
    };
    match format {
        2 | 8 | 9 => copy(pick(F::R8_UNORM, F::R8_SNORM), X, 1),
        3 => copy(F::A1R5G5B5_UNORM_PACK16, [2, 1, 0, 3], 2),
        4 => copy(F::R5G6B5_UNORM_PACK16, [2, 1, 0, 0], 2),
        15 => copy(F::R4G4B4A4_UNORM_PACK16, [3, 2, 1, 0], 2),
        6 | 14 | 50 | 62 => copy(pick(F::R8G8B8A8_UNORM, F::R8G8B8A8_SNORM), XYZW, 4),
        7 | 54 => copy(F::A2B10G10R10_UNORM_PACK32, XYZW, 4),
        10 => copy(pick(F::R8G8_UNORM, F::R8G8_SNORM), XY, 2),
        16 | 55 | 17 | 56 => Some(HostFormat {
            format: pick(F::R16G16B16A16_UNORM, F::R16G16B16A16_SNORM),
            swizzle: [0, 1, 2, 2],
            conversion: Conversion::Packed11 {
                ten_first: matches!(format, 17 | 56),
            },
            bytes: 8,
        }),
        18 | 51 => copy(F::BC1_RGBA_UNORM_BLOCK, XYZW, 8),
        19 | 52 => copy(F::BC2_UNORM_BLOCK, XYZW, 16),
        20 | 53 => copy(F::BC3_UNORM_BLOCK, XYZW, 16),
        49 => copy(pick(F::BC5_UNORM_BLOCK, F::BC5_SNORM_BLOCK), XY, 16),
        59 => copy(pick(F::BC4_UNORM_BLOCK, F::BC4_SNORM_BLOCK), X, 8),
        58 => Some(HostFormat {
            format: F::R8_UNORM,
            swizzle: X,
            conversion: Conversion::Dxt3Alpha,
            bytes: 16,
        }),
        60 => Some(HostFormat {
            format: F::R8G8_UNORM,
            swizzle: XY,
            conversion: Conversion::Ctx1,
            bytes: 32,
        }),
        22 | 23 => Some(HostFormat {
            format: F::R32_SFLOAT,
            swizzle: X,
            conversion: Conversion::Depth24 {
                float: format == 23,
            },
            bytes: 4,
        }),
        24 => copy(pick(F::R16_UNORM, F::R16_SNORM), X, 2),
        13 | 25 => copy(pick(F::R16G16_UNORM, F::R16G16_SNORM), XY, 4),
        21 | 26 => copy(pick(F::R16G16B16A16_UNORM, F::R16G16B16A16_SNORM), XYZW, 8),
        27 | 30 => copy(F::R16_SFLOAT, X, 2),
        28 | 31 => copy(F::R16G16_SFLOAT, XY, 4),
        29 | 32 => copy(F::R16G16B16A16_SFLOAT, XYZW, 8),
        36 => copy(F::R32_SFLOAT, X, 4),
        37 => copy(F::R32G32_SFLOAT, XY, 8),
        38 => copy(F::R32G32B32A32_SFLOAT, XYZW, 16),
        _ => None,
    }
}

/// The six dwords of a texture fetch constant, or `None` if it holds no usable texture.
pub fn decode_fetch(words: &[u32; 6]) -> Option<TextureKey> {
    if words[0] & 3 != 2 {
        return None;
    }
    let dimension = match words[5] >> 9 & 3 {
        2 => Dimension::D3,
        3 => Dimension::Cube,
        _ => Dimension::D2,
    };
    let stacked = words[1] >> 10 & 1 != 0;
    let (width, height, depth) = match (words[5] >> 9 & 3, stacked) {
        (0, _) => ((words[2] & 0xFF_FFFF) + 1, 1, 1),
        (2, _) => (
            (words[2] & 0x7FF) + 1,
            (words[2] >> 11 & 0x7FF) + 1,
            (words[2] >> 22) + 1,
        ),
        (3, _) => ((words[2] & 0x1FFF) + 1, (words[2] >> 13 & 0x1FFF) + 1, 6),
        _ => ((words[2] & 0x1FFF) + 1, (words[2] >> 13 & 0x1FFF) + 1, 1),
    };
    let base = words[1] >> 12 << 12 & 0x1FFF_FFFF;
    let packed = words[5] >> 11 & 1 != 0;
    let mut mips = words[5] >> 12 << 12 & 0x1FFF_FFFF;
    if packed && base != 0 && packed_level(width, height) == 0 {
        mips = base;
    }
    let longest = width
        .max(height)
        .max(if dimension == Dimension::D3 { depth } else { 1 });
    let levels = if mips == 0 {
        1
    } else {
        (words[4] >> 6 & 0xF).min(longest.ilog2()) + 1
    };
    if base == 0 || width > 8192 {
        return None;
    }
    Some(TextureKey {
        base,
        mips: if levels > 1 { mips } else { 0 },
        format: (words[1] & 0x3F) as u8,
        endian: (words[1] >> 6 & 3) as u8,
        dimension,
        width,
        height,
        depth,
        pitch: (words[0] >> 22 & 0x1FF) << 5,
        tiled: words[0] >> 31 != 0,
        packed,
        levels,
        signed: words[0] >> 2 & 0x3F == 0b01_01_01,
    })
}

fn log2_ceil(value: u32) -> u32 {
    value.next_power_of_two().ilog2()
}

/// First level stored inside the shared 32x32 tail tile.
fn packed_level(width: u32, height: u32) -> u32 {
    log2_ceil(width.min(height)).saturating_sub(4)
}

/// Block offset of `level` inside the packed tail (x, y, z).
fn packed_offset(key: &TextureKey, level: u32, block: u32) -> (u32, u32, u32) {
    let first = packed_level(key.width, key.height);
    if !key.packed || level < first {
        return (0, 0, 0);
    }
    let (log2_width, log2_height) = (log2_ceil(key.width), log2_ceil(key.height));
    let wide = log2_width > log2_height.max(1);
    let step = level - first;
    let (mut x, mut y, mut z) = (0, 0, 0);
    if step < 3 {
        if wide {
            y = 16 >> step;
        } else {
            x = 16 >> step;
        }
    } else {
        let longest = if wide { log2_width } else { log2_height };
        let offset = (1_u32 << (longest - first)) >> (step - 2);
        if wide {
            x = offset;
        } else {
            y = offset;
        }
        if offset < 4 && key.dimension == Dimension::D3 {
            let log2_depth = log2_ceil(key.depth);
            z = if log2_depth > 1 + level {
                (log2_depth - level) * 4
            } else {
                4
            };
        }
    }
    (x / block, y / block, z)
}

fn combine(bytes: u32, bank: u32, pipe: u32, y: u32) -> u32 {
    (y & 1) << 4
        | pipe << 6
        | bank << 11
        | bytes & 0xF
        | (bytes >> 4 & 1) << 5
        | (bytes >> 5 & 7) << 8
        | bytes >> 8 << 12
}

pub fn tiled_2d(x: u32, y: u32, pitch: u32, bytes_log2: u32) -> u32 {
    let outer = ((y >> 5) * (pitch >> 5) + (x >> 5)) << 6;
    let inner = (y >> 1 & 7) << 3 | x & 7;
    combine(
        (outer | inner) << bytes_log2,
        y >> 4 & 1,
        x >> 3 & 3 ^ (y >> 3 & 1) << 1,
        y,
    )
}

fn tiled_3d(x: u32, y: u32, z: u32, pitch: u32, height: u32, bytes_log2: u32) -> u32 {
    let outer = (((z >> 2) * (height >> 4) + (y >> 4)) * (pitch >> 5) + (x >> 5)) << 7;
    let inner = (z & 3) << 5 | (y >> 1 & 3) << 3 | x & 7;
    let bank = (y >> 3 ^ z >> 2) & 1;
    combine(
        (outer | inner) << bytes_log2,
        bank,
        x >> 3 & 3 ^ bank << 1,
        y,
    )
}

/// Storage of one level: where it starts and how its blocks are laid out.
#[derive(Clone, Copy, Debug)]
struct LevelLayout {
    address: u32,
    pitch_blocks: u32,
    height_blocks: u32,
    slice_bytes: u32,
    /// Size of the whole level (all faces or depth slices).
    bytes: u32,
}

fn level_layout(key: &TextureKey, level: u32) -> LevelLayout {
    let (block, bytes_log2) = block_layout(key.format);
    let storage = |level: u32| {
        let (width, height, depth) = if level == 0 {
            (key.pitch.max(key.width), key.height, key.depth)
        } else {
            let size = |value: u32| (value.next_power_of_two() >> level).max(1);
            let depth = if key.dimension == Dimension::D3 {
                size(key.depth)
            } else {
                key.depth
            };
            (size(key.width), size(key.height), depth)
        };
        let mut pitch = width.div_ceil(block).next_multiple_of(32);
        if !key.tiled {
            // Linear rows are padded to 256 bytes.
            pitch = (pitch << bytes_log2).next_multiple_of(256) >> bytes_log2;
        }
        let height = height.div_ceil(block).next_multiple_of(32);
        let slice = (pitch * height) << bytes_log2;
        let (slice_bytes, bytes) = if key.dimension == Dimension::D3 {
            let depth = if key.tiled {
                depth.next_multiple_of(4)
            } else {
                depth
            };
            (slice, (slice * depth).next_multiple_of(4096))
        } else {
            let slice = slice.next_multiple_of(4096);
            (slice, slice * depth)
        };
        (pitch, height, slice_bytes, bytes)
    };
    let tail = if key.packed {
        packed_level(key.width, key.height)
    } else {
        u32::MAX
    };
    // Levels in the packed tail share the storage of the first one.
    let stored = level.min(tail);
    let mut address = if stored == 0 { key.base } else { key.mips };
    for previous in 1..stored {
        address += storage(previous).3;
    }
    let (pitch_blocks, height_blocks, slice_bytes, bytes) = storage(stored);
    LevelLayout {
        address,
        pitch_blocks,
        height_blocks,
        slice_bytes,
        bytes,
    }
}

/// Guest memory ranges the texture occupies: base level, then mips.
pub fn memory_ranges(key: &TextureKey) -> [(u32, u32); 2] {
    let base = level_layout(key, 0);
    if key.levels <= 1 || key.mips == key.base {
        return [(base.address, base.bytes), (0, 0)];
    }
    let last = level_layout(key, key.levels - 1);
    [
        (base.address, base.bytes),
        (key.mips, last.address + last.bytes - key.mips),
    ]
}

/// Copies `length` bytes, or those there are. The usual lengths are single moves.
fn copy_run(source: &[u8], target: &mut [u8], length: usize) {
    fn fixed<const N: usize>(source: &[u8], target: &mut [u8]) -> Option<()> {
        *target.first_chunk_mut::<N>()? = *source.first_chunk::<N>()?;
        Some(())
    }
    let done = match length {
        16 => fixed::<16>(source, target),
        8 => fixed::<8>(source, target),
        _ => None,
    };
    if done.is_none() {
        let length = length.min(source.len());
        target[..length].copy_from_slice(&source[..length]);
    }
}

fn swap_block(bytes: &mut [u8], endian: u8) {
    match endian {
        1 => bytes.chunks_exact_mut(2).for_each(|pair| pair.swap(0, 1)),
        2 => bytes.chunks_exact_mut(4).for_each(<[u8]>::reverse),
        3 => bytes
            .chunks_exact_mut(4)
            .for_each(|word| word.rotate_left(2)),
        _ => {}
    }
}

fn float_from_20e4(value: u32) -> f32 {
    let (exponent, mantissa) = (value >> 20, value & 0xF_FFFF);
    if exponent == 0 {
        return mantissa as f32 / 1_048_576.0 / 16384.0;
    }
    f32::from_bits((exponent + 112) << 23 | mantissa << 3)
}

/// Formats whose components are floats, for which "signed" changes nothing.
pub fn is_float(format: u8) -> bool {
    matches!(format, 22 | 23 | 27..=32 | 36..=38 | 62)
}

/// A 24-bit depth value, unorm or 20e4 float.
pub fn depth24(raw: u32, float: bool) -> f32 {
    if float {
        float_from_20e4(raw)
    } else {
        raw as f32 / 16_777_215.0
    }
}

/// The inverse of [`depth24`], for depths from 0 to 1.
pub fn encode_depth24(depth: f32, float: bool) -> u32 {
    if !float {
        return (depth * 16_777_215.0).round() as u32;
    }
    // 20 bits of mantissa and 4 of exponent, biased by 15; tiny values become zero.
    let bits = depth.to_bits();
    let exponent = bits >> 23 & 0xFF;
    if exponent <= 112 {
        0
    } else {
        (exponent - 112) << 20 | (bits >> 3 & 0xF_FFFF)
    }
}

fn convert(conversion: Conversion, block: &[u8], out: &mut [u8], row_bytes: usize) {
    let word =
        |at: usize| u32::from_le_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]]);
    match conversion {
        Conversion::Copy => out[..block.len()].copy_from_slice(block),
        Conversion::Depth24 { float } => {
            let depth = depth24(word(0) >> 8, float);
            out[..4].copy_from_slice(&depth.to_le_bytes());
        }
        Conversion::Packed11 { ten_first } => {
            let raw = word(0);
            let widths = if ten_first {
                [10, 11, 11]
            } else {
                [11, 11, 10]
            };
            let mut shift = 0;
            for (index, bits) in widths.into_iter().enumerate() {
                let value = raw >> shift & ((1 << bits) - 1);
                shift += bits;
                let wide = (value << (16 - bits) | value >> (2 * bits - 16)) as u16;
                out[index * 2..index * 2 + 2].copy_from_slice(&wide.to_le_bytes());
            }
            out[6..8].copy_from_slice(&u16::MAX.to_le_bytes());
        }
        Conversion::Dxt3Alpha => {
            for texel in 0..16 {
                let nibble = block[texel / 2] >> (texel % 2 * 4) & 0xF;
                out[texel / 4 * row_bytes + texel % 4] = nibble * 17;
            }
        }
        Conversion::Ctx1 => {
            let (a, b) = ([block[0], block[1]], [block[2], block[3]]);
            for texel in 0..16 {
                let select = word(4) >> (texel * 2) & 3;
                for channel in 0..2 {
                    let (low, high) = (u32::from(a[channel]), u32::from(b[channel]));
                    let value = match select {
                        0 => low,
                        1 => high,
                        2 => (2 * low + high) / 3,
                        _ => (low + 2 * high) / 3,
                    };
                    out[texel / 4 * row_bytes + texel % 4 * 2 + channel] = value as u8;
                }
            }
        }
    }
}

/// One mip level ready for `vkCmdCopyBufferToImage`: all faces or slices, tightly packed.
pub struct Level {
    pub offset: usize,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

/// Decodes every level into `out`. `read` copies guest bytes and may stop short at unmapped
/// memory, which then reads as zero.
pub fn load(
    key: &TextureKey,
    host: &HostFormat,
    read: &dyn Fn(u32, &mut [u8]) -> usize,
    out: &mut Vec<u8>,
) -> Vec<Level> {
    let (block, bytes_log2) = block_layout(key.format);
    let block_bytes = 1_usize << bytes_log2;
    // Formats decompressed to texels keep 4x4 blocks in the guest layout only.
    let expanded = matches!(host.conversion, Conversion::Dxt3Alpha | Conversion::Ctx1);
    let mut levels = Vec::new();
    let mut guest = Vec::new();
    let mut loaded = None;
    for level in 0..key.levels {
        let layout = level_layout(key, level);
        if loaded != Some(layout.address) {
            guest.clear();
            guest.resize(layout.bytes as usize, 0);
            read(layout.address, &mut guest);
            loaded = Some(layout.address);
        }
        let size = |value: u32| (value >> level).max(1);
        let (width, height) = (size(key.width), size(key.height));
        let depth = if key.dimension == Dimension::D3 {
            size(key.depth)
        } else {
            key.depth
        };
        let (columns, rows) = (width.div_ceil(block), height.div_ceil(block));
        let offset = out.len().next_multiple_of(16);
        let host_bytes = host.bytes as usize;
        // For expanded blocks a row of blocks is four rows of texels.
        let (row_bytes, block_step) = if expanded {
            (columns as usize * host_bytes / 4, host_bytes / 4)
        } else {
            (columns as usize * host_bytes, host_bytes)
        };
        let block_rows = if expanded { 4 } else { 1 };
        let slice_size = row_bytes * rows as usize * block_rows;
        out.resize(offset + slice_size * depth as usize, 0);
        let (x0, y0, z0) = packed_offset(key, level, block);
        let mut texel = [0_u8; 16];
        let copied = host.conversion == Conversion::Copy;
        // Neighbours that are next to each other in the guest's memory too.
        let run = match (copied, key.tiled) {
            (false, _) => 1,
            (true, true) => (16 >> bytes_log2).min(8),
            (true, false) => u32::MAX,
        };
        for z in 0..depth {
            for y in 0..rows {
                let row = offset + z as usize * slice_size + y as usize * block_rows * row_bytes;
                let mut next = 0;
                while next < columns {
                    let x = next;
                    let count = (run - (x + x0) % run).min(columns - x);
                    next += count;
                    let at = if !key.tiled {
                        let row = (y + y0) * layout.pitch_blocks + x + x0;
                        (z + z0) * layout.slice_bytes + (row << bytes_log2)
                    } else if key.dimension == Dimension::D3 {
                        tiled_3d(
                            x + x0,
                            y + y0,
                            z + z0,
                            layout.pitch_blocks,
                            layout.height_blocks,
                            bytes_log2,
                        )
                    } else {
                        z * layout.slice_bytes
                            + tiled_2d(x + x0, y + y0, layout.pitch_blocks, bytes_log2)
                    } as usize;
                    if copied {
                        let source = guest.get(at..).unwrap_or_default();
                        let target = &mut out[row + x as usize * block_bytes..];
                        copy_run(source, target, count as usize * block_bytes);
                        continue;
                    }
                    let Some(source) = guest.get(at..at + block_bytes) else {
                        continue;
                    };
                    let texel = &mut texel[..block_bytes];
                    texel.copy_from_slice(source);
                    swap_block(texel, key.endian);
                    let target = row + x as usize * block_step;
                    convert(host.conversion, texel, &mut out[target..], row_bytes);
                }
            }
        }
        if copied && block_bytes >= if key.endian == 1 { 2 } else { 4 } {
            swap_block(&mut out[offset..], key.endian);
        }
        // The buffer rows of expanded formats are whole blocks wide.
        let (width, height) = if expanded {
            (columns * 4, rows * 4)
        } else {
            (width, height)
        };
        levels.push(Level {
            offset,
            width,
            height,
            depth,
        });
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(format: u8, width: u32, height: u32) -> TextureKey {
        TextureKey {
            base: 0x10_0000,
            mips: 0,
            format,
            endian: 0,
            dimension: Dimension::D2,
            width,
            height,
            depth: 1,
            pitch: width,
            tiled: true,
            packed: false,
            levels: 1,
            signed: false,
        }
    }

    #[test]
    fn tiling_agrees_with_the_proven_address_function() {
        for bytes_log2 in 0..=4 {
            for y in 0..96 {
                for x in 0..128 {
                    assert_eq!(
                        tiled_2d(x, y, 128, bytes_log2),
                        crate::xenos_texture::tiled_offset_2d(x, y, 128, bytes_log2),
                        "{x},{y} bpb 2^{bytes_log2}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_tiled_volume_covers_its_storage_exactly_once() {
        let mut seen = std::collections::HashSet::new();
        for z in 0..8 {
            for y in 0..64 {
                for x in 0..32 {
                    let address = tiled_3d(x, y, z, 32, 64, 2);
                    assert!(address < 32 * 64 * 8 * 4 && address % 4 == 0);
                    assert!(seen.insert(address));
                }
            }
        }
    }

    #[test]
    fn levels_are_untiled_and_byte_swapped() {
        let mut key = key(6, 32, 32);
        key.endian = 2;
        let mut memory = vec![0_u8; 32 * 32 * 4];
        for y in 0..32_u32 {
            for x in 0..32_u32 {
                let at = tiled_2d(x, y, 32, 2) as usize;
                memory[at..at + 4].copy_from_slice(&(y << 8 | x).to_be_bytes());
            }
        }
        let read = |address: u32, out: &mut [u8]| {
            let at = (address - 0x10_0000) as usize;
            out.copy_from_slice(&memory[at..at + out.len()]);
            out.len()
        };
        let mut out = Vec::new();
        let levels = load(&key, &host_format(6, false).unwrap(), &read, &mut out);
        assert_eq!(levels.len(), 1);
        for (index, texel) in out.chunks_exact(4).enumerate() {
            let index = index as u32;
            assert_eq!(
                u32::from_le_bytes(texel.try_into().unwrap()),
                ((index / 32) << 8) | (index % 32)
            );
        }
    }

    #[test]
    fn runs_of_blocks_hold_what_the_blocks_one_by_one_do() {
        let memory: Vec<u8> = (0..1_u32 << 18)
            .map(|at| (at.wrapping_mul(0x9E37_79B1) >> 24) as u8)
            .collect();
        let read = |address: u32, out: &mut [u8]| {
            let at = (address - 0x10_0000) as usize;
            out.copy_from_slice(&memory[at..at + out.len()]);
            out.len()
        };
        for (format, tiled, dimension) in [2, 4, 6, 18, 20, 32, 38].into_iter().flat_map(|format| {
            [
                (true, Dimension::D2),
                (false, Dimension::D2),
                (true, Dimension::D3),
            ]
            .map(|(tiled, dimension)| (format, tiled, dimension))
        }) {
            for endian in 0..4 {
                let mut key = key(format, 45, 37);
                (key.tiled, key.dimension, key.endian) = (tiled, dimension, endian);
                key.depth = if dimension == Dimension::D3 { 3 } else { 1 };
                let host = host_format(format, false).unwrap();
                let mut out = Vec::new();
                let levels = load(&key, &host, &read, &mut out);
                assert_eq!(levels.len(), 1);
                let (block, bytes_log2) = block_layout(format);
                let layout = level_layout(&key, 0);
                let mut blocks = out.chunks_exact(1 << bytes_log2);
                for z in 0..key.depth {
                    for y in 0..key.height.div_ceil(block) {
                        for x in 0..key.width.div_ceil(block) {
                            let pitch = layout.pitch_blocks;
                            let at = match (tiled, dimension) {
                                (false, _) => (y * pitch + x) << bytes_log2,
                                (_, Dimension::D3) => {
                                    tiled_3d(x, y, z, pitch, layout.height_blocks, bytes_log2)
                                }
                                _ => tiled_2d(x, y, pitch, bytes_log2),
                            } as usize;
                            let mut expected = memory[at..at + (1 << bytes_log2)].to_vec();
                            swap_block(&mut expected, endian);
                            assert_eq!(
                                blocks.next().unwrap(),
                                expected,
                                "format {format} tiled {tiled} {dimension:?} at {x},{y},{z}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn packed_tail_levels_share_one_tile() {
        let mut key = key(18, 256, 256);
        (key.packed, key.levels, key.mips) = (true, 9, 0x20_0000);
        // 256 -> 16 texels is level 4, the first packed one.
        assert_eq!(packed_level(256, 256), 4);
        let first = level_layout(&key, 4);
        for level in 5..9 {
            assert_eq!(level_layout(&key, level).address, first.address);
        }
        assert_eq!(packed_offset(&key, 4, 4), (4, 0, 0));
        assert_eq!(packed_offset(&key, 5, 4), (2, 0, 0));
    }

    #[test]
    fn fetch_constants_without_a_texture_are_refused() {
        assert_eq!(decode_fetch(&[0; 6]), None);
        let words = [
            0x8000_0002 | 40 << 22,
            0x0100_0000 | 2 << 6 | 6,
            1279 | 719 << 13,
            0,
            0,
            1 << 9,
        ];
        let key = decode_fetch(&words).unwrap();
        assert_eq!((key.width, key.height, key.pitch), (1280, 720, 1280));
        assert_eq!((key.levels, key.tiled, key.endian), (1, true, 2));
    }
}
