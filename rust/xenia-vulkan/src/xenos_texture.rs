//! Xenos 2D texture storage: tiled addressing and the 8_8_8_8 format.
//!
//! Addressing follows Canary's `texture_address.h` (`Tiled2D` and `TiledCombine`): a 32x32-block
//! macro tile (1 KiB per row pair, permuted by bank and pipe bits) is laid out
//! row-major across the (32-aligned) pitch. Only the 2D, single-mip, 4-byte-per-block case needed
//! by the first textured draws is implemented; every other format or layout is refused.

/// Texture fetch constant fields (`xe_gpu_texture_fetch_t`, six dwords).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Texture2dFetch {
    pub tiled: bool,
    /// Pitch in blocks (the 9-bit field times 32).
    pub pitch_blocks: u32,
    /// `xenos::TextureFormat`.
    pub format: u32,
    /// `xenos::Endian` (2 = 8-in-32).
    pub endian: u32,
    /// Guest physical base address (`base_address << 12`).
    pub base_address: u32,
    pub width: u32,
    pub height: u32,
}

pub const FORMAT_8_8_8_8: u32 = 6;
pub const FORMAT_DXT1: u32 = 18;
pub const ENDIAN_8IN16: u32 = 1;
pub const ENDIAN_8IN32: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextureError {
    NotATexture,
    NotTiled,
    UnsupportedFormat(u32),
    UnsupportedEndian(u32),
    PitchTooSmall,
    SourceTooShort { need: usize, have: usize },
    UnsupportedSwizzle(u32),
}

/// Decode the first three dwords of a 2D texture fetch constant (the ones `anarch360`'s draw
/// needs). Dword 0: type[1:0] (2 = texture), pitch[30:22], tiled[31]; dword 1: format[5:0],
/// endian[7:6], base address[31:12]; dword 2: width-1[12:0], height-1[25:13].
pub fn decode_2d_fetch(dwords: [u32; 3]) -> Result<Texture2dFetch, TextureError> {
    let [d0, d1, d2] = dwords;
    if d0 & 3 != 2 {
        return Err(TextureError::NotATexture);
    }
    Ok(Texture2dFetch {
        tiled: d0 >> 31 != 0,
        pitch_blocks: ((d0 >> 22) & 0x1FF) * 32,
        format: d1 & 0x3F,
        endian: (d1 >> 6) & 3,
        base_address: (d1 >> 12) << 12,
        width: (d2 & 0x1FFF) + 1,
        height: ((d2 >> 13) & 0x1FFF) + 1,
    })
}

/// Byte offset of block (`x`, `y`) in tiled storage (`texture_address::Tiled2D`).
pub fn tiled_offset_2d(x: u32, y: u32, pitch_blocks: u32, bytes_per_block_log2: u32) -> u32 {
    debug_assert_eq!(pitch_blocks % 32, 0);
    let outer = ((y >> 5) * (pitch_blocks >> 5) + (x >> 5)) << 6;
    let inner = (((y >> 1) & 7) << 3) | (x & 7);
    let outer_inner = (outer | inner) << bytes_per_block_log2;
    let bank = (y >> 4) & 1;
    let pipe = ((x >> 3) & 3) ^ (((y >> 3) & 1) << 1);
    ((y & 1) << 4)
        | (pipe << 6)
        | (bank << 11)
        | (outer_inner & 0xF)
        | (((outer_inner >> 4) & 1) << 5)
        | (((outer_inner >> 5) & 7) << 8)
        | ((outer_inner >> 8) << 12)
}

/// Untile a `k_8_8_8_8` 8-in-32 texture into row-major texels. Each texel is returned as its four
/// components in fetch order `[x, y, z, w]` (the bytes of the guest big-endian dword, in memory
/// order after the 8-in-32 swap). The fetch's destination swizzle is applied by the caller.
pub fn untile_8888(fetch: &Texture2dFetch, memory: &[u8]) -> Result<Vec<[u8; 4]>, TextureError> {
    if !fetch.tiled {
        return Err(TextureError::NotTiled);
    }
    if fetch.format != FORMAT_8_8_8_8 {
        return Err(TextureError::UnsupportedFormat(fetch.format));
    }
    if fetch.endian != ENDIAN_8IN32 {
        return Err(TextureError::UnsupportedEndian(fetch.endian));
    }
    if fetch.pitch_blocks < fetch.width {
        return Err(TextureError::PitchTooSmall);
    }
    let mut out = Vec::with_capacity((fetch.width * fetch.height) as usize);
    for y in 0..fetch.height {
        for x in 0..fetch.width {
            let offset = tiled_offset_2d(x, y, fetch.pitch_blocks, 2) as usize;
            let bytes = memory
                .get(offset..offset + 4)
                .ok_or(TextureError::SourceTooShort {
                    need: offset + 4,
                    have: memory.len(),
                })?;
            out.push([bytes[3], bytes[2], bytes[1], bytes[0]]);
        }
    }
    Ok(out)
}

