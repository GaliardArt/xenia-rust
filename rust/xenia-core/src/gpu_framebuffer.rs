//! Bounded decoding of linear and 2D-tiled Xenos VdSwap frontbuffers.
//! Non-8:8:8:8 formats and stacked textures remain explicitly unsupported.

use crate::gpu::{GpuSwapRequest, GpuSwapTextureFetchError, decode_gpu_swap_texture_fetch};
use crate::physical_memory::GPU_PHYSICAL_APERTURE_SIZE;

const MAX_GUEST_FRAME_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuestSwapFrameError {
    Descriptor(GpuSwapTextureFetchError),
    UnsupportedTextureFormat,
    UnsupportedStackedTexture,
    InvalidExtent,
    InvalidLinearPitch,
    FrameTooLarge,
    PhysicalAddressOutOfRange,
    MissingPhysicalWord(u32),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuestSwapFrame {
    pub physical_base: u32,
    pub width: u32,
    pub height: u32,
    pub pitch_bytes: u32,
    pub pixels_rgba8: Vec<u8>,
}

/// Convert a completed XE_SWAP request's 8:8:8:8 fetch into tightly packed
/// RGBA8. Linear and Xenos 2D-tiled addressing are supported. The callback
/// returns guest physical dwords in CPU big-endian interpretation, matching
/// GuestPhysicalMemory::read_u32_be.
///
/// The 64bpp VdSwap format and stacked textures remain explicitly unsupported.
pub fn read_guest_swap_frame_rgba8(
    request: &GpuSwapRequest,
    mut read_physical: impl FnMut(u32) -> Option<u32>,
) -> Result<GuestSwapFrame, GuestSwapFrameError> {
    let fetch = decode_gpu_swap_texture_fetch(request).map_err(GuestSwapFrameError::Descriptor)?;
    if fetch.format != 6 {
        return Err(GuestSwapFrameError::UnsupportedTextureFormat);
    }
    let raw_fetch = request
        .texture_fetch
        .ok_or(GuestSwapFrameError::Descriptor(
            GpuSwapTextureFetchError::MissingFetch,
        ))?;
    if raw_fetch[1] & (1 << 10) != 0 {
        return Err(GuestSwapFrameError::UnsupportedStackedTexture);
    }
    if request.width == 0
        || request.height == 0
        || request.width > fetch.width
        || request.height > fetch.height
        || request.width > fetch.pitch_pixels
    {
        return Err(GuestSwapFrameError::InvalidExtent);
    }

    let pitch_bytes = fetch
        .pitch_pixels
        .checked_mul(4)
        .ok_or(GuestSwapFrameError::InvalidExtent)?;
    if !fetch.tiled && pitch_bytes & 0xff != 0 {
        return Err(GuestSwapFrameError::InvalidLinearPitch);
    }
    let frame_bytes = u64::from(request.width)
        .checked_mul(u64::from(request.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(GuestSwapFrameError::InvalidExtent)?;
    if frame_bytes > MAX_GUEST_FRAME_BYTES {
        return Err(GuestSwapFrameError::FrameTooLarge);
    }
    let max_offset = if fetch.tiled {
        let mut maximum = 0_u32;
        for y in 0..request.height {
            for x in 0..request.width {
                maximum = maximum.max(
                    xenos_tiled_2d_offset(x, y, fetch.pitch_pixels)
                        .ok_or(GuestSwapFrameError::InvalidExtent)?,
                );
            }
        }
        u64::from(maximum)
    } else {
        u64::from(request.height - 1)
            .checked_mul(u64::from(pitch_bytes))
            .and_then(|offset| offset.checked_add(u64::from(request.width) * 4 - 4))
            .ok_or(GuestSwapFrameError::InvalidExtent)?
    };
    let end = u64::from(fetch.physical_base)
        .checked_add(max_offset)
        .and_then(|address| address.checked_add(4))
        .ok_or(GuestSwapFrameError::InvalidExtent)?;
    if end > u64::from(GPU_PHYSICAL_APERTURE_SIZE) {
        return Err(GuestSwapFrameError::PhysicalAddressOutOfRange);
    }

    let output_len =
        usize::try_from(frame_bytes).map_err(|_| GuestSwapFrameError::FrameTooLarge)?;
    let mut pixels_rgba8 = Vec::with_capacity(output_len);
    for y in 0..request.height {
        for x in 0..request.width {
            let offset = if fetch.tiled {
                xenos_tiled_2d_offset(x, y, fetch.pitch_pixels)
                    .ok_or(GuestSwapFrameError::InvalidExtent)?
            } else {
                y.checked_mul(pitch_bytes)
                    .and_then(|row| row.checked_add(x.checked_mul(4)?))
                    .ok_or(GuestSwapFrameError::InvalidExtent)?
            };
            let address = fetch
                .physical_base
                .checked_add(offset)
                .ok_or(GuestSwapFrameError::InvalidExtent)?;
            let word =
                read_physical(address).ok_or(GuestSwapFrameError::MissingPhysicalWord(address))?;
            let pixel = apply_xenos_endian(word, fetch.endianness).to_be_bytes();
            for component in 0..4 {
                pixels_rgba8.push(match (fetch.swizzle >> (3 * component)) & 7 {
                    channel @ 0..=3 => pixel[usize::from(channel)],
                    4 => 0,
                    5 => 0xff,
                    _ => {
                        return Err(GuestSwapFrameError::Descriptor(
                            GpuSwapTextureFetchError::UnsupportedSwizzle,
                        ));
                    }
                });
            }
        }
    }
    debug_assert_eq!(pixels_rgba8.len(), output_len);

    Ok(GuestSwapFrame {
        physical_base: fetch.physical_base,
        width: request.width,
        height: request.height,
        pitch_bytes,
        pixels_rgba8,
    })
}

/// Canary's texture_address::Tiled2D for 32-bit texels (2^2 bytes).
/// The fetch pitch is already expressed in pixels and aligned to 32.
fn xenos_tiled_2d_offset(x: u32, y: u32, pitch_aligned: u32) -> Option<u32> {
    if pitch_aligned == 0 || pitch_aligned & 31 != 0 || x >= pitch_aligned {
        return None;
    }
    let outer_blocks = (u64::from(y >> 5) * u64::from(pitch_aligned >> 5) + u64::from(x >> 5)) << 6;
    let inner_blocks = (u64::from((y >> 1) & 7) << 3) | u64::from(x & 7);
    let outer_inner_bytes = (outer_blocks | inner_blocks) << 2;
    let bank = u64::from((y >> 4) & 1);
    let pipe = u64::from(((x >> 3) & 3) ^ (((y >> 3) & 1) << 1));
    let y_lsb = u64::from(y & 1);
    let offset = (y_lsb << 4)
        | (pipe << 6)
        | (bank << 11)
        | (outer_inner_bytes & 0xf)
        | (((outer_inner_bytes >> 4) & 1) << 5)
        | (((outer_inner_bytes >> 5) & 7) << 8)
        | ((outer_inner_bytes >> 8) << 12);
    u32::try_from(offset).ok()
}

fn apply_xenos_endian(value: u32, endianness: u8) -> u32 {
    match endianness {
        0 => value,
        1 => ((value << 8) & 0xff00_ff00) | ((value >> 8) & 0x00ff_00ff),
        2 => value.swap_bytes(),
        3 => value.rotate_left(16),
        _ => unreachable!("Xenos endian field is two bits"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn request(width: u32, height: u32, pitch_pixels: u32, endianness: u8) -> GpuSwapRequest {
        let physical_base = 0x1000;
        let pitch_field = pitch_pixels / 32;
        GpuSwapRequest {
            ring_physical_base: 0,
            read_index: 0,
            frontbuffer_physical_address: physical_base,
            width,
            height,
            texture_fetch: Some([
                2 | (pitch_field << 22),
                6 | (u32::from(endianness) << 6) | physical_base,
                (width - 1) | ((height - 1) << 13),
                0x0000_0d10,
                0,
                1 << 9,
            ]),
        }
    }

    #[test]
    fn reads_pitched_linear_rgba8_rows_and_skips_padding() {
        let request = request(2, 2, 64, 0);
        let memory = BTreeMap::from([
            (0x1000, 0x1122_3344),
            (0x1004, 0x5566_7788),
            (0x1100, 0x99aa_bbcc),
            (0x1104, 0xddee_ff00),
        ]);
        let frame =
            read_guest_swap_frame_rgba8(&request, |address| memory.get(&address).copied()).unwrap();
        assert_eq!(frame.physical_base, 0x1000);
        assert_eq!((frame.width, frame.height, frame.pitch_bytes), (2, 2, 256));
        assert_eq!(
            frame.pixels_rgba8,
            [
                0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
                0xff, 0x00,
            ]
        );
    }

    #[test]
    fn reads_tiled_visible_crop_with_xenos_bgra_swizzle() {
        let mut request = request(2, 1, 32, 0);
        let fetch = request.texture_fetch.as_mut().unwrap();
        fetch[0] |= 1 << 31;
        fetch[2] = 0x1fff; // 8192-wide allocation, one visible row.
        fetch[3] = 0x0000_0c14; // B, G, R, A component mapping.

        let memory = BTreeMap::from([(0x1000, 0x1122_3344), (0x1004, 0x5566_7788)]);
        let frame =
            read_guest_swap_frame_rgba8(&request, |address| memory.get(&address).copied()).unwrap();

        assert_eq!((frame.width, frame.height, frame.pitch_bytes), (2, 1, 128));
        assert_eq!(
            frame.pixels_rgba8,
            [0x33, 0x22, 0x11, 0x44, 0x77, 0x66, 0x55, 0x88]
        );
    }

    #[test]
    fn constant_one_and_zero_selectors_fill_components_like_the_title_fetch_constant() {
        // anarch360's frontbuffer fetch constant: dword3 = 0x1414 -> x=Z, y=Y, z=X, w=constant 1.
        let mut request = request(2, 1, 32, 0);
        let fetch = request.texture_fetch.as_mut().unwrap();
        fetch[0] |= 1 << 31;
        fetch[2] = 0x1fff;
        fetch[3] = 0x0000_1414;
        let memory = BTreeMap::from([(0x1000, 0x1122_3344), (0x1004, 0x5566_7788)]);
        let frame =
            read_guest_swap_frame_rgba8(&request, |address| memory.get(&address).copied()).unwrap();
        assert_eq!(
            frame.pixels_rgba8,
            [0x33, 0x22, 0x11, 0xff, 0x77, 0x66, 0x55, 0xff]
        );

        // x=X, y=0, z=Y, w=1.
        request.texture_fetch.as_mut().unwrap()[3] = ((4 << 3) | (1 << 6) | (5 << 9)) << 1;
        let frame =
            read_guest_swap_frame_rgba8(&request, |address| memory.get(&address).copied()).unwrap();
        assert_eq!(
            frame.pixels_rgba8,
            [0x11, 0x00, 0x22, 0xff, 0x55, 0x00, 0x66, 0xff]
        );
    }

    #[test]
    fn tiled_2d_offsets_match_canary_address_decomposition() {
        assert_eq!(xenos_tiled_2d_offset(0, 0, 32), Some(0));
        assert_eq!(xenos_tiled_2d_offset(1, 0, 32), Some(4));
        assert_eq!(xenos_tiled_2d_offset(0, 1, 32), Some(16));
        assert_eq!(xenos_tiled_2d_offset(1, 1, 32), Some(20));
        assert_eq!(xenos_tiled_2d_offset(8, 0, 32), Some(0x40));
        assert_eq!(xenos_tiled_2d_offset(0, 16, 32), Some(0x800));
        assert_eq!(xenos_tiled_2d_offset(32, 0, 64), Some(0x1000));
        assert_eq!(xenos_tiled_2d_offset(0, 32, 64), Some(0x2000));
        assert_eq!(xenos_tiled_2d_offset(0, 0, 0), None);
        assert_eq!(xenos_tiled_2d_offset(0, 0, 31), None);
    }

    #[test]
    fn rejects_frontbuffer_extent_outside_gpu_physical_aperture() {
        let base = GPU_PHYSICAL_APERTURE_SIZE - 0x1000;
        let request = GpuSwapRequest {
            frontbuffer_physical_address: base,
            texture_fetch: Some([
                2 | (32 << 22),
                6 | base,
                1 | (1 << 13),
                0x0000_0d10,
                0,
                1 << 9,
            ]),
            width: 2,
            height: 2,
            ..request(2, 2, 1024, 0)
        };
        assert_eq!(
            read_guest_swap_frame_rgba8(&request, |_| Some(0)),
            Err(GuestSwapFrameError::PhysicalAddressOutOfRange)
        );
    }

    #[test]
    fn applies_each_xenos_dword_endian_mode() {
        let expected = [
            [0x11, 0x22, 0x33, 0x44],
            [0x22, 0x11, 0x44, 0x33],
            [0x44, 0x33, 0x22, 0x11],
            [0x33, 0x44, 0x11, 0x22],
        ];
        for (endianness, bytes) in expected.into_iter().enumerate() {
            let request = request(1, 1, 64, endianness as u8);
            let frame = read_guest_swap_frame_rgba8(&request, |_| Some(0x1122_3344)).unwrap();
            assert_eq!(frame.pixels_rgba8, bytes);
        }
    }

    #[test]
    fn reads_tiled_rgba8_and_rejects_non_rgba_or_missing_guest_memory() {
        let mut tiled = request(2, 2, 32, 0);
        tiled.texture_fetch.as_mut().unwrap()[0] |= 1 << 31;
        let memory = BTreeMap::from([
            (0x1000, 0x1122_3344),
            (0x1004, 0x5566_7788),
            (0x1010, 0x99aa_bbcc),
            (0x1014, 0xddee_ff00),
        ]);
        let frame =
            read_guest_swap_frame_rgba8(&tiled, |address| memory.get(&address).copied()).unwrap();
        assert_eq!(
            frame.pixels_rgba8,
            [
                0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
                0xff, 0x00,
            ]
        );

        let mut packed = request(1, 1, 64, 0);
        let packed_fetch = packed.texture_fetch.as_mut().unwrap();
        packed_fetch[1] = (packed_fetch[1] & !0x3f) | 54;
        assert_eq!(
            read_guest_swap_frame_rgba8(&packed, |_| Some(0)),
            Err(GuestSwapFrameError::UnsupportedTextureFormat)
        );

        // Selector 6 is reserved; a plain all-X mapping (0) is a legal swizzle.
        let mut swizzled = request(1, 1, 64, 0);
        swizzled.texture_fetch.as_mut().unwrap()[3] = 6 << 1;
        assert_eq!(
            decode_gpu_swap_texture_fetch(&swizzled),
            Err(GpuSwapTextureFetchError::UnsupportedSwizzle)
        );

        let mut integer_format = request(1, 1, 64, 0);
        integer_format.texture_fetch.as_mut().unwrap()[3] |= 1;
        assert_eq!(
            decode_gpu_swap_texture_fetch(&integer_format),
            Err(GpuSwapTextureFetchError::UnsupportedNumberFormat)
        );

        let mut signed = request(1, 1, 64, 0);
        signed.texture_fetch.as_mut().unwrap()[0] |= 1 << 2;
        assert_eq!(
            decode_gpu_swap_texture_fetch(&signed),
            Err(GpuSwapTextureFetchError::UnsupportedComponentSign)
        );

        let mut exponent_adjusted = request(1, 1, 64, 0);
        exponent_adjusted.texture_fetch.as_mut().unwrap()[3] |= 1 << 13;
        assert_eq!(
            decode_gpu_swap_texture_fetch(&exponent_adjusted),
            Err(GpuSwapTextureFetchError::UnsupportedExponentAdjust)
        );

        let missing = request(1, 1, 64, 0);
        assert_eq!(
            read_guest_swap_frame_rgba8(&missing, |_| None),
            Err(GuestSwapFrameError::MissingPhysicalWord(0x1000))
        );
    }
}
