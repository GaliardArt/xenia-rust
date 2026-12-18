//! Read-only view of physical guest memory while a PM4 draw is pending.
//!
//! This is a diagnostic resource probe, not vertex shader execution or
//! rasterization. It never signals fences or retires PM4 commands.

use std::cell::RefCell;

use crate::draw_resources::DrawResourcePlan;
use crate::guest_vertex_fetch::{GuestVertexFetchError, fetch_float_vertex_from_guest};
use crate::shader::ShaderRegisterFile;
use xenia_core::memory::{GuestAddress, GuestMemoryAccess};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicalReadError {
    OutOfAperture(u32),
    Unmapped(u32),
    ReadOnly,
}

/// Exposes the GPU PM4 physical callback through the existing read-only
/// guest memory contract. The callback returns a CPU-visible big-endian word.
pub struct PhysicalGuestReader<'a> {
    read_word: RefCell<&'a mut dyn FnMut(u32) -> Option<u32>>,
}

impl<'a> PhysicalGuestReader<'a> {
    pub fn new(callback: &'a mut dyn FnMut(u32) -> Option<u32>) -> Self {
        Self {
            read_word: RefCell::new(callback),
        }
    }
}

impl GuestMemoryAccess for PhysicalGuestReader<'_> {
    type Error = PhysicalReadError;

    fn read_u8(&self, address: GuestAddress) -> Result<u8, Self::Error> {
        if address.0 > 0x1FFF_FFFF {
            return Err(PhysicalReadError::OutOfAperture(address.0));
        }
        let aligned = address.0 & !3;
        let word =
            (self.read_word.borrow_mut())(aligned).ok_or(PhysicalReadError::Unmapped(aligned))?;
        Ok(word.to_be_bytes()[(address.0 & 3) as usize])
    }

    fn write_u8(&mut self, _address: GuestAddress, _value: u8) -> Result<(), Self::Error> {
        Err(PhysicalReadError::ReadOnly)
    }

    /// Snapshot each aligned guest word once, even for unaligned byte ranges.
    /// Stage the entire read so a missing word never changes caller output.
    fn read_bytes(&self, address: GuestAddress, data: &mut [u8]) -> Result<(), Self::Error> {
        if data.is_empty() {
            return Ok(());
        }
        const LAST_PHYSICAL_BYTE: u64 = 0x1FFF_FFFF;
        let start = u64::from(address.0);
        let end = start + data.len() as u64 - 1;
        if start > LAST_PHYSICAL_BYTE {
            return Err(PhysicalReadError::OutOfAperture(address.0));
        }
        if end > LAST_PHYSICAL_BYTE {
            return Err(PhysicalReadError::OutOfAperture(
                u32::try_from(end).unwrap_or(u32::MAX),
            ));
        }
        let mut staged = vec![0_u8; data.len()];
        let mut aligned = start & !3;
        while aligned <= end {
            let word = (self.read_word.borrow_mut())(aligned as u32)
                .ok_or(PhysicalReadError::Unmapped(aligned as u32))?;
            let bytes = word.to_be_bytes();
            let copy_start = start.max(aligned);
            let copy_end = end.min(aligned + 3);
            for offset in copy_start..=copy_end {
                staged[(offset - start) as usize] = bytes[(offset - aligned) as usize];
            }
            aligned += 4;
        }
        data.copy_from_slice(&staged);
        Ok(())
    }

    fn read_u32_be(&self, address: GuestAddress) -> Result<u32, Self::Error> {
        let mut bytes = [0; 4];
        self.read_bytes(address, &mut bytes)?;
        Ok(u32::from_be_bytes(bytes))
    }

    fn read_u64_be(&self, address: GuestAddress) -> Result<u64, Self::Error> {
        let mut bytes = [0; 8];
        self.read_bytes(address, &mut bytes)?;
        Ok(u64::from_be_bytes(bytes))
    }

    fn write_u32_be(&mut self, _address: GuestAddress, _value: u32) -> Result<(), Self::Error> {
        Err(PhysicalReadError::ReadOnly)
    }

    fn write_u64_be(&mut self, _address: GuestAddress, _value: u64) -> Result<(), Self::Error> {
        Err(PhysicalReadError::ReadOnly)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VertexResourceSample {
    pub vertex_index: u32,
    pub instruction_address: usize,
    pub destination_register: u8,
    pub components: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrawResourceReadError {
    Fetch(GuestVertexFetchError<PhysicalReadError>),
}

/// Inspect the vertex buffers referenced by a prepared draw. Each read uses
/// the actual PM4 physical callback and the resolved Xenos fetch constant.
/// Vertex indices are explicit: evaluating shader ALU to derive source
/// registers is still pending, so samples are NOT shader outputs.
pub fn sample_draw_vertex_resources(
    plan: &DrawResourcePlan,
    read_physical: &mut dyn FnMut(u32) -> Option<u32>,
) -> Result<Vec<VertexResourceSample>, DrawResourceReadError> {
    let memory = PhysicalGuestReader::new(read_physical);
    let mut samples = Vec::new();
    for &vertex_index in &plan.vertex_indices {
        for fetch in &plan.vertex_fetches {
            let mut registers = ShaderRegisterFile::default();
            fetch_float_vertex_from_guest(
                &memory,
                &mut registers,
                fetch.constant,
                &fetch.header,
                fetch.instruction,
                vertex_index,
            )
            .map_err(DrawResourceReadError::Fetch)?;
            samples.push(VertexResourceSample {
                vertex_index,
                instruction_address: fetch.instruction_address,
                destination_register: fetch.header.destination_register,
                components: registers.temporary[usize::from(fetch.header.destination_register)],
            });
        }
    }
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw_resources::BoundVertexFetch;
    use crate::guest_vertex_fetch::GuestVertexFetchConstant;
    use crate::shader::VertexFetchHeader;

    fn plan(indices: &[u32]) -> DrawResourcePlan {
        let header = VertexFetchHeader {
            source_register: 0,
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
        };
        DrawResourcePlan {
            primitive_type: 4,
            vertex_indices: indices.to_vec(),
            vertex_fetches: vec![BoundVertexFetch {
                instruction_address: 1,
                instruction: [0, 38 << 16, 0],
                index_instruction: [0, 38 << 16, 0],
                header,
                constant: GuestVertexFetchConstant {
                    base_address: 0x1000,
                    size_dwords: 8,
                    endian: 2,
                },
            }],
            vertex_clause_count: 1,
            pixel_clause_count: 0,
            bool_constants: [0; 8],
            loop_constants: [0; 32],
            vertex_constant_bits: [[0; 4]; 256],
        }
    }

    #[test]
    fn probes_real_callback_words_and_respects_draw_index_order() {
        let words = [
            1.0_f32.to_bits(),
            2.0_f32.to_bits(),
            3.0_f32.to_bits(),
            4.0_f32.to_bits(),
            5.0_f32.to_bits(),
            6.0_f32.to_bits(),
            7.0_f32.to_bits(),
            8.0_f32.to_bits(),
        ];
        let mut read = |addr: u32| {
            let offset = addr.checked_sub(0x1000)?;
            words.get((offset / 4) as usize).copied()
        };
        let samples = sample_draw_vertex_resources(&plan(&[1, 0]), &mut read).unwrap();
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].vertex_index, 1);
        assert_eq!(samples[0].components, [5.0, 6.0, 7.0, 8.0]);
        assert_eq!(samples[1].components, [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn missing_guest_word_rejects_probe_without_substituting_zeros() {
        let mut read = |_addr: u32| None;
        assert_eq!(
            sample_draw_vertex_resources(&plan(&[0]), &mut read),
            Err(DrawResourceReadError::Fetch(
                GuestVertexFetchError::GuestMemory(PhysicalReadError::Unmapped(0x1000),)
            ))
        );
    }

    #[test]
    fn byte_ranges_snapshot_each_physical_word_only_once() {
        let mut calls = Vec::new();
        let mut read = |addr: u32| {
            calls.push(addr);
            Some(match addr {
                0x1000 => 0x1122_3344,
                0x1004 => 0x5566_7788,
                _ => return None,
            })
        };
        let reader = PhysicalGuestReader::new(&mut read);
        let mut data = [0; 6];
        reader.read_bytes(GuestAddress(0x1001), &mut data).unwrap();
        assert_eq!(data, [0x22, 0x33, 0x44, 0x55, 0x66, 0x77]);
        assert_eq!(calls, [0x1000, 0x1004]);
    }

    #[test]
    fn failed_physical_range_does_not_partially_modify_output() {
        let mut calls = Vec::new();
        let mut read = |addr: u32| {
            calls.push(addr);
            (addr == 0x1000).then_some(0x1234_5678)
        };
        let reader = PhysicalGuestReader::new(&mut read);
        let mut data = [0xAA; 8];
        assert_eq!(
            reader.read_bytes(GuestAddress(0x1000), &mut data),
            Err(PhysicalReadError::Unmapped(0x1004))
        );
        assert_eq!(data, [0xAA; 8]);
        assert_eq!(calls, [0x1000, 0x1004]);
    }

    #[test]
    fn physical_range_cannot_cross_aperture_or_wrap_address_space() {
        let mut reads = 0;
        let mut read = |_addr: u32| {
            reads += 1;
            Some(u32::MAX)
        };
        let reader = PhysicalGuestReader::new(&mut read);
        let mut data = [0xAA; 2];
        assert_eq!(
            reader.read_bytes(GuestAddress(0x1FFF_FFFF), &mut data),
            Err(PhysicalReadError::OutOfAperture(0x2000_0000))
        );
        assert_eq!(
            reader.read_bytes(GuestAddress(u32::MAX), &mut data),
            Err(PhysicalReadError::OutOfAperture(u32::MAX))
        );
        assert_eq!(reads, 0);
        assert_eq!(data, [0xAA; 2]);
    }

    #[test]
    fn physical_reader_refuses_writes_and_out_of_aperture_access() {
        let mut read = |_addr: u32| Some(0x1122_3344);
        let mut memory = PhysicalGuestReader::new(&mut read);
        assert_eq!(memory.read_u8(GuestAddress(0x1001)), Ok(0x22));
        assert_eq!(
            memory.read_u8(GuestAddress(0x2000_0000)),
            Err(PhysicalReadError::OutOfAperture(0x2000_0000))
        );
        assert_eq!(
            memory.write_u8(GuestAddress(0x1000), 0),
            Err(PhysicalReadError::ReadOnly)
        );
    }
}
