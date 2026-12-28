//! Checked Xbox 360 GPU physical aperture to CPU-visible 0xA000_0000 alias.
//!
//! This supports only guest memory explicitly mapped in GuestAddressSpace;
//! it never silently allocates, maps MMIO, or assumes a missing page exists.
//! GPU physical words are big-endian through the CPU-visible alias.

use crate::address_space::{AddressSpaceError, GuestAddressSpace};
use crate::guest_arena::FlatMemory;
use crate::memory::GuestAddress;

pub const GPU_PHYSICAL_APERTURE_SIZE: u32 = 0x2000_0000;
pub const GPU_PHYSICAL_ALIAS_BASE: u32 = 0xA000_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicalGuestMemoryError {
    OutOfAperture,
    Misaligned,
    Mapping(AddressSpaceError),
}

pub fn gpu_physical_to_guest_address(
    physical: u32,
) -> Result<GuestAddress, PhysicalGuestMemoryError> {
    if physical >= GPU_PHYSICAL_APERTURE_SIZE {
        return Err(PhysicalGuestMemoryError::OutOfAperture);
    }
    Ok(GuestAddress(GPU_PHYSICAL_ALIAS_BASE + physical))
}

/// A mapped region of the physical aperture, in physical addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicalRegionInfo {
    pub base: u32,
    pub size: u32,
    pub writable: bool,
}

/// Exposes one exclusive, checked physical-memory window. The caller must map
/// the alias explicitly in the core address space before using the GPU path.
pub struct GuestPhysicalMemory<'a> {
    view: View<'a>,
}

enum View<'a> {
    Exclusive(&'a mut GuestAddressSpace),
    /// Shared with running guest threads: page flags decide what is accessible, and the order of
    /// accesses is up to the guest's fences, as on hardware.
    Flat(FlatMemory),
}

impl<'a> GuestPhysicalMemory<'a> {
    pub fn new(address_space: &'a mut GuestAddressSpace) -> Self {
        Self {
            view: View::Exclusive(address_space),
        }
    }

    pub fn flat(memory: FlatMemory) -> Self {
        Self {
            view: View::Flat(memory),
        }
    }

    pub fn read_u32_be(&self, physical: u32) -> Result<u32, PhysicalGuestMemoryError> {
        if physical & 3 != 0 {
            return Err(PhysicalGuestMemoryError::Misaligned);
        }
        let address = gpu_physical_to_guest_address(physical)?;
        if physical > GPU_PHYSICAL_APERTURE_SIZE - 4 {
            return Err(PhysicalGuestMemoryError::OutOfAperture);
        }
        match &self.view {
            View::Exclusive(space) => space.read_u32_be(address),
            // Command lists are read through here, millions of words a frame.
            View::Flat(flat) => flat
                .read_loose(address.0)
                .map(u32::from_be_bytes)
                .ok_or(AddressSpaceError::UnmappedAddress),
        }
        .map_err(PhysicalGuestMemoryError::Mapping)
    }

    /// Copies raw guest bytes from `physical` on, stopping at the first unmapped page; returns
    /// how many were copied. For bulk texture and vertex data.
    pub fn read_bytes(&self, physical: u32, out: &mut [u8]) -> usize {
        let Ok(address) = gpu_physical_to_guest_address(physical) else {
            return 0;
        };
        let available = (GPU_PHYSICAL_APERTURE_SIZE - physical) as usize;
        let length = out.len().min(available);
        match &self.view {
            View::Exclusive(space) => space.flat_memory().copy_out(address.0, &mut out[..length]),
            View::Flat(flat) => flat.copy_out(address.0, &mut out[..length]),
        }
    }

    /// Appends up to `count` words in host order, stopping at the first unmapped page; returns how
    /// many: none if only [`Self::read_u32_be`] knows what may be read.
    pub fn read_words(&self, physical: u32, count: u32, out: &mut Vec<u32>) -> u32 {
        let (View::Flat(flat), Ok(address)) = (&self.view, gpu_physical_to_guest_address(physical))
        else {
            return 0;
        };
        if physical & 3 != 0 {
            return 0;
        }
        let count = count.min((GPU_PHYSICAL_APERTURE_SIZE - physical) / 4);
        flat.copy_words(address.0, count as usize, out) as u32
    }

    /// See [`crate::guest_arena::FlatMemory::prefetch`].
    pub fn prefetch(&self, physical: u32, length: u32) {
        if let (View::Flat(flat), Ok(address)) =
            (&self.view, gpu_physical_to_guest_address(physical))
        {
            flat.prefetch(address.0, length.min(GPU_PHYSICAL_APERTURE_SIZE - physical));
        }
    }

