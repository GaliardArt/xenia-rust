//! Xenos vertex fetch-constant decoding and bounded guest-memory bridge.
//!
//! This is a CPU reference path, not PM4 execution or Vulkan rasterization.
//! Resource addresses, dword lengths, and endian modes follow Canary's
//! xe_gpu_vertex_fetch_t in src/xenia/gpu/xenos.h.

use crate::shader::{ShaderRegisterFile, VertexFetchHeader};
use crate::vertex_fetch::{
    VertexByteOrder, VertexFetchError, fetch_float_vertex_into_registers, fetch_format,
};
use xenia_core::memory::{GuestAddress, GuestMemoryAccess};

/// Decoded Xenos vertex fetch constant: base and length are in guest dwords.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestVertexFetchConstant {
    pub base_address: u32,
    pub size_dwords: u32,
    pub endian: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuestVertexFetchError<E> {
    InvalidConstantType(u8),
    UnsupportedEndian(u8),
    UnsupportedFetch(VertexFetchError),
    AddressOverflow,
    ResourceOutOfBounds,
    GuestMemory(E),
}

/// Decode two register dwords; fetch type 3 means a valid vertex resource.
/// The address field is a 30-bit dword address, size is 24 bits in dwords.
pub fn decode_guest_vertex_fetch_constant(
    words: [u32; 2],
) -> Result<GuestVertexFetchConstant, GuestVertexFetchError<()>> {
    let resource_type = (words[0] & 3) as u8;
    if resource_type != 3 {
        return Err(GuestVertexFetchError::InvalidConstantType(resource_type));
    }
    Ok(GuestVertexFetchConstant {
        base_address: words[0] & !3,
        size_dwords: (words[1] >> 2) & 0xFF_FFFF,
        endian: (words[1] & 3) as u8,
    })
}

/// Fetch one float vertex from a guest-memory region referenced by a genuine
/// Xenos fetch constant. Only the exact bytes for the selected vertex are
/// copied out of guest memory; the full resource is never materialized.
///
/// The effective vertex index must be supplied by the caller. The translation
/// of source register index and rounding, mini-fetch, advanced endianness,
/// predication and non-float formats is still incomplete. Every failure leaves
/// shader registers unchanged.
pub fn fetch_float_vertex_from_guest<M: GuestMemoryAccess>(
    memory: &M,
    registers: &mut ShaderRegisterFile,
    constant: GuestVertexFetchConstant,
    header: &VertexFetchHeader,
    instruction: [u32; 3],
    vertex_index: u32,
) -> Result<(), GuestVertexFetchError<M::Error>> {
    if header.mini_fetch
        || header.predicated
        || header.source_relative
        || header.destination_relative
    {
        let unsupported = if header.mini_fetch {
            VertexFetchError::UnsupportedMiniFetch
        } else if header.predicated {
            VertexFetchError::UnsupportedPredication
        } else {
            VertexFetchError::UnsupportedRelativeAddressing
        };
        return Err(GuestVertexFetchError::UnsupportedFetch(unsupported));
    }
    // The Xenos fetch constant's two endian bits select one of four
    // dword byte permutations, applied before float32 interpretation.
    let order = match constant.endian {
        0 => VertexByteOrder::LittleEndian,
        1 => VertexByteOrder::Swap8In16,
        2 => VertexByteOrder::BigEndian,
        3 => VertexByteOrder::Swap16In32,
        value => return Err(GuestVertexFetchError::UnsupportedEndian(value)),
    };
    let (format, exponent, _round) = fetch_format(instruction);
    if exponent != 0 {
        return Err(GuestVertexFetchError::UnsupportedFetch(
            VertexFetchError::UnsupportedExponentAdjustment(exponent),
        ));
    }
    let byte_count = match format {
        6 | 7 | 16 | 17 | 25 | 33 => 4_usize,
        26 | 32 | 34 => 8,
        35 => 16,
        31 => 4,
        36 => 4,
        37 => 8,
        57 => 12,
        38 => 16,
        other => {
            return Err(GuestVertexFetchError::UnsupportedFetch(
                VertexFetchError::UnsupportedFormat(other),
            ));
        }
    };
    let dword_count = u64::try_from(byte_count.div_ceil(4))
        .map_err(|_| GuestVertexFetchError::AddressOverflow)?;
    let effective_dwords = u64::from(vertex_index)
        .checked_mul(u64::from(header.stride_dwords))
        .and_then(|v| i64::try_from(v).ok())
        .and_then(|v| v.checked_add(i64::from(header.offset_dwords)))
        .ok_or(GuestVertexFetchError::AddressOverflow)?;
    let end = effective_dwords
        .checked_add(
            i64::try_from(dword_count).map_err(|_| GuestVertexFetchError::AddressOverflow)?,
        )
        .ok_or(GuestVertexFetchError::AddressOverflow)?;
    if effective_dwords < 0 || end > i64::from(constant.size_dwords) {
        return Err(GuestVertexFetchError::ResourceOutOfBounds);
    }
    let offset_bytes = u64::try_from(effective_dwords)
        .map_err(|_| GuestVertexFetchError::AddressOverflow)?
        .checked_mul(4)
        .ok_or(GuestVertexFetchError::AddressOverflow)?;
    let address = u64::from(constant.base_address)
        .checked_add(offset_bytes)
        .ok_or(GuestVertexFetchError::AddressOverflow)?;
    if address
        .checked_add(u64::try_from(byte_count).map_err(|_| GuestVertexFetchError::AddressOverflow)?)
        .is_none_or(|end_address| end_address > u64::from(u32::MAX) + 1)
    {
        return Err(GuestVertexFetchError::AddressOverflow);
    }
    let address = u32::try_from(address).map_err(|_| GuestVertexFetchError::AddressOverflow)?;
    let mut bytes = vec![0_u8; byte_count];
    memory
        .read_bytes(GuestAddress(address), &mut bytes)
        .map_err(GuestVertexFetchError::GuestMemory)?;
    let mut local_header = *header;
    local_header.offset_dwords = 0;
    local_header.stride_dwords = 0;
    fetch_float_vertex_into_registers(registers, &local_header, instruction, 0, &bytes, order)
        .map_err(GuestVertexFetchError::UnsupportedFetch)
}

