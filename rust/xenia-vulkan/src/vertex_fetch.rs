//! Bounded CPU-side reference fetch from a supplied vertex buffer.
//!
//! This is not guest memory mapping, PM4 execution, or Vulkan rasterization.
//! The caller must resolve the fetch constant, source index and byte order.
//! Unsupported packed, compressed, and advanced Xenos fetch modes are rejected.

use crate::shader::{ShaderRegisterFile, VertexFetchHeader};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexByteOrder {
    /// Xenos endian mode 2: reverse the four bytes in each dword.
    BigEndian,
    /// Xenos endian mode 0: leave the little-endian dword unchanged.
    LittleEndian,
    /// Xenos endian mode 1: swap bytes within each 16-bit halfword.
    Swap8In16,
    /// Xenos endian mode 3: exchange the two 16-bit halfwords.
    Swap16In32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexFetchError {
    UnsupportedFormat(u8),
    UnsupportedExponentAdjustment(i8),
    UnsupportedMiniFetch,
    UnsupportedPredication,
    UnsupportedRelativeAddressing,
    InvalidIndex,
    AddressOverflow,
    BufferOutOfBounds,
    UnsupportedDestinationSwizzle(u8),
}

/// Decode the format, exponent, and index rounding fields from the second
/// instruction word, using Canary's VertexFetchInstruction layout.
pub fn fetch_format(words: [u32; 3]) -> (u8, i8, bool) {
    let w1 = words[1];
    let format = ((w1 >> 16) & 0x3F) as u8;
    let exponent = (((w1 >> 24) as i8) << 2) >> 2;
    let rounded_index = (w1 & (1 << 15)) != 0;
    (format, exponent, rounded_index)
}

/// Convert an IEEE-754 binary16 value to binary32. Xenos extended-range
/// half-float encodings are not yet modeled; this implements the standard
/// finite/zero/subnormal/infinity/NaN encoding used by common float16 data.
fn decode_packed_component(
    bits: u32,
    width: u32,
    is_signed: bool,
    is_integer: bool,
    signed_rf_mode_no_zero: bool,
) -> f32 {
    let mask = (1_u32 << width) - 1;
    let value = bits & mask;
    if is_signed {
        let shift = 32 - width;
        let signed = ((value << shift) as i32) >> shift;
        if is_integer {
            signed as f32
        } else if signed_rf_mode_no_zero {
            let denominator = ((1_u32 << width) - 1) as f32;
            (2.0 * signed as f32 + 1.0) / denominator
        } else {
            let maximum = ((1_u32 << (width - 1)) - 1) as f32;
            (signed as f32 / maximum).max(-1.0)
        }
    } else if is_integer {
        value as f32
    } else {
        value as f32 / mask as f32
    }
}

fn decode_32bit_component(
    bits: u32,
    is_signed: bool,
    is_integer: bool,
    signed_rf_mode_no_zero: bool,
) -> f32 {
    if is_signed {
        let value = bits as i32;
        if is_integer {
            value as f32
        } else if signed_rf_mode_no_zero {
            (value as f32 + 0.5) / 2_147_483_647.5
        } else {
            (value as f32 / 2_147_483_647.0).max(-1.0)
        }
    } else if is_integer {
        bits as f32
    } else {
        bits as f32 / 4_294_967_295.0
    }
}

fn f16_to_f32(value: u16) -> f32 {
    let sign = u32::from(value & 0x8000) << 16;
    let exponent = u32::from((value >> 10) & 0x1f);
    let fraction = u32::from(value & 0x03ff);
    let bits = match exponent {
        0 if fraction == 0 => sign,
        0 => {
            let leading = fraction.leading_zeros() - 21;
            let normalized = fraction << leading;
            let adjusted_exponent = 127_u32 - 14 - leading;
            sign | (adjusted_exponent << 23) | ((normalized & 0x03ff) << 13)
        }
        0x1f => sign | 0x7f80_0000 | (fraction << 13),
        _ => sign | ((exponent + 112) << 23) | (fraction << 13),
    };
    f32::from_bits(bits)
}

/// Read float32 vertex components from a real, bounded buffer snapshot.
///
/// Supports packed integer formats 6, 7, 16, 17, 25, and 26; standard
/// binary16 formats 31 and 32; and float32 formats 36, 37, 57, and 38.
/// Endianness and vertex index are explicit arguments.
/// All register writes are transactional, including swizzle failures.
pub fn fetch_float_vertex_into_registers(
    registers: &mut ShaderRegisterFile,
    header: &VertexFetchHeader,
    instruction: [u32; 3],
    vertex_index: u32,
    buffer: &[u8],
    order: VertexByteOrder,
) -> Result<(), VertexFetchError> {
    if header.mini_fetch {
        return Err(VertexFetchError::UnsupportedMiniFetch);
    }
    if header.predicated {
        return Err(VertexFetchError::UnsupportedPredication);
    }
    if header.source_relative || header.destination_relative {
        return Err(VertexFetchError::UnsupportedRelativeAddressing);
    }
    let (format, exponent, _rounded_index) = fetch_format(instruction);
    if exponent != 0 {
        return Err(VertexFetchError::UnsupportedExponentAdjustment(exponent));
    }
    let (count, byte_count, half_float, packed_widths, packed_offsets, packed_words) = match format
    {
        6 => (
            4_usize,
            4_usize,
            false,
            [8_u32; 4],
            [0_u32, 8, 16, 24],
            [0_usize; 4],
        ),
        7 => (
            4,
            4,
            false,
            [10_u32, 10, 10, 2],
            [0_u32, 10, 20, 30],
            [0_usize; 4],
        ),
        16 => (
            3,
            4,
            false,
            [11_u32, 11, 10, 0],
            [0_u32, 11, 22, 0],
            [0_usize; 4],
        ),
        17 => (
            3,
            4,
            false,
            [10_u32, 11, 11, 0],
            [0_u32, 10, 21, 0],
            [0_usize; 4],
        ),
        25 => (
            2,
            4,
            false,
            [16_u32, 16, 0, 0],
            [0_u32, 16, 0, 0],
            [0_usize; 4],
        ),
        26 => (
            4,
            8,
            false,
            [16_u32; 4],
            [0_u32, 16, 0, 16],
            [0_usize, 0, 1, 1],
        ),
        31 => (2, 4, true, [0; 4], [0; 4], [0; 4]),
        32 => (4, 8, true, [0; 4], [0; 4], [0; 4]),
        33 => (1, 4, false, [0; 4], [0; 4], [0; 4]),
        34 => (2, 8, false, [0; 4], [0; 4], [0; 4]),
        35 => (4, 16, false, [0; 4], [0; 4], [0; 4]),
        36 => (1, 4, false, [0; 4], [0; 4], [0; 4]),
        37 => (2, 8, false, [0; 4], [0; 4], [0; 4]),
        57 => (3, 12, false, [0; 4], [0; 4], [0; 4]),
        38 => (4, 16, false, [0; 4], [0; 4], [0; 4]),
        other => return Err(VertexFetchError::UnsupportedFormat(other)),
    };
    let dword_offset = u64::from(vertex_index)
        .checked_mul(u64::from(header.stride_dwords))
        .and_then(|value| i64::try_from(value).ok())
        .and_then(|value| value.checked_add(i64::from(header.offset_dwords)))
        .ok_or(VertexFetchError::AddressOverflow)?;
    if dword_offset < 0 {
        return Err(VertexFetchError::BufferOutOfBounds);
    }
    let start = u64::try_from(dword_offset)
        .ok()
        .and_then(|value| value.checked_mul(4))
        .and_then(|value| usize::try_from(value).ok())
        .ok_or(VertexFetchError::AddressOverflow)?;
    let end = start
        .checked_add(byte_count)
        .ok_or(VertexFetchError::AddressOverflow)?;
    let bytes = buffer
        .get(start..end)
        .ok_or(VertexFetchError::BufferOutOfBounds)?;
    let mut values = [0.0_f32; 4];
    for (i, chunk) in bytes.chunks(4).enumerate() {
        let mut data = [0_u8; 4];
        data[..chunk.len()].copy_from_slice(chunk);
        let bits = match order {
            VertexByteOrder::BigEndian => u32::from_be_bytes(data),
            VertexByteOrder::LittleEndian => u32::from_le_bytes(data),
            VertexByteOrder::Swap8In16 => u32::from_le_bytes([data[1], data[0], data[3], data[2]]),
            VertexByteOrder::Swap16In32 => u32::from_le_bytes([data[2], data[3], data[0], data[1]]),
        };
        if matches!(format, 6 | 7 | 16 | 17 | 25 | 26) {
            let is_signed = (instruction[1] & (1 << 12)) != 0;
            let is_integer = (instruction[1] & (1 << 13)) != 0;
            let signed_rf_mode_no_zero = (instruction[1] & (1 << 14)) != 0;
            for component in 0..count {
                let width = packed_widths[component];
                if width == 0 || packed_words[component] != i {
                    continue;
                }
                let raw = (bits >> packed_offsets[component]) & ((1_u32 << width) - 1);
                values[component] = decode_packed_component(
                    raw,
                    width,
                    is_signed,
                    is_integer,
                    signed_rf_mode_no_zero,
                );
            }
        } else if matches!(format, 33 | 34 | 35) {
            let is_signed = (instruction[1] & (1 << 12)) != 0;
            let is_integer = (instruction[1] & (1 << 13)) != 0;
            let signed_rf_mode_no_zero = (instruction[1] & (1 << 14)) != 0;
            values[i] = decode_32bit_component(
                bits,
                is_signed,
                is_integer,
                signed_rf_mode_no_zero,
            );
        } else if half_float {
            for lane in 0..2 {
                let component = i * 2 + lane;
                if component < count {
                    let half = if lane == 0 {
                        (bits >> 16) as u16
                    } else {
                        bits as u16
                    };
                    values[component] = f16_to_f32(half);
                }
            }
        } else {
            values[i] = f32::from_bits(bits);
        }
    }
    let destination_index = usize::from(header.destination_register);
    let mut destination = registers.temporary[destination_index];
    for (component, output) in destination.iter_mut().enumerate() {
        let selector = ((header.destination_swizzle >> (component * 3)) & 7) as u8;
        match selector {
            0..=3 => {
                if usize::from(selector) >= count {
                    return Err(VertexFetchError::UnsupportedDestinationSwizzle(selector));
                }
                *output = values[usize::from(selector)];
            }
            4 => *output = 0.0,
            5 => *output = 1.0,
            7 => {}
            _ => return Err(VertexFetchError::UnsupportedDestinationSwizzle(selector)),
        }
    }
    registers.temporary[destination_index] = destination;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> VertexFetchHeader {
        VertexFetchHeader {
            source_register: 1,
            destination_register: 2,
            source_relative: false,
            destination_relative: false,
            fetch_constant_index: 0,
            destination_swizzle: 0b011_010_001_000,
            source_component: 0,
            stride_dwords: 4,
            offset_dwords: 0,
            mini_fetch: false,
            predicated: false,
            predicate_condition: false,
        }
    }

    #[test]
    fn decodes_format_fields() {
        assert_eq!(fetch_format([0, 38 << 16, 0]), (38, 0, false));
        assert_eq!(fetch_format([0, (37 << 16) | (1 << 15), 0]), (37, 0, true));
    }

    #[test]
    fn reads_vertex_float_bytes_and_writes_swizzled_registers() {
        let mut registers = ShaderRegisterFile::default();
        let mut bytes = vec![0_u8; 16];
        for value in [11.5_f32, -2.0, 3.25, 9.0] {
            bytes.extend_from_slice(&value.to_bits().to_be_bytes());
        }
        fetch_float_vertex_into_registers(
            &mut registers,
            &header(),
            [0, 38 << 16, 0],
            1,
            &bytes,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [11.5, -2.0, 3.25, 9.0]);
        let mut h = header();
        h.stride_dwords = 2;
        h.destination_swizzle = 0b101_100_001_000;
        let small = [
            2.0_f32.to_bits().to_le_bytes(),
            5.0_f32.to_bits().to_le_bytes(),
        ]
        .concat();
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, 37 << 16, 0],
            0,
            &small,
            VertexByteOrder::LittleEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [2.0, 5.0, 0.0, 1.0]);
    }

    #[test]
    fn decodes_all_xenos_dword_endian_modes_without_touching_other_lanes() {
        let mut h = header();
        h.stride_dwords = 1;
        h.destination_swizzle = 0b111_111_111_000;
        let bytes = [0x01_u8, 0x02, 0x03, 0x04];
        for (mode, expected_bits) in [
            (VertexByteOrder::LittleEndian, 0x0403_0201_u32),
            (VertexByteOrder::Swap8In16, 0x0304_0102),
            (VertexByteOrder::BigEndian, 0x0102_0304),
            (VertexByteOrder::Swap16In32, 0x0201_0403),
        ] {
            let mut registers = ShaderRegisterFile::default();
            registers.temporary[2] = [99.0; 4];
            fetch_float_vertex_into_registers(
                &mut registers,
                &h,
                [0, 36 << 16, 0],
                0,
                &bytes,
                mode,
            )
            .unwrap();
            assert_eq!(registers.temporary[2][0].to_bits(), expected_bits);
            assert_eq!(registers.temporary[2][1..], [99.0; 3]);
        }
    }

    #[test]
    fn decodes_float16_vertex_formats_with_dword_endian_order() {
        assert_eq!(f16_to_f32(0x0001), 2.0_f32.powi(-24));
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        let mut h = header();
        h.stride_dwords = 1;
        h.destination_swizzle = 0b100_100_001_000;
        // Xenos big-endian dword: component 0 in the high halfword,
        // component 1 in the low halfword.
        let bytes = [0x3c_u8, 0x00, 0x40, 0x00];
        let mut registers = ShaderRegisterFile::default();
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, 31 << 16, 0],
            0,
            &bytes,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [1.0, 2.0, 0.0, 0.0]);

        h.destination_swizzle = 0b011_010_001_000;
        let bytes = [0x3c_u8, 0x00, 0x40, 0x00, 0x42, 0x00, 0x44, 0x00];
        h.destination_swizzle = 0b011_010_001_000;
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, 32 << 16, 0],
            0,
            &bytes,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn decodes_packed_8888_and_2101010_integer_and_normalized_modes() {
        let mut h = header();
        h.stride_dwords = 1;
        h.destination_swizzle = 0b011_010_001_000;

        // Big-endian guest word packs X in the least-significant byte.
        let bytes = [0x40_u8, 0x80, 0xC0, 0xFF];
        let mut registers = ShaderRegisterFile::default();
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, 6 << 16, 0],
            0,
            &bytes,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(
            registers.temporary[2],
            [1.0, 192.0 / 255.0, 128.0 / 255.0, 64.0 / 255.0]
        );

        // Unsigned integer mode returns the unpacked integer magnitudes.
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, (6 << 16) | (1 << 13), 0],
            0,
            &bytes,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [255.0, 192.0, 128.0, 64.0]);

        // 10:10:10:2 normalized unsigned, with X/Y/Z = 1 and W = 1.
        let packed = 0xFFFF_FFFF_u32.to_be_bytes();
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, 7 << 16, 0],
            0,
            &packed,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [1.0; 4]);

        // Signed 8-bit normalized clamps the most-negative encoding to -1.
        let signed = [0xFF_u8, 0x7F, 0x00, 0x80];
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, (6 << 16) | (1 << 12), 0],
            0,
            &signed,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [-1.0, 0.0, 1.0, -1.0 / 127.0]);
    }

    #[test]
    fn decodes_packed_16_16_and_16_16_16_16_numeric_modes() {
        let mut h = header();
        h.stride_dwords = 1;
        h.destination_swizzle = 0b100_100_001_000;
        let mut registers = ShaderRegisterFile::default();

        // Unsigned normalized 16:16, with X=32767 and Y=32768.
        let bytes = [0x80_u8, 0x00, 0x7F, 0xFF];
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, 25 << 16, 0],
            0,
            &bytes,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(
            registers.temporary[2],
            [32767.0 / 65535.0, 32768.0 / 65535.0, 0.0, 0.0]
        );

        // Integer mode preserves the unsigned 16-bit magnitudes.
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, (25 << 16) | (1 << 13), 0],
            0,
            &bytes,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [32767.0, 32768.0, 0.0, 0.0]);

        // Signed normalized 16:16:16:16 spans two independently packed dwords.
        h.destination_swizzle = 0b011_010_001_000;
        h.stride_dwords = 2;
        let bytes = [0x80_u8, 0x00, 0x7F, 0xFF, 0x80, 0x00, 0x7F, 0xFF];
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, (26 << 16) | (1 << 12), 0],
            0,
            &bytes,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [32767.0 / 32767.0, -1.0, 1.0, -1.0]);
    }

    #[test]
    fn decodes_packed_10_11_11_and_11_11_10_vertex_formats() {
        let mut h = header();
        h.stride_dwords = 1;
        h.destination_swizzle = 0b100_010_001_000;
        let mut registers = ShaderRegisterFile::default();

        // 10:11:11 stores X and Y in 11 bits and Z in 10 bits.
        let all_ones = 0xFFFF_FFFF_u32.to_be_bytes();
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, 16 << 16, 0],
            0,
            &all_ones,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [1.0, 1.0, 1.0, 0.0]);

        // 11:11:10 stores X in 10 bits, then Y and Z in 11 bits.
        let packed = ((1023_u32 << 21) | (1024 << 10) | 512).to_be_bytes();
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, (17 << 16) | (1 << 13), 0],
            0,
            &packed,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [512.0, 1024.0, 1023.0, 0.0]);
    }

    #[test]
    fn decodes_32bit_integer_vertex_formats_and_repeating_fraction_modes() {
        let mut h = header();
        h.stride_dwords = 1;
        h.destination_swizzle = 0b111_111_111_000;
        let mut registers = ShaderRegisterFile::default();

        let signed_integer = (-2_i32).to_be_bytes();
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, (33 << 16) | (1 << 12) | (1 << 13), 0],
            0,
            &signed_integer,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2][0], -2.0);

        let unsigned_normalized = 0x8000_0000_u32.to_be_bytes();
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, 33 << 16, 0],
            0,
            &unsigned_normalized,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2][0], 0.5);

        h.destination_swizzle = 0b011_010_001_000;
        h.stride_dwords = 4;
        let signed_values = [1_i32, 2, 3, 4]
            .into_iter()
            .flat_map(i32::to_be_bytes)
            .collect::<Vec<_>>();
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, (35 << 16) | (1 << 12) | (1 << 13), 0],
            0,
            &signed_values,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [1.0, 2.0, 3.0, 4.0]);

        h.destination_swizzle = 0b100_100_001_000;
        h.stride_dwords = 2;
        let pair = [10_u32.to_be_bytes(), 20_u32.to_be_bytes()].concat();
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, (34 << 16) | (1 << 13), 0],
            0,
            &pair,
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [10.0, 20.0, 0.0, 0.0]);

        h.destination_swizzle = 0b111_111_111_000;
        h.stride_dwords = 1;
        // Signed repeating-fraction mode without zero maps the midpoint to 0.5.
        fetch_float_vertex_into_registers(
            &mut registers,
            &h,
            [0, (33 << 16) | (1 << 12) | (1 << 14), 0],
            0,
            &0x4000_0000_u32.to_be_bytes(),
            VertexByteOrder::BigEndian,
        )
        .unwrap();
        assert_eq!(registers.temporary[2][0], 0.5);
    }

    #[test]
    fn rejects_bad_address_and_swizzle_without_mutating_registers() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[2] = [7.0; 4];
        let original = registers.clone();
        assert_eq!(
            fetch_float_vertex_into_registers(
                &mut registers,
                &header(),
                [0, 38 << 16, 0],
                1,
                &[0_u8; 16],
                VertexByteOrder::BigEndian,
            ),
            Err(VertexFetchError::BufferOutOfBounds)
        );
        assert_eq!(registers, original);
        let mut h = header();
        h.destination_swizzle = 0b110_010_001_000;
        assert_eq!(
            fetch_float_vertex_into_registers(
                &mut registers,
                &h,
                [0, 38 << 16, 0],
                0,
                &[0_u8; 16],
                VertexByteOrder::BigEndian,
            ),
            Err(VertexFetchError::UnsupportedDestinationSwizzle(6))
        );
        assert_eq!(registers, original);
        h = header();
        h.offset_dwords = -1;
        assert_eq!(
            fetch_float_vertex_into_registers(
                &mut registers,
                &h,
                [0, 38 << 16, 0],
                0,
                &[0_u8; 16],
                VertexByteOrder::BigEndian,
            ),
            Err(VertexFetchError::BufferOutOfBounds)
        );
        assert_eq!(registers, original);
    }

    #[test]
    fn rejects_unimplemented_formats_and_mini_fetch() {
        let mut registers = ShaderRegisterFile::default();
        let mut h = header();
        h.mini_fetch = true;
        assert_eq!(
            fetch_float_vertex_into_registers(
                &mut registers,
                &h,
                [0, 38 << 16, 0],
                0,
                &[0_u8; 16],
                VertexByteOrder::BigEndian,
            ),
            Err(VertexFetchError::UnsupportedMiniFetch)
        );
        h.mini_fetch = false;
        assert_eq!(
            fetch_float_vertex_into_registers(
                &mut registers,
                &h,
                [0, 18 << 16, 0],
                0,
                &[0_u8; 16],
                VertexByteOrder::BigEndian,
            ),
            Err(VertexFetchError::UnsupportedFormat(18))
        );
    }
}