/// Decode a linear (untiled) `k_8_8_8_8` 8-in-32 texture: texel (x, y) is the dword at
/// `(y * pitch_blocks + x) * 4`, with the same component order as [`untile_8888`].
pub fn decode_8888_linear(
    fetch: &Texture2dFetch,
    memory: &[u8],
) -> Result<Vec<[u8; 4]>, TextureError> {
    if fetch.tiled || fetch.format != FORMAT_8_8_8_8 {
        return Err(TextureError::UnsupportedFormat(fetch.format));
    }
    if fetch.endian != ENDIAN_8IN32 {
        return Err(TextureError::UnsupportedEndian(fetch.endian));
    }
    if fetch.pitch_blocks < fetch.width {
        return Err(TextureError::PitchTooSmall);
    }
    let mut out = Vec::with_capacity((fetch.width * fetch.height) as usize);
    for y in 0..fetch.height {
        for x in 0..fetch.width {
            let offset = ((y * fetch.pitch_blocks + x) * 4) as usize;
            let bytes = memory
                .get(offset..offset + 4)
                .ok_or(TextureError::SourceTooShort {
                    need: offset + 4,
                    have: memory.len(),
                })?;
            out.push([bytes[3], bytes[2], bytes[1], bytes[0]]);
        }
    }
    Ok(out)
}

/// Bytes of guest memory a linear (untiled) DXT1 texture occupies: `ceil(height/4)` rows of
/// `pitch / 4` 8-byte blocks (the fetch constant's pitch field counts texels, so a linear block
/// format advances `pitch / 4` blocks per row).
pub fn linear_dxt1_byte_count(fetch: &Texture2dFetch) -> u64 {
    u64::from(fetch.height.div_ceil(4)) * u64::from(fetch.pitch_blocks / 4) * 8
}