/// First Xenos fetch-constant dword register, per Canary register_table.inc.
/// Three vertex constants share each six-dword fetch group.
pub const SHADER_CONSTANT_FETCH_BASE: usize = 0x4800;
pub const SHADER_VERTEX_FETCH_CONSTANT_COUNT: usize = 96;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegisteredVertexFetchError<E> {
    RegisterBankTooSmall,
    InvalidFetchIndex(u8),
    InvalidVertexIndex,
    Fetch(GuestVertexFetchError<E>),
}

/// Read the pair of PM4-programmed fetch-constant registers verbatim.
pub fn read_vertex_fetch_constant_from_registers(
    gpu_registers: &[u32],
    fetch_index: u8,
) -> Result<GuestVertexFetchConstant, RegisteredVertexFetchError<()>> {
    if usize::from(fetch_index) >= SHADER_VERTEX_FETCH_CONSTANT_COUNT {
        return Err(RegisteredVertexFetchError::InvalidFetchIndex(fetch_index));
    }
    let register = SHADER_CONSTANT_FETCH_BASE + usize::from(fetch_index) * 2;
    let words = gpu_registers
        .get(register..register + 2)
        .ok_or(RegisteredVertexFetchError::RegisterBankTooSmall)?;
    decode_guest_vertex_fetch_constant([words[0], words[1]])
        .map_err(RegisteredVertexFetchError::Fetch)
}

