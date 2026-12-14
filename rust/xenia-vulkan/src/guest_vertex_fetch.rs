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
    // On the little-endian Xenos memory interface, no swap means LE
    // word interpretation, and 8-in-32 reverses each 32-bit word.
    // Other permutations are not yet modeled by the float fetch reference.
    let order = match constant.endian {
        0 => VertexByteOrder::LittleEndian,
        2 => VertexByteOrder::BigEndian,
        value => return Err(GuestVertexFetchError::UnsupportedEndian(value)),
    };
    let (format, exponent, _round) = fetch_format(instruction);
    if exponent != 0 {
        return Err(GuestVertexFetchError::UnsupportedFetch(
            VertexFetchError::UnsupportedExponentAdjustment(exponent),
        ));
    }
    let count = match format {
        36 => 1_u64,
        37 => 2,
        57 => 3,
        38 => 4,
        other => {
            return Err(GuestVertexFetchError::UnsupportedFetch(
                VertexFetchError::UnsupportedFormat(other),
            ));
        }
    };
    let effective_dwords = u64::from(vertex_index)
        .checked_mul(u64::from(header.stride_dwords))
        .and_then(|v| i64::try_from(v).ok())
        .and_then(|v| v.checked_add(i64::from(header.offset_dwords)))
        .ok_or(GuestVertexFetchError::AddressOverflow)?;
    let end = effective_dwords
        .checked_add(i64::try_from(count).map_err(|_| GuestVertexFetchError::AddressOverflow)?)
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
    let byte_count =
        usize::try_from(count * 4).map_err(|_| GuestVertexFetchError::AddressOverflow)?;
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
    fn refuses_non_float_and_unsupported_endian() {
        let memory = GuestMemory::new(GuestAddress(0x1000), 64);
        let mut registers = ShaderRegisterFile::default();
        assert_eq!(
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                constant(0x1000, 8, 1),
                &header(),
                [0, 38 << 16, 0],
                0,
            ),
            Err(GuestVertexFetchError::UnsupportedEndian(1))
        );
        assert_eq!(
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                constant(0x1000, 8, 2),
                &header(),
                [0, 6 << 16, 0],
                0,
            ),
            Err(GuestVertexFetchError::UnsupportedFetch(
                VertexFetchError::UnsupportedFormat(6)
            ))
        );
    }
}