    /// Hash of the bytes [`Self::read_bytes`] would copy, without copying them.
    pub fn content_hash(&self, physical: u32, length: u32) -> u64 {
        let Ok(address) = gpu_physical_to_guest_address(physical) else {
            return 0;
        };
        let length = length.min(GPU_PHYSICAL_APERTURE_SIZE - physical);
        match &self.view {
            View::Exclusive(space) => space.flat_memory().content_hash(address.0, length),
            View::Flat(flat) => flat.content_hash(address.0, length),
        }
    }

    /// The mapped region containing `physical`, or an error if it is unmapped.
    pub fn region(&self, physical: u32) -> Result<PhysicalRegionInfo, PhysicalGuestMemoryError> {
        let address = gpu_physical_to_guest_address(physical)?;
        let View::Exclusive(space) = &self.view else {
            // Only the old draw paths ask, which never run beside the guest.
            return Err(PhysicalGuestMemoryError::Mapping(
                AddressSpaceError::RegionNotFound,
            ));
        };
        let info = space
            .query_region(address)
            .map_err(PhysicalGuestMemoryError::Mapping)?;
        let base = info
            .base
            .0
            .checked_sub(GPU_PHYSICAL_ALIAS_BASE)
            .ok_or(PhysicalGuestMemoryError::OutOfAperture)?;
        let size = u32::try_from(info.size).map_err(|_| PhysicalGuestMemoryError::OutOfAperture)?;
        Ok(PhysicalRegionInfo {
            base,
            size,
            writable: info.permissions.write,
        })
    }

    /// Validate a future atomic GPU color resolve without writing any bytes.
    pub fn validate_u32_be_batch_writable(
        &self,
        addresses: &[u32],
    ) -> Result<(), PhysicalGuestMemoryError> {
        let mut mapped = Vec::with_capacity(addresses.len());
        for &physical in addresses {
            if physical & 3 != 0 {
                return Err(PhysicalGuestMemoryError::Misaligned);
            }
            if physical > GPU_PHYSICAL_APERTURE_SIZE - 4 {
                return Err(PhysicalGuestMemoryError::OutOfAperture);
            }
            mapped.push(gpu_physical_to_guest_address(physical)?);
        }
        match &self.view {
            View::Exclusive(space) => space.validate_u32_be_batch_writable(&mapped),
            View::Flat(flat) => {
                if mapped.iter().all(|address| flat.word_writable(address.0)) {
                    Ok(())
                } else {
                    Err(AddressSpaceError::PermissionDenied)
                }
            }
        }
        .map_err(PhysicalGuestMemoryError::Mapping)
    }