/// Resolve source register's floating-point vertex index and rounding
/// exactly once, then read the vertex through the guest-memory interface.
/// No guest draw is submitted or retired by this diagnostic reference path.
pub fn fetch_float_vertex_from_gpu_registers<M: GuestMemoryAccess>(
    memory: &M,
    registers: &mut ShaderRegisterFile,
    gpu_registers: &[u32],
    header: &VertexFetchHeader,
    instruction: [u32; 3],
) -> Result<(), RegisteredVertexFetchError<M::Error>> {
    let index = usize::from(header.fetch_constant_index);
    if index >= SHADER_VERTEX_FETCH_CONSTANT_COUNT {
        return Err(RegisteredVertexFetchError::InvalidFetchIndex(
            header.fetch_constant_index,
        ));
    }
    let word = SHADER_CONSTANT_FETCH_BASE + index * 2;
    let pair = gpu_registers
        .get(word..word + 2)
        .ok_or(RegisteredVertexFetchError::RegisterBankTooSmall)?;
    let constant = decode_guest_vertex_fetch_constant([pair[0], pair[1]]).map_err(|_| {
        RegisteredVertexFetchError::Fetch(GuestVertexFetchError::InvalidConstantType(
            (pair[0] & 3) as u8,
        ))
    })?;
    if header.source_relative {
        return Err(RegisteredVertexFetchError::Fetch(
            GuestVertexFetchError::UnsupportedFetch(
                VertexFetchError::UnsupportedRelativeAddressing,
            ),
        ));
    }
    let source = registers.temporary[usize::from(header.source_register)]
        [usize::from(header.source_component)];
    if !source.is_finite() || source < 0.0 {
        return Err(RegisteredVertexFetchError::InvalidVertexIndex);
    }
    let (_, _, round) = fetch_format(instruction);
    let value = if round {
        (f64::from(source) + 0.5).floor()
    } else {
        f64::from(source).floor()
    };
    if value > f64::from(u32::MAX) {
        return Err(RegisteredVertexFetchError::InvalidVertexIndex);
    }
    fetch_float_vertex_from_guest(
        memory,
        registers,
        constant,
        header,
        instruction,
        value as u32,
    )
    .map_err(RegisteredVertexFetchError::Fetch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenia_core::memory::{GuestAddress, GuestMemory};

    fn header() -> VertexFetchHeader {
        VertexFetchHeader {
            source_register: 1,
            destination_register: 2,
            source_relative: false,
            destination_relative: false,
            fetch_constant_index: 4,
            destination_swizzle: 0b011_010_001_000,
            source_component: 0,
            stride_dwords: 4,
            offset_dwords: 0,
            mini_fetch: false,
            predicated: false,
            predicate_condition: false,
        }
    }

    fn constant(address: u32, size_dwords: u32, endian: u8) -> GuestVertexFetchConstant {
        decode_guest_vertex_fetch_constant([
            (address & !3) | 3,
            (size_dwords << 2) | u32::from(endian),
        ])
        .unwrap()
    }

    #[test]
    fn resolves_pm4_fetch_registers_beyond_mmio_aperture() {
        let mut gpu_registers = vec![0_u32; xenia_core::gpu::XENON_GPU_REGISTER_COUNT];
        let pair = SHADER_CONSTANT_FETCH_BASE + 4 * 2;
        gpu_registers[pair] = 0x1003;
        gpu_registers[pair + 1] = (8 << 2) | 2;
        assert_eq!(
            read_vertex_fetch_constant_from_registers(&gpu_registers, 4).unwrap(),
            constant(0x1000, 8, 2)
        );
        assert_eq!(
            read_vertex_fetch_constant_from_registers(&gpu_registers[..0x4000], 4),
            Err(RegisteredVertexFetchError::RegisterBankTooSmall)
        );
        assert_eq!(
            read_vertex_fetch_constant_from_registers(&gpu_registers, 96),
            Err(RegisteredVertexFetchError::InvalidFetchIndex(96))
        );
    }

    #[test]
    fn resolves_float_index_and_fetch_constant_from_pm4_bank() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        for (i, value) in [1.0_f32, 2.0, 3.0, 4.0].iter().enumerate() {
            memory
                .write_u32_be(GuestAddress(0x1010 + (i as u32) * 4), value.to_bits())
                .unwrap();
        }
        let mut gpu_registers = vec![0_u32; xenia_core::gpu::XENON_GPU_REGISTER_COUNT];
        let pair = SHADER_CONSTANT_FETCH_BASE + 4 * 2;
        gpu_registers[pair] = 0x1003;
        gpu_registers[pair + 1] = (8 << 2) | 2;
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1][0] = 0.75;
        fetch_float_vertex_from_gpu_registers(
            &memory,
            &mut registers,
            &gpu_registers,
            &header(),
            [0, (38 << 16) | (1 << 15), 0],
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn rejects_missing_pm4_state_without_modifying_registers() {
        let memory = GuestMemory::new(GuestAddress(0x1000), 64);
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1][0] = -1.0;
        registers.temporary[2] = [9.0; 4];
        let original = registers.clone();
        let gpu_registers = vec![0_u32; xenia_core::gpu::XENON_GPU_REGISTER_COUNT];
        assert_eq!(
            fetch_float_vertex_from_gpu_registers(
                &memory,
                &mut registers,
                &gpu_registers,
                &header(),
                [0, 38 << 16, 0],
            ),
            Err(RegisteredVertexFetchError::Fetch(
                GuestVertexFetchError::InvalidConstantType(0)
            ))
        );
        assert_eq!(registers, original);
    }

    #[test]
    fn rejects_texture_fetch_constants_without_fabricating_a_buffer() {
        assert_eq!(
            decode_guest_vertex_fetch_constant([0, 0]),
            Err(GuestVertexFetchError::InvalidConstantType(0))
        );
        assert_eq!(constant(0x1000, 4, 2).base_address, 0x1000);
        assert_eq!(constant(0x1000, 4, 2).size_dwords, 4);
        assert_eq!(constant(0x1000, 4, 2).endian, 2);
    }

    #[test]
    fn fetches_exact_guest_bytes_from_second_vertex() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        for (index, value) in [1.0_f32, 2.0, 3.0, 4.0].iter().enumerate() {
            memory
                .write_u32_be(GuestAddress(0x1010 + (index as u32) * 4), value.to_bits())
                .unwrap();
        }
        let mut registers = ShaderRegisterFile::default();
        fetch_float_vertex_from_guest(
            &memory,
            &mut registers,
            constant(0x1000, 8, 2),
            &header(),
            [0, 38 << 16, 0],
            1,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn truncated_resource_and_unmapped_guest_memory_do_not_mutate_registers() {
        let memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[2] = [99.0; 4];
        let original = registers.clone();
        assert_eq!(
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                constant(0x1000, 4, 2),
                &header(),
                [0, 38 << 16, 0],
                1,
            ),
            Err(GuestVertexFetchError::ResourceOutOfBounds)
        );
        assert_eq!(registers, original);
        assert!(matches!(
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                constant(0x1000, 8, 2),
                &header(),
                [0, 38 << 16, 0],
                1,
            ),
            Err(GuestVertexFetchError::GuestMemory(_))
        ));
        assert_eq!(registers, original);
    }

    #[test]
    fn guest_fetch_applies_all_four_endian_modes_before_float_decode() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        memory
            .write_u32_be(GuestAddress(0x1000), 0x0102_0304)
            .unwrap();
        let mut h = header();
        h.stride_dwords = 1;
        h.destination_swizzle = 0b111_111_111_000;
        for (mode, expected_bits) in [
            (0, 0x0403_0201_u32),
            (1, 0x0304_0102),
            (2, 0x0102_0304),
            (3, 0x0201_0403),
        ] {
            let mut registers = ShaderRegisterFile::default();
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                constant(0x1000, 4, mode),
                &h,
                [0, 36 << 16, 0],
                0,
            )
            .unwrap();
            assert_eq!(registers.temporary[2][0].to_bits(), expected_bits);
        }
    }

    #[test]
    fn fetches_float16_vertex_data_from_exact_guest_dword_ranges() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        memory
            .write_u32_be(GuestAddress(0x1000), 0x3c00_4000)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x1004), 0x4200_4400)
            .unwrap();
        let mut h = header();
        h.stride_dwords = 1;
        h.destination_swizzle = 0b100_100_001_000;
        let mut registers = ShaderRegisterFile::default();
        fetch_float_vertex_from_guest(
            &memory,
            &mut registers,
            constant(0x1000, 1, 2),
            &h,
            [0, 31 << 16, 0],
            0,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [1.0, 2.0, 0.0, 0.0]);

        h.destination_swizzle = 0b011_010_001_000;
        fetch_float_vertex_from_guest(
            &memory,
            &mut registers,
            constant(0x1000, 2, 2),
            &h,
            [0, 32 << 16, 0],
            0,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [1.0, 2.0, 3.0, 4.0]);

        assert_eq!(
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                constant(0x1000, 1, 2),
                &h,
                [0, 32 << 16, 0],
                0,
            ),
            Err(GuestVertexFetchError::ResourceOutOfBounds)
        );
    }

    #[test]
    fn fetches_packed_vertex_formats_from_bounded_guest_memory() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 32);
        memory
            .write_u32_be(GuestAddress(0x1000), 0x4080_C0FF)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x1004), 0x8000_7FFF)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x1008), 0x8000_7FFF)
            .unwrap();
        let mut h = header();
        h.stride_dwords = 1;
        let mut registers = ShaderRegisterFile::default();

        fetch_float_vertex_from_guest(
            &memory,
            &mut registers,
            constant(0x1000, 1, 2),
            &h,
            [0, 6 << 16, 0],
            0,
        )
        .unwrap();
        assert_eq!(
            registers.temporary[2],
            [1.0, 192.0 / 255.0, 128.0 / 255.0, 64.0 / 255.0]
        );

        h.destination_swizzle = 0b100_100_001_000;
        fetch_float_vertex_from_guest(
            &memory,
            &mut registers,
            constant(0x1004, 1, 2),
            &h,
            [0, 25 << 16, 0],
            0,
        )
        .unwrap();
        assert_eq!(
            registers.temporary[2],
            [32767.0 / 65535.0, 32768.0 / 65535.0, 0.0, 0.0]
        );

        h.destination_swizzle = 0b011_010_001_000;
        h.stride_dwords = 2;
        fetch_float_vertex_from_guest(
            &memory,
            &mut registers,
            constant(0x1004, 2, 2),
            &h,
            [0, (26 << 16) | (1 << 12), 0],
            0,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [32767.0 / 32767.0, -1.0, 1.0, -1.0]);

        assert_eq!(
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                constant(0x1004, 1, 2),
                &h,
                [0, 26 << 16, 0],
                0,
            ),
            Err(GuestVertexFetchError::ResourceOutOfBounds)
        );
    }

    #[test]
    fn fetches_10_11_11_and_11_11_10_from_bounded_guest_memory() {
        let mut memory = GuestMemory::new(GuestAddress(0x2000), 8);
        memory
            .write_u32_be(GuestAddress(0x2000), 0xFFFF_FFFF)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x2004), (1023_u32 << 21) | (1024 << 10) | 512)
            .unwrap();
        let mut h = header();
        h.stride_dwords = 1;
        h.destination_swizzle = 0b100_010_001_000;
        let mut registers = ShaderRegisterFile::default();

        fetch_float_vertex_from_guest(
            &memory,
            &mut registers,
            constant(0x2000, 1, 2),
            &h,
            [0, 16 << 16, 0],
            0,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [1.0, 1.0, 1.0, 0.0]);

        fetch_float_vertex_from_guest(
            &memory,
            &mut registers,
            constant(0x2004, 1, 2),
            &h,
            [0, (17 << 16) | (1 << 13), 0],
            0,
        )
        .unwrap();
        assert_eq!(registers.temporary[2], [512.0, 1024.0, 1023.0, 0.0]);

        assert_eq!(
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                constant(0x2004, 0, 2),
                &h,
                [0, 16 << 16, 0],
                0,
            ),
            Err(GuestVertexFetchError::ResourceOutOfBounds)
        );
    }

    #[test]
    fn fetches_32bit_integer_vertex_data_from_bounded_guest_memory() {
        let mut memory = GuestMemory::new(GuestAddress(0x3000), 16);
        memory
            .write_u32_be(GuestAddress(0x3000), 0x8000_0000)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x3004), 0x0000_0001)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x3008), 0x0000_0002)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x300c), 0x0000_0003)
            .unwrap();
        let mut h = header();
        h.stride_dwords = 4;
        h.destination_swizzle = 0b011_010_001_000;
        let mut registers = ShaderRegisterFile::default();

        fetch_float_vertex_from_guest(
            &memory,
            &mut registers,
            constant(0x3000, 4, 2),
            &h,
            [0, (35 << 16) | (1 << 12) | (1 << 13), 0],
            0,
        )
        .unwrap();
        assert_eq!(
            registers.temporary[2],
            [-2_147_483_648.0, 1.0, 2.0, 3.0]
        );

        assert_eq!(
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                constant(0x3000, 3, 2),
                &h,
                [0, 35 << 16, 0],
                0,
            ),
            Err(GuestVertexFetchError::ResourceOutOfBounds)
        );
    }

    #[test]
    fn refuses_non_float_and_invalid_endian_without_mutating_registers() {
        let memory = GuestMemory::new(GuestAddress(0x1000), 64);
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[2] = [9.0; 4];
        let original = registers.clone();
        assert_eq!(
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                GuestVertexFetchConstant {
                    base_address: 0x1000,
                    size_dwords: 8,
                    endian: 4,
                },
                &header(),
                [0, 38 << 16, 0],
                0,
            ),
            Err(GuestVertexFetchError::UnsupportedEndian(4))
        );
        assert_eq!(registers, original);
        assert_eq!(
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                constant(0x1000, 8, 2),
                &header(),
                [0, 18 << 16, 0],
                0,
            ),
            Err(GuestVertexFetchError::UnsupportedFetch(
                VertexFetchError::UnsupportedFormat(18)
            ))
        );
        assert_eq!(registers, original);
    }
}