/// Decode a linear `k_DXT1` texture (8-in-16 endian: each pair of guest bytes is swapped back to
/// the little-endian 16-bit words of a standard BC1 block) into row-major RGBA texels. Colors with
/// `c0 <= c1` use the 3-color + transparent-black mode (alpha 0), as BC1 specifies.
pub fn decode_dxt1_linear(
    fetch: &Texture2dFetch,
    memory: &[u8],
) -> Result<Vec<[u8; 4]>, TextureError> {
    if fetch.tiled {
        // Tiled DXT needs the macro-tile addressing at 8 bytes per block; not implemented.
        return Err(TextureError::UnsupportedFormat(fetch.format));
    }
    if fetch.format != FORMAT_DXT1 {
        return Err(TextureError::UnsupportedFormat(fetch.format));
    }
    if fetch.endian != ENDIAN_8IN16 {
        return Err(TextureError::UnsupportedEndian(fetch.endian));
    }
    let blocks_x = fetch.width.div_ceil(4);
    let row_blocks = fetch.pitch_blocks / 4;
    if row_blocks < blocks_x {
        return Err(TextureError::PitchTooSmall);
    }
    let expand = |c: u16| -> [u8; 3] {
        let (r, g, b) = (
            u32::from(c >> 11) & 31,
            u32::from(c >> 5) & 63,
            u32::from(c) & 31,
        );
        [
            ((r * 255 + 15) / 31) as u8,
            ((g * 255 + 31) / 63) as u8,
            ((b * 255 + 15) / 31) as u8,
        ]
    };
    let mut out = vec![[0_u8; 4]; (fetch.width * fetch.height) as usize];
    for by in 0..fetch.height.div_ceil(4) {
        for bx in 0..blocks_x {
            let offset = ((by * row_blocks + bx) * 8) as usize;
            let raw = memory
                .get(offset..offset + 8)
                .ok_or(TextureError::SourceTooShort {
                    need: offset + 8,
                    have: memory.len(),
                })?;
            let block = [
                raw[1], raw[0], raw[3], raw[2], raw[5], raw[4], raw[7], raw[6],
            ];
            let c0 = u16::from_le_bytes([block[0], block[1]]);
            let c1 = u16::from_le_bytes([block[2], block[3]]);
            let (p0, p1) = (expand(c0), expand(c1));
            let mix = |a: [u8; 3], b: [u8; 3], wa: u32, wb: u32| -> [u8; 4] {
                let d = wa + wb;
                [
                    ((u32::from(a[0]) * wa + u32::from(b[0]) * wb) / d) as u8,
                    ((u32::from(a[1]) * wa + u32::from(b[1]) * wb) / d) as u8,
                    ((u32::from(a[2]) * wa + u32::from(b[2]) * wb) / d) as u8,
                    255,
                ]
            };
            let palette: [[u8; 4]; 4] = if c0 > c1 {
                [
                    [p0[0], p0[1], p0[2], 255],
                    [p1[0], p1[1], p1[2], 255],
                    mix(p0, p1, 2, 1),
                    mix(p0, p1, 1, 2),
                ]
            } else {
                [
                    [p0[0], p0[1], p0[2], 255],
                    [p1[0], p1[1], p1[2], 255],
                    mix(p0, p1, 1, 1),
                    [0, 0, 0, 0],
                ]
            };
            for row in 0..4_u32 {
                let bits = block[4 + row as usize];
                for column in 0..4_u32 {
                    let (x, y) = (bx * 4 + column, by * 4 + row);
                    if x < fetch.width && y < fetch.height {
                        out[(y * fetch.width + x) as usize] =
                            palette[((bits >> (2 * column)) & 3) as usize];
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Apply the fetch constant's destination swizzle (dword 3, bits 1..12: x, y, z, w as 3-bit
/// selectors) to texels given as `[x, y, z, w]` components, producing tightly packed RGBA8.
/// Selectors 0..=3 pick a component, 4 is constant 0 and 5 is constant 1; anything else is
/// refused (`Canary`'s `xe_gpu_texture_fetch_t::swizzle`).
pub fn apply_fetch_swizzle(texels: &[[u8; 4]], dword3: u32) -> Result<Vec<u8>, TextureError> {
    let selectors: [u32; 4] = std::array::from_fn(|lane| (dword3 >> (1 + 3 * lane)) & 7);
    if selectors.iter().any(|selector| *selector > 5) {
        return Err(TextureError::UnsupportedSwizzle(dword3));
    }
    let mut out = Vec::with_capacity(texels.len() * 4);
    for texel in texels {
        for selector in selectors {
            out.push(match selector {
                0..=3 => texel[selector as usize],
                4 => 0,
                _ => 255,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn linear_dxt1_decodes_opaque_and_transparent_blocks_after_the_8in16_swap() {
        // One 4x4 block (stored big-endian per 16-bit word): c0 = red (0xF800), c1 = blue
        // (0x001F); indices: row 0 = 0,1,2,3 (red, blue, 2/3 red + 1/3 blue, 1/3 + 2/3).
        let mut fetch = Texture2dFetch {
            tiled: false,
            pitch_blocks: 32,
            format: FORMAT_DXT1,
            endian: ENDIAN_8IN16,
            base_address: 0,
            width: 4,
            height: 4,
        };
        let mut memory = vec![0_u8; linear_dxt1_byte_count(&fetch) as usize];
        memory[..8].copy_from_slice(&[0xF8, 0x00, 0x00, 0x1F, 0x00, 0xE4, 0x00, 0x00]);
        let texels = decode_dxt1_linear(&fetch, &memory).unwrap();
        assert_eq!(texels[0], [255, 0, 0, 255]);
        assert_eq!(texels[1], [0, 0, 255, 255]);
        assert_eq!(texels[2], [170, 0, 85, 255]);
        assert_eq!(texels[3], [85, 0, 170, 255]);
        // c0 <= c1: index 3 is transparent black.
        memory[..8].copy_from_slice(&[0x00, 0x1F, 0xF8, 0x00, 0x00, 0xC0, 0x00, 0x00]);
        assert_eq!(
            decode_dxt1_linear(&fetch, &memory).unwrap()[3],
            [0, 0, 0, 0]
        );
        fetch.tiled = true;
        assert!(decode_dxt1_linear(&fetch, &memory).is_err());
    }

    use super::*;

    #[test]
    fn the_fetch_swizzle_reorders_components_and_supplies_constants() {
        // anarch360's fetch constant: x=2, y=1, z=0, w=constant 1 (dword 3 = 0x01001414).
        let texels = [[10_u8, 20, 30, 40]];
        assert_eq!(
            apply_fetch_swizzle(&texels, 0x0100_1414),
            Ok(vec![30, 20, 10, 255])
        );
        // x=0, y=1, z=2, w=constant 1; and constant 0 in the red lane.
        assert_eq!(
            apply_fetch_swizzle(&texels, 0b101_010_001_000 << 1),
            Ok(vec![10, 20, 30, 255])
        );
        assert_eq!(
            apply_fetch_swizzle(&texels, 0b000_000_000_100 << 1),
            Ok(vec![0, 10, 10, 10])
        );
        assert_eq!(
            apply_fetch_swizzle(&texels, 0b110 << 1),
            Err(TextureError::UnsupportedSwizzle(0b110 << 1))
        );
    }

    #[test]
    fn tiled_offsets_match_values_computed_from_canarys_algorithm() {
        // (x, y, pitch, bytes_per_block_log2) -> offset. The 480-pitch 4-byte cases are the
        // coordinates of anarch360's 480x270 framebuffer texture, derived with the same
        // algorithm as Canary's texture_address.h and cross-checked against Canary's own
        // rendering of that texture (every texel maps consistently to the captured frame).
        for (x, y, pitch, log2, want) in [
            (0, 0, 480, 2, 0),
            (1, 0, 480, 2, 4),
            (0, 1, 480, 2, 16),
            (7, 0, 480, 2, 44),
            (8, 0, 480, 2, 64),
            (0, 2, 480, 2, 256),
            (0, 8, 480, 2, 1152),
            (0, 16, 480, 2, 2048),
            (31, 31, 480, 2, 3964),
            (32, 0, 480, 2, 4096),
            (0, 32, 480, 2, 61440),
            (479, 269, 480, 2, 550524),
            (100, 200, 480, 2, 382112),
            (7, 0, 64, 0, 7),
            (0, 2, 64, 0, 8),
            (31, 31, 64, 0, 2431),
            (1, 0, 64, 3, 8),
            (31, 31, 64, 3, 8056),
        ] {
            assert_eq!(
                tiled_offset_2d(x, y, pitch, log2),
                want,
                "({x},{y}) pitch {pitch}"
            );
        }
    }

    #[test]
    fn the_anarch360_framebuffer_fetch_constant_decodes() {
        // Fetch constant 0 of the textured quad, as Canary submits it.
        let fetch = decode_2d_fetch([0x83C0_0002, 0x1F21_1086, 0x0021_A1DF]).unwrap();
        assert_eq!(
            fetch,
            Texture2dFetch {
                tiled: true,
                pitch_blocks: 480,
                format: FORMAT_8_8_8_8,
                endian: ENDIAN_8IN32,
                base_address: 0x1F21_1000,
                width: 480,
                height: 270,
            }
        );
        assert_eq!(decode_2d_fetch([0x1, 0, 0]), Err(TextureError::NotATexture));
    }

    #[test]
    fn untiling_reorders_texels_and_swaps_bytes_within_each_dword() {
        // A 32x32 tile at pitch 32: put a recognizable guest dword at the tiled offset of each
        // texel and check the row-major result.
        let fetch = Texture2dFetch {
            tiled: true,
            pitch_blocks: 32,
            format: FORMAT_8_8_8_8,
            endian: ENDIAN_8IN32,
            base_address: 0,
            width: 32,
            height: 32,
        };
        let mut memory = vec![0_u8; 32 * 32 * 4];
        for y in 0..32_u32 {
            for x in 0..32_u32 {
                let o = tiled_offset_2d(x, y, 32, 2) as usize;
                // Memory bytes [a, b, c, d] -> components [d, c, b, a] after the swap.
                memory[o..o + 4].copy_from_slice(&[x as u8, y as u8, 0xAA, 0x55]);
            }
        }
        let texels = untile_8888(&fetch, &memory).unwrap();
        assert_eq!(texels.len(), 32 * 32);
        for y in 0..32_u32 {
            for x in 0..32_u32 {
                assert_eq!(
                    texels[(y * 32 + x) as usize],
                    [0x55, 0xAA, y as u8, x as u8]
                );
            }
        }
        // Every texel of the tile is read exactly once: the offsets are a permutation.
        let mut seen = vec![false; 32 * 32];
        for y in 0..32 {
            for x in 0..32 {
                seen[(tiled_offset_2d(x, y, 32, 2) / 4) as usize] = true;
            }
        }
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn unsupported_layouts_are_refused() {
        let base = Texture2dFetch {
            tiled: true,
            pitch_blocks: 32,
            format: FORMAT_8_8_8_8,
            endian: ENDIAN_8IN32,
            base_address: 0,
            width: 32,
            height: 32,
        };
        let mem = vec![0_u8; 4096];
        assert_eq!(
            untile_8888(
                &Texture2dFetch {
                    tiled: false,
                    ..base
                },
                &mem
            ),
            Err(TextureError::NotTiled)
        );
        assert_eq!(
            untile_8888(&Texture2dFetch { format: 4, ..base }, &mem),
            Err(TextureError::UnsupportedFormat(4))
        );
        assert_eq!(
            untile_8888(&Texture2dFetch { endian: 0, ..base }, &mem),
            Err(TextureError::UnsupportedEndian(0))
        );
        assert_eq!(
            untile_8888(&Texture2dFetch { width: 64, ..base }, &mem),
            Err(TextureError::PitchTooSmall)
        );
        assert!(matches!(
            untile_8888(&base, &mem[..100]),
            Err(TextureError::SourceTooShort { .. })
        ));
    }
}