    pub fn write_u32_be_batch_atomic(
        &mut self,
        words: &[(u32, u32)],
    ) -> Result<(), PhysicalGuestMemoryError> {
        let mut mapped = Vec::with_capacity(words.len());
        for &(physical, word) in words {
            if physical & 3 != 0 {
                return Err(PhysicalGuestMemoryError::Misaligned);
            }
            if physical > GPU_PHYSICAL_APERTURE_SIZE - 4 {
                return Err(PhysicalGuestMemoryError::OutOfAperture);
            }
            mapped.push((gpu_physical_to_guest_address(physical)?, word));
        }
        match &mut self.view {
            View::Exclusive(space) => space.write_u32_be_batch_atomic(&mapped),
            View::Flat(flat) => {
                if mapped
                    .iter()
                    .all(|(address, _)| flat.word_writable(address.0))
                {
                    for (address, word) in mapped {
                        flat.publish_word(address.0, word);
                    }
                    Ok(())
                } else {
                    Err(AddressSpaceError::PermissionDenied)
                }
            }
        }
        .map_err(PhysicalGuestMemoryError::Mapping)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address_space::MemoryPermissions;

    #[test]
    fn gpu_aperture_words_roundtrip_only_through_mapped_alias() {
        let mut memory = GuestAddressSpace::new();
        memory
            .map(GuestAddress(0xA000_1000), 8, MemoryPermissions::READ_WRITE)
            .unwrap();
        memory
            .map(GuestAddress(0xA000_2000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        let mut physical = GuestPhysicalMemory::new(&mut memory);
        physical
            .write_u32_be_batch_atomic(&[(0x1000, 0x1234_5678), (0x2000, 0xAABB_CCDD)])
            .unwrap();
        assert_eq!(physical.read_u32_be(0x1000), Ok(0x1234_5678));
        assert_eq!(physical.read_u32_be(0x2000), Ok(0xAABB_CCDD));
        assert_eq!(
            memory.read_bytes(GuestAddress(0xA000_1000), 4).unwrap(),
            &[0x12, 0x34, 0x56, 0x78]
        );
    }

    #[test]
    fn many_words_at_once_are_those_read_one_by_one() {
        let mut memory = GuestAddressSpace::new();
        memory
            .map(
                GuestAddress(0xA000_1000),
                0x3000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let written: Vec<(u32, u32)> = (0..0xC00_u32)
            .map(|index| (0x1000 + index * 4, index.wrapping_mul(0x0102_0407)))
            .collect();
        GuestPhysicalMemory::new(&mut memory)
            .write_u32_be_batch_atomic(&written)
            .unwrap();
        let physical = GuestPhysicalMemory::flat(memory.flat_memory());
        for (address, count, there) in [(0x1000, 3, 3), (0x1FFC, 0x500, 0x500), (0x3FF8, 9, 2)] {
            let mut words = vec![7];
            assert_eq!(physical.read_words(address, count, &mut words), there);
            let single = (0..there).map(|index| physical.read_u32_be(address + index * 4).unwrap());
            assert_eq!(words[1..], single.collect::<Vec<_>>());
        }
        assert_eq!(physical.read_words(0x1002, 1, &mut Vec::new()), 0);
        assert_eq!(
            physical.read_words(GPU_PHYSICAL_APERTURE_SIZE, 1, &mut Vec::new()),
            0
        );
    }

    #[test]
    fn physical_color_preflight_checks_all_rows_without_writing() {
        let mut memory = GuestAddressSpace::new();
        memory
            .map(GuestAddress(0xA000_3000), 8, MemoryPermissions::READ_WRITE)
            .unwrap();
        memory
            .map(GuestAddress(0xA000_3040), 8, MemoryPermissions::READ_WRITE)
            .unwrap();
        let physical = GuestPhysicalMemory::new(&mut memory);
        assert_eq!(
            physical.validate_u32_be_batch_writable(&[0x3000, 0x3004, 0x3040, 0x3044]),
            Ok(())
        );
        assert_eq!(physical.read_u32_be(0x3000), Ok(0));
        assert_eq!(
            physical.validate_u32_be_batch_writable(&[0x3000, 0x3080]),
            Err(PhysicalGuestMemoryError::Mapping(
                AddressSpaceError::UnmappedAddress
            ))
        );
        assert_eq!(
            physical.validate_u32_be_batch_writable(&[0x3000, 0x3000]),
            Err(PhysicalGuestMemoryError::Mapping(
                AddressSpaceError::AddressRangeOverflow
            ))
        );
        assert_eq!(
            physical.validate_u32_be_batch_writable(&[0x3002]),
            Err(PhysicalGuestMemoryError::Misaligned)
        );
        assert_eq!(physical.read_u32_be(0x3000), Ok(0));
    }

    #[test]
    fn physical_batch_rejects_unmapped_readonly_misaligned_and_aperture_without_partial_write() {
        let mut memory = GuestAddressSpace::new();
        memory
            .map(GuestAddress(0xA000_1000), 8, MemoryPermissions::READ_WRITE)
            .unwrap();
        memory
            .map(GuestAddress(0xA000_2000), 4, MemoryPermissions::READ_ONLY)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0xA000_1000), 0xDEAD_BEEF)
            .unwrap();
        let mut physical = GuestPhysicalMemory::new(&mut memory);
        for (second, expected) in [
            (
                0x2000,
                PhysicalGuestMemoryError::Mapping(AddressSpaceError::PermissionDenied),
            ),
            (
                0x3000,
                PhysicalGuestMemoryError::Mapping(AddressSpaceError::UnmappedAddress),
            ),
            (0x1002, PhysicalGuestMemoryError::Misaligned),
            (0x2000_0000, PhysicalGuestMemoryError::OutOfAperture),
        ] {
            assert_eq!(
                physical.write_u32_be_batch_atomic(&[(0x1000, 0), (second, 1)]),
                Err(expected)
            );
            assert_eq!(physical.read_u32_be(0x1000), Ok(0xDEAD_BEEF));
        }
        assert_eq!(
            physical.read_u32_be(0x2000_0000),
            Err(PhysicalGuestMemoryError::OutOfAperture)
        );
    }
}
