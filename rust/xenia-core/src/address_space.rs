//! Region-based guest address space with explicit permissions.
//!
//! MMIO routing, page-level protection changes, aliases, physical mappings, and
//! invalidation callbacks are intentionally not implemented yet.

use core::fmt;

use crate::memory::{GuestAddress, GuestMemory, MemoryError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryPermissions {
    pub read: bool,
    pub write: bool,
    pub execute: bool,
}

impl MemoryPermissions {
    pub const READ_ONLY: Self = Self {
        read: true,
        write: false,
        execute: false,
    };
    pub const READ_WRITE: Self = Self {
        read: true,
        write: true,
        execute: false,
    };
    pub const READ_EXECUTE: Self = Self {
        read: true,
        write: false,
        execute: true,
    };
    pub const READ_WRITE_EXECUTE: Self = Self {
        read: true,
        write: true,
        execute: true,
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuestMemoryRegionInfo {
    pub base: GuestAddress,
    pub size: usize,
    pub allocation_permissions: MemoryPermissions,
    pub permissions: MemoryPermissions,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressSpaceError {
    EmptyRegion,
    AddressRangeOverflow,
    OverlappingRegion,
    RegionNotFound,
    UnmappedAddress,
    PermissionDenied,
    Memory(MemoryError),
}

impl fmt::Display for AddressSpaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyRegion => f.write_str("cannot map an empty guest region"),
            Self::AddressRangeOverflow => f.write_str("guest region exceeds address space"),
            Self::OverlappingRegion => f.write_str("guest region overlaps an existing mapping"),
            Self::RegionNotFound => f.write_str("guest region was not found"),
            Self::UnmappedAddress => f.write_str("guest address is not mapped"),
            Self::PermissionDenied => f.write_str("guest memory permission denied"),
            Self::Memory(error) => write!(f, "guest memory: {error}"),
        }
    }
}

impl std::error::Error for AddressSpaceError {}

impl From<MemoryError> for AddressSpaceError {
    fn from(value: MemoryError) -> Self {
        Self::Memory(value)
    }
}

#[derive(Clone, Debug)]
struct Region {
    base: GuestAddress,
    // All committed and uncommitted fragments of one reservation have
    // the same allocation_base, allowing MEM_RELEASE to free them as one.
    allocation_base: GuestAddress,
    size: usize,
    // A reservation consumes guest address space, not host physical memory.
    // Backing is installed when the complete region is committed.
    memory: Option<GuestMemory>,
    allocation_permissions: MemoryPermissions,
    permissions: MemoryPermissions,
}

impl Region {
    fn start(&self) -> u64 {
        self.base.0 as u64
    }

    fn end(&self) -> u64 {
        self.start() + self.size as u64
    }

    fn contains(&self, address: GuestAddress) -> bool {
        let address = address.0 as u64;
        address >= self.start() && address < self.end()
    }
}

/// A non-overlapping collection of guest memory regions.
#[derive(Clone, Debug, Default)]
pub struct GuestAddressSpace {
    regions: Vec<Region>,
    /// Index of the region the last lookup hit; checked before the binary search. Only a hint:
    /// it is validated against the region's bounds on every use.
    last_region: LastRegion,
}

#[derive(Debug, Default)]
struct LastRegion(std::sync::atomic::AtomicUsize);

impl Clone for LastRegion {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl GuestAddressSpace {
    pub fn new() -> Self {
        Self::default()
    }

    /// Finds an aligned free range in [range_start, range_end) and maps it.
    pub fn map_first_fit(
        &mut self,
        size: usize,
        alignment: u32,
        range_start: GuestAddress,
        range_end: u64,
        permissions: MemoryPermissions,
    ) -> Result<GuestAddress, AddressSpaceError> {
        if size == 0 {
            return Err(AddressSpaceError::EmptyRegion);
        }
        if alignment == 0 || !alignment.is_power_of_two() {
            return Err(AddressSpaceError::AddressRangeOverflow);
        }
        let lower = range_start.0 as u64;
        let upper = range_end.min((u32::MAX as u64) + 1);
        let size = size as u64;
        if lower >= upper || size > upper - lower {
            return Err(AddressSpaceError::AddressRangeOverflow);
        }
        let align_up = |value: u64| -> Option<u64> {
            value
                .checked_add(alignment as u64 - 1)
                .map(|value| value & !((alignment as u64) - 1))
        };
        let mut candidate = align_up(lower).ok_or(AddressSpaceError::AddressRangeOverflow)?;
        for region in &self.regions {
            if region.end() <= candidate || region.start() >= upper {
                continue;
            }
            let candidate_end = candidate
                .checked_add(size)
                .ok_or(AddressSpaceError::AddressRangeOverflow)?;
            if candidate_end <= region.start() {
                break;
            }
            candidate = align_up(region.end()).ok_or(AddressSpaceError::AddressRangeOverflow)?;
        }
        let end = candidate
            .checked_add(size)
            .ok_or(AddressSpaceError::AddressRangeOverflow)?;
        if end > upper || candidate > u32::MAX as u64 {
            return Err(AddressSpaceError::AddressRangeOverflow);
        }
        let base = GuestAddress(candidate as u32);
        self.map(base, size as usize, permissions)?;
        Ok(base)
    }

    /// Reserves an aligned guest virtual-address range without committing RAM.
    pub fn reserve_first_fit(
        &mut self,
        size: usize,
        alignment: u32,
        range_start: GuestAddress,
        range_end: u64,
    ) -> Result<GuestAddress, AddressSpaceError> {
        if size == 0 {
            return Err(AddressSpaceError::EmptyRegion);
        }
        if alignment == 0 || !alignment.is_power_of_two() {
            return Err(AddressSpaceError::AddressRangeOverflow);
        }
        let lower = range_start.0 as u64;
        let upper = range_end.min((u32::MAX as u64) + 1);
        let size64 = size as u64;
        if lower >= upper || size64 > upper - lower {
            return Err(AddressSpaceError::AddressRangeOverflow);
        }
        let align_up = |value: u64| {
            value
                .checked_add(alignment as u64 - 1)
                .map(|v| v & !(alignment as u64 - 1))
        };
        let mut candidate = align_up(lower).ok_or(AddressSpaceError::AddressRangeOverflow)?;
        for region in &self.regions {
            if region.end() <= candidate || region.start() >= upper {
                continue;
            }
            let end = candidate
                .checked_add(size64)
                .ok_or(AddressSpaceError::AddressRangeOverflow)?;
            if end <= region.start() {
                break;
            }
            candidate = align_up(region.end()).ok_or(AddressSpaceError::AddressRangeOverflow)?;
        }
        if candidate
            .checked_add(size64)
            .ok_or(AddressSpaceError::AddressRangeOverflow)?
            > upper
            || candidate > u32::MAX as u64
        {
            return Err(AddressSpaceError::AddressRangeOverflow);
        }
        let base = GuestAddress(candidate as u32);
        self.reserve(base, size)?;
        Ok(base)
    }

    /// Records only a virtual range; accesses remain inaccessible.
    pub fn reserve(&mut self, base: GuestAddress, size: usize) -> Result<(), AddressSpaceError> {
        self.validate_new_region(base, size)?;
        let no_access = MemoryPermissions {
            read: false,
            write: false,
            execute: false,
        };
        self.regions.push(Region {
            base,
            allocation_base: base,
            size,
            memory: None,
            allocation_permissions: no_access,
            permissions: no_access,
        });
        self.regions.sort_by_key(Region::start);
        Ok(())
    }

    fn validate_new_region(
        &self,
        base: GuestAddress,
        size: usize,
    ) -> Result<(), AddressSpaceError> {
        if size == 0 {
            return Err(AddressSpaceError::EmptyRegion);
        }
        let start = base.0 as u64;
        let end = start
            .checked_add(size as u64)
            .ok_or(AddressSpaceError::AddressRangeOverflow)?;
        if end > (u32::MAX as u64) + 1 {
            return Err(AddressSpaceError::AddressRangeOverflow);
        }
        if self
            .regions
            .iter()
            .any(|region| start < region.end() && region.start() < end)
        {
            return Err(AddressSpaceError::OverlappingRegion);
        }
        Ok(())
    }

    /// Maps a zero-initialized region. Region end may equal 2^32, but not exceed it.
    pub fn map(
        &mut self,
        base: GuestAddress,
        size: usize,
        permissions: MemoryPermissions,
    ) -> Result<(), AddressSpaceError> {
        self.validate_new_region(base, size)?;
        let memory = GuestMemory::try_new(base, size)?;
        self.regions.push(Region {
            base,
            allocation_base: base,
            size,
            memory: Some(memory),
            allocation_permissions: permissions,
            permissions,
        });
        self.regions.sort_by_key(Region::start);
        Ok(())
    }

    /// Commit a page-aligned subrange of a virtual reservation. Leave all
    /// other addresses reserved and inaccessible, without host backing.
    /// Backing allocation is attempted before any region metadata is changed.
    pub fn commit_reserved(
        &mut self,
        base: GuestAddress,
        size: usize,
        permissions: MemoryPermissions,
    ) -> Result<(), AddressSpaceError> {
        if size == 0 || base.0 & 0xFFF != 0 || size & 0xFFF != 0 {
            return Err(AddressSpaceError::AddressRangeOverflow);
        }
        let end = u64::from(base.0)
            .checked_add(size as u64)
            .ok_or(AddressSpaceError::AddressRangeOverflow)?;
        let index = self
            .regions
            .iter()
            .position(|region| {
                region.contains(base) && end <= region.end() && region.memory.is_none()
            })
            .ok_or(AddressSpaceError::RegionNotFound)?;
        let backing = GuestMemory::try_new(base, size)?;
        let old = self.regions.remove(index);
        let reservation_base = old.allocation_base;
        let previous = old.permissions;
        let old_end = old.end();
        if base.0 > old.base.0 {
            self.regions.push(Region {
                base: old.base,
                allocation_base: reservation_base,
                size: (base.0 - old.base.0) as usize,
                memory: None,
                allocation_permissions: previous,
                permissions: previous,
            });
        }
        self.regions.push(Region {
            base,
            allocation_base: reservation_base,
            size,
            memory: Some(backing),
            allocation_permissions: permissions,
            permissions,
        });
        if end < old_end {
            self.regions.push(Region {
                base: GuestAddress(end as u32),
                allocation_base: reservation_base,
                size: (old_end - end) as usize,
                memory: None,
                allocation_permissions: previous,
                permissions: previous,
            });
        }
        self.regions.sort_by_key(Region::start);
        Ok(())
    }

    /// Decommits a page-aligned subrange of one committed reservation
    /// fragment. Unaffected pages retain their contents and permissions.
    /// All replacement backings are prepared before the original is removed.
    pub fn decommit_reserved(
        &mut self,
        base: GuestAddress,
        size: usize,
    ) -> Result<(), AddressSpaceError> {
        if size == 0 || base.0 & 0xFFF != 0 || size & 0xFFF != 0 {
            return Err(AddressSpaceError::AddressRangeOverflow);
        }
        let end = u64::from(base.0)
            .checked_add(size as u64)
            .ok_or(AddressSpaceError::AddressRangeOverflow)?;
        let index = self
            .regions
            .iter()
            .position(|region| {
                region.contains(base) && end <= region.end() && region.memory.is_some()
            })
            .ok_or(AddressSpaceError::RegionNotFound)?;
        let old = &self.regions[index];
        let backing = old
            .memory
            .as_ref()
            .ok_or(AddressSpaceError::RegionNotFound)?;
        let left_size = (base.0 - old.base.0) as usize;
        let right_size = (old.end() - end) as usize;
        // Never discard the backing until all surviving pages have been
        // copied successfully. This preserves data on allocation failure.
        let mut survivors = Vec::<Region>::new();
        for (address, length) in [
            (old.base, left_size),
            (GuestAddress(end as u32), right_size),
        ] {
            if length == 0 {
                continue;
            }
            let bytes = backing.read_bytes(address, length)?;
            let mut memory = GuestMemory::try_new(address, length)?;
            memory.write_bytes(address, bytes)?;
            survivors.push(Region {
                base: address,
                allocation_base: old.allocation_base,
                size: length,
                memory: Some(memory),
                allocation_permissions: old.allocation_permissions,
                permissions: old.permissions,
            });
        }
        survivors.push(Region {
            base,
            allocation_base: old.allocation_base,
            size,
            memory: None,
            allocation_permissions: old.allocation_permissions,
            permissions: MemoryPermissions {
                read: false,
                write: false,
                execute: false,
            },
        });
        self.regions.remove(index);
        self.regions.extend(survivors);
        self.regions.sort_by_key(Region::start);
        Ok(())
    }

    /// Total virtual-address span of one reservation, including sparse fragments.
    pub fn reservation_size(&self, base: GuestAddress) -> Result<usize, AddressSpaceError> {
        if !self
            .regions
            .iter()
            .any(|region| region.base == base && region.allocation_base == base)
        {
            return Err(AddressSpaceError::RegionNotFound);
        }
        Ok(self
            .regions
            .iter()
            .filter(|region| region.allocation_base == base)
            .map(|region| region.size)
            .sum())
    }

    /// Release all fragments of one reservation (even if only some pages
    /// were committed). Non-reserved mappings also have a unique base.
    pub fn release_reservation(&mut self, base: GuestAddress) -> Result<(), AddressSpaceError> {
        if !self
            .regions
            .iter()
            .any(|region| region.allocation_base == base && region.base == base)
        {
            return Err(AddressSpaceError::RegionNotFound);
        }
        self.regions.retain(|region| region.allocation_base != base);
        Ok(())
    }

    /// Maps a zero-filled region and initializes its prefix from guest image bytes.
    pub fn map_initialized(
        &mut self,
        base: GuestAddress,
        size: usize,
        permissions: MemoryPermissions,
        initial_bytes: &[u8],
    ) -> Result<(), AddressSpaceError> {
        if initial_bytes.len() > size {
            return Err(AddressSpaceError::Memory(MemoryError::OutOfBounds));
        }
        self.map(base, size, permissions)?;
        let region = self
            .regions
            .iter_mut()
            .find(|region| region.base == base)
            .ok_or(AddressSpaceError::RegionNotFound)?;
        if let Err(error) = region
            .memory
            .as_mut()
            .expect("mapped region")
            .write_bytes(base, initial_bytes)
        {
            self.regions.retain(|region| region.base != base);
            return Err(error.into());
        }
        Ok(())
    }

    pub fn read_bytes(
        &self,
        address: GuestAddress,
        size: usize,
    ) -> Result<&[u8], AddressSpaceError> {
        let region = self.find_region(address)?;
        if !region.permissions.read {
            return Err(AddressSpaceError::PermissionDenied);
        }
        Ok(region
            .memory
            .as_ref()
            .ok_or(AddressSpaceError::PermissionDenied)?
            .read_bytes(address, size)?)
    }

    pub fn write_bytes(
        &mut self,
        address: GuestAddress,
        bytes: &[u8],
    ) -> Result<(), AddressSpaceError> {
        // Adjacent committed regions are one contiguous range to the guest (a loader's 64 KiB
        // allocations back to back), so a buffer may span them. Every piece is checked before
        // the first byte is written.
        let mut pieces = Vec::new();
        let mut cursor = u64::from(address.0);
        let end = cursor + bytes.len() as u64;
        while cursor < end {
            let at = GuestAddress(cursor as u32);
            let index = self
                .region_index(at)
                .ok_or(AddressSpaceError::UnmappedAddress)?;
            let region = &self.regions[index];
            if !region.permissions.write || region.memory.is_none() {
                return Err(AddressSpaceError::PermissionDenied);
            }
            let piece_end = end.min(region.end());
            pieces.push((index, cursor, piece_end));
            cursor = piece_end;
        }
        let start = u64::from(address.0);
        for (index, from, to) in pieces {
            self.regions[index]
                .memory
                .as_mut()
                .expect("checked committed backing")
                .write_bytes(
                    GuestAddress(from as u32),
                    &bytes[(from - start) as usize..(to - start) as usize],
                )?;
        }
        Ok(())
    }

    /// Copies `size` bytes that may span adjacent readable regions.
    pub fn read_bytes_spanning(
        &self,
        address: GuestAddress,
        size: usize,
    ) -> Result<Vec<u8>, AddressSpaceError> {
        let mut out = Vec::with_capacity(size);
        let mut cursor = u64::from(address.0);
        let end = cursor + size as u64;
        while cursor < end {
            let at = GuestAddress(cursor as u32);
            let region = self.find_region(at)?;
            if !region.permissions.read {
                return Err(AddressSpaceError::PermissionDenied);
            }
            let piece_end = end.min(region.end());
            out.extend_from_slice(
                region
                    .memory
                    .as_ref()
                    .ok_or(AddressSpaceError::PermissionDenied)?
                    .read_bytes(at, (piece_end - cursor) as usize)?,
            );
            cursor = piece_end;
        }
        Ok(out)
    }

    /// Atomically writes a batch of big-endian guest words to mapped memory.
    ///
    /// Every address, four-byte range, write permission, and committed
    /// backing is checked before the first byte is modified. The caller
    /// retains exclusive &mut access throughout; MMIO and aliases must be
    /// handled by a higher-level physical-memory transaction.
    pub fn write_u32_be_batch_atomic(
        &mut self,
        writes: &[(GuestAddress, u32)],
    ) -> Result<(), AddressSpaceError> {
        let addresses: Vec<_> = writes.iter().map(|&(address, _)| address).collect();
        self.validate_u32_be_batch_writable(&addresses)?;
        let destinations: Vec<_> = writes
            .iter()
            .map(|&(address, value)| {
                let region_index = self
                    .region_index(address)
                    .expect("preflight verified region");
                (region_index, address, value)
            })
            .collect();
        // The exact checked region and immutable backing layout are still
        // owned by this &mut self. Every write below is therefore infallible.
        for (index, address, value) in destinations {
            self.regions[index]
                .memory
                .as_mut()
                .expect("preflight verified committed memory")
                .write_u32_be(address, value)
                .expect("preflight verified complete four-byte range");
        }
        Ok(())
    }

    /// Read-only preflight for the exact aligned dwords of a future atomic
    /// batch. No guest bytes are modified; callers must still use the atomic
    /// commit method under the same exclusive ownership boundary.
    pub fn validate_u32_be_batch_writable(
        &self,
        addresses: &[GuestAddress],
    ) -> Result<(), AddressSpaceError> {
        // Duplicates are found by sorting a copy; a tree set made large frame resolves cost
        // millions of node operations.
        let mut sorted: Vec<u32> = Vec::with_capacity(addresses.len());
        for &address in addresses {
            if address.0 & 3 != 0 {
                return Err(AddressSpaceError::AddressRangeOverflow);
            }
            sorted.push(address.0);
        }
        sorted.sort_unstable();
        if sorted.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(AddressSpaceError::AddressRangeOverflow);
        }
        for &address in addresses {
            let region = self.find_region(address)?;
            if !region.permissions.write {
                return Err(AddressSpaceError::PermissionDenied);
            }
            let memory = region
                .memory
                .as_ref()
                .ok_or(AddressSpaceError::PermissionDenied)?;
            memory.read_bytes(address, 4)?;
        }
        Ok(())
    }

    /// Returns the containing mapped region and its current access permissions.
    pub fn query_region(
        &self,
        address: GuestAddress,
    ) -> Result<GuestMemoryRegionInfo, AddressSpaceError> {
        let region = self.find_region(address)?;
        Ok(GuestMemoryRegionInfo {
            base: region.base,
            size: region.size,
            allocation_permissions: region.allocation_permissions,
            permissions: region.permissions,
        })
    }

    /// Changes permissions for the region whose base address matches exactly.
    pub fn protect(
        &mut self,
        base: GuestAddress,
        permissions: MemoryPermissions,
    ) -> Result<(), AddressSpaceError> {
        let region = self
            .regions
            .iter_mut()
            .find(|region| region.base == base)
            .ok_or(AddressSpaceError::RegionNotFound)?;
        region.permissions = permissions;
        Ok(())
    }

    /// Indicates whether a queried virtual region has actual committed backing.
    pub fn is_committed(&self, base: GuestAddress) -> Result<bool, AddressSpaceError> {
        Ok(self.find_region(base)?.memory.is_some())
    }

    /// Removes the region whose base address matches exactly.
    pub fn unmap(&mut self, base: GuestAddress) -> Result<(), AddressSpaceError> {
        let index = self
            .regions
            .iter()
            .position(|region| region.base == base)
            .ok_or(AddressSpaceError::RegionNotFound)?;
        self.regions.remove(index);
        Ok(())
    }

    pub fn read_u8(&self, address: GuestAddress) -> Result<u8, AddressSpaceError> {
        let region = self.find_region(address)?;
        if !region.permissions.read {
            return Err(AddressSpaceError::PermissionDenied);
        }
        Ok(region
            .memory
            .as_ref()
            .ok_or(AddressSpaceError::PermissionDenied)?
            .read_u8(address)?)
    }

    pub fn write_u8(&mut self, address: GuestAddress, value: u8) -> Result<(), AddressSpaceError> {
        let region = self.find_region_mut(address)?;
        if !region.permissions.write {
            return Err(AddressSpaceError::PermissionDenied);
        }
        region
            .memory
            .as_mut()
            .ok_or(AddressSpaceError::PermissionDenied)?
            .write_u8(address, value)?;
        Ok(())
    }

    pub fn read_u16_be(&self, address: GuestAddress) -> Result<u16, AddressSpaceError> {
        let region = self.find_region(address)?;
        if !region.permissions.read {
            return Err(AddressSpaceError::PermissionDenied);
        }
        let bytes = region
            .memory
            .as_ref()
            .ok_or(AddressSpaceError::PermissionDenied)?
            .read_bytes(address, 2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    pub fn write_u16_be(
        &mut self,
        address: GuestAddress,
        value: u16,
    ) -> Result<(), AddressSpaceError> {
        let region = self.find_region_mut(address)?;
        if !region.permissions.write {
            return Err(AddressSpaceError::PermissionDenied);
        }
        region
            .memory
            .as_mut()
            .ok_or(AddressSpaceError::PermissionDenied)?
            .write_bytes(address, &value.to_be_bytes())?;
        Ok(())
    }

    pub fn read_u32_be(&self, address: GuestAddress) -> Result<u32, AddressSpaceError> {
        let region = self.find_region(address)?;
        if !region.permissions.read {
            return Err(AddressSpaceError::PermissionDenied);
        }
        Ok(region
            .memory
            .as_ref()
            .ok_or(AddressSpaceError::PermissionDenied)?
            .read_u32_be(address)?)
    }

    pub fn write_u32_be(
        &mut self,
        address: GuestAddress,
        value: u32,
    ) -> Result<(), AddressSpaceError> {
        let region = self.find_region_mut(address)?;
        if !region.permissions.write {
            return Err(AddressSpaceError::PermissionDenied);
        }
        region
            .memory
            .as_mut()
            .ok_or(AddressSpaceError::PermissionDenied)?
            .write_u32_be(address, value)?;
        Ok(())
    }

    pub fn read_u64_be(&self, address: GuestAddress) -> Result<u64, AddressSpaceError> {
        let region = self.find_region(address)?;
        if !region.permissions.read {
            return Err(AddressSpaceError::PermissionDenied);
        }
        Ok(region
            .memory
            .as_ref()
            .ok_or(AddressSpaceError::PermissionDenied)?
            .read_u64_be(address)?)
    }

    pub fn write_u64_be(
        &mut self,
        address: GuestAddress,
        value: u64,
    ) -> Result<(), AddressSpaceError> {
        let region = self.find_region_mut(address)?;
        if !region.permissions.write {
            return Err(AddressSpaceError::PermissionDenied);
        }
        region
            .memory
            .as_mut()
            .ok_or(AddressSpaceError::PermissionDenied)?
            .write_u64_be(address, value)?;
        Ok(())
    }

    /// Regions are kept sorted by start and never overlap, so the candidate is the last region
    /// starting at or before `address`.
    fn region_index(&self, address: GuestAddress) -> Option<usize> {
        use std::sync::atomic::Ordering::Relaxed;
        let hint = self.last_region.0.load(Relaxed);
        if self.regions.get(hint).is_some_and(|r| r.contains(address)) {
            return Some(hint);
        }
        let value = u64::from(address.0);
        let after = self
            .regions
            .partition_point(|region| region.start() <= value);
        let index = after.checked_sub(1)?;
        let hit = self.regions[index].contains(address).then_some(index)?;
        self.last_region.0.store(hit, Relaxed);
        Some(hit)
    }

    fn find_region(&self, address: GuestAddress) -> Result<&Region, AddressSpaceError> {
        self.region_index(address)
            .map(|index| &self.regions[index])
            .ok_or(AddressSpaceError::UnmappedAddress)
    }

    fn find_region_mut(&mut self, address: GuestAddress) -> Result<&mut Region, AddressSpaceError> {
        let index = self
            .region_index(address)
            .ok_or(AddressSpaceError::UnmappedAddress)?;
        Ok(&mut self.regions[index])
    }
}

impl crate::memory::GuestMemoryAccess for GuestAddressSpace {
    type Error = AddressSpaceError;

    fn read_u8(&self, address: GuestAddress) -> Result<u8, Self::Error> {
        GuestAddressSpace::read_u8(self, address)
    }

    fn write_u8(&mut self, address: GuestAddress, value: u8) -> Result<(), Self::Error> {
        GuestAddressSpace::write_u8(self, address, value)
    }

    fn read_u16_be(&self, address: GuestAddress) -> Result<u16, Self::Error> {
        GuestAddressSpace::read_u16_be(self, address)
    }

    fn write_u16_be(&mut self, address: GuestAddress, value: u16) -> Result<(), Self::Error> {
        GuestAddressSpace::write_u16_be(self, address, value)
    }

    fn read_u32_be(&self, address: GuestAddress) -> Result<u32, Self::Error> {
        GuestAddressSpace::read_u32_be(self, address)
    }

    fn fetch_u32_be(&self, address: GuestAddress) -> Result<u32, Self::Error> {
        let region = self.find_region(address)?;
        if !region.permissions.execute {
            return Err(AddressSpaceError::PermissionDenied);
        }
        Ok(region
            .memory
            .as_ref()
            .ok_or(AddressSpaceError::PermissionDenied)?
            .read_u32_be(address)?)
    }

    fn read_u64_be(&self, address: GuestAddress) -> Result<u64, Self::Error> {
        GuestAddressSpace::read_u64_be(self, address)
    }

    fn write_u64_be(&mut self, address: GuestAddress, value: u64) -> Result<(), Self::Error> {
        GuestAddressSpace::write_u64_be(self, address, value)
    }

    fn write_u32_be(&mut self, address: GuestAddress, value: u32) -> Result<(), Self::Error> {
        GuestAddressSpace::write_u32_be(self, address, value)
    }
}

#[cfg(test)]
mod tests {
    use super::{AddressSpaceError, GuestAddressSpace, GuestMemoryRegionInfo, MemoryPermissions};
    use crate::memory::GuestAddress;

    #[test]
    fn large_virtual_reservation_has_no_backing_until_commit() {
        let mut space = GuestAddressSpace::new();
        let base = space
            .reserve_first_fit(0x1F00_0000, 0x10000, GuestAddress(0x10000), 0x4000_0000)
            .unwrap();
        assert_eq!(space.query_region(base).unwrap().size, 0x1F00_0000);
        assert_eq!(space.is_committed(base), Ok(false));
        assert_eq!(
            space.read_u8(base),
            Err(AddressSpaceError::PermissionDenied)
        );
        assert_eq!(
            space.reserve(base, 0x1000),
            Err(AddressSpaceError::OverlappingRegion)
        );
        space.unmap(base).unwrap();
        space.reserve(GuestAddress(0x50000), 0x2000).unwrap();
        space
            .commit_reserved(GuestAddress(0x50000), 0x2000, MemoryPermissions::READ_WRITE)
            .unwrap();
        assert_eq!(space.is_committed(GuestAddress(0x50000)), Ok(true));
        space
            .write_u32_be(GuestAddress(0x50000), 0x1234_5678)
            .unwrap();
        assert_eq!(space.read_u32_be(GuestAddress(0x50000)), Ok(0x1234_5678));
    }

    #[test]
    fn partial_commits_preserve_sparse_reservation_and_release_all_fragments() {
        let mut space = GuestAddressSpace::new();
        let base = GuestAddress(0x20000);
        space.reserve(base, 0x1F00_0000).unwrap();
        space
            .commit_reserved(base, 0x10000, MemoryPermissions::READ_WRITE)
            .unwrap();
        assert_eq!(space.is_committed(base), Ok(true));
        assert_eq!(space.is_committed(GuestAddress(0x30000)), Ok(false));
        assert_eq!(
            space.read_u8(GuestAddress(0x30000)),
            Err(AddressSpaceError::PermissionDenied)
        );
        space
            .write_u32_be(GuestAddress(0x20000), 0xCAFE_BABE)
            .unwrap();
        space
            .commit_reserved(
                GuestAddress(0x30000),
                0x10000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        assert_eq!(space.read_u32_be(GuestAddress(0x20000)), Ok(0xCAFE_BABE));
        assert_eq!(space.is_committed(GuestAddress(0x30000)), Ok(true));
        assert_eq!(space.is_committed(GuestAddress(0x40000)), Ok(false));
        space.release_reservation(base).unwrap();
        assert_eq!(
            space.query_region(GuestAddress(0x30000)),
            Err(AddressSpaceError::UnmappedAddress)
        );
    }

    #[test]
    fn maps_regions_and_reads_big_endian_words() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x1000), 16, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .write_u32_be(GuestAddress(0x1004), 0x1234_ABCD)
            .unwrap();
        assert_eq!(space.read_u32_be(GuestAddress(0x1004)), Ok(0x1234_ABCD));
    }

    #[test]
    fn query_region_reports_base_size_and_permissions() {
        let mut space = GuestAddressSpace::new();
        space
            .map(
                GuestAddress(0x40000),
                0x3000,
                MemoryPermissions::READ_EXECUTE,
            )
            .unwrap();
        assert_eq!(
            space.query_region(GuestAddress(0x41000)),
            Ok(GuestMemoryRegionInfo {
                base: GuestAddress(0x40000),
                size: 0x3000,
                allocation_permissions: MemoryPermissions::READ_EXECUTE,
                permissions: MemoryPermissions::READ_EXECUTE,
            })
        );
    }

    #[test]
    fn first_fit_allocator_respects_alignment_and_existing_regions() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x10000), 0x3000, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .map(GuestAddress(0x20000), 0x2000, MemoryPermissions::READ_WRITE)
            .unwrap();

        let allocated = space
            .map_first_fit(
                0x5000,
                0x10000,
                GuestAddress(0x10000),
                0x40000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        assert_eq!(allocated, GuestAddress(0x30000));
        assert_eq!(
            space.map_first_fit(
                0x20000,
                0x10000,
                GuestAddress(0x10000),
                0x40000,
                MemoryPermissions::READ_WRITE,
            ),
            Err(AddressSpaceError::AddressRangeOverflow)
        );
    }

    #[test]
    fn rejects_overlapping_regions() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x1000), 0x100, MemoryPermissions::READ_WRITE)
            .unwrap();
        assert_eq!(
            space.map(GuestAddress(0x1080), 0x100, MemoryPermissions::READ_WRITE),
            Err(AddressSpaceError::OverlappingRegion)
        );
    }

    #[test]
    fn execute_permission_is_separate_from_read_permission() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x1800), 4, MemoryPermissions::READ_ONLY)
            .unwrap();
        assert_eq!(
            crate::memory::GuestMemoryAccess::fetch_u32_be(&space, GuestAddress(0x1800)),
            Err(AddressSpaceError::PermissionDenied)
        );
        assert_eq!(space.read_u32_be(GuestAddress(0x1800)), Ok(0));
    }

    #[test]
    fn enforces_write_permissions() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x2000), 16, MemoryPermissions::READ_ONLY)
            .unwrap();
        assert_eq!(
            space.write_u8(GuestAddress(0x2000), 1),
            Err(AddressSpaceError::PermissionDenied)
        );
    }

    #[test]
    fn decommit_splits_committed_pages_and_preserves_surviving_data() {
        let mut space = GuestAddressSpace::new();
        space.reserve(GuestAddress(0x20000), 0x4000).unwrap();
        space
            .commit_reserved(GuestAddress(0x20000), 0x4000, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .write_u32_be(GuestAddress(0x20000), 0xAABB_CCDD)
            .unwrap();
        space
            .write_u32_be(GuestAddress(0x23000), 0x1122_3344)
            .unwrap();
        space
            .decommit_reserved(GuestAddress(0x21000), 0x2000)
            .unwrap();
        assert_eq!(space.read_u32_be(GuestAddress(0x20000)), Ok(0xAABB_CCDD));
        assert_eq!(space.read_u32_be(GuestAddress(0x23000)), Ok(0x1122_3344));
        assert_eq!(
            space.read_u32_be(GuestAddress(0x21000)),
            Err(AddressSpaceError::PermissionDenied)
        );
        assert_eq!(space.reservation_size(GuestAddress(0x20000)), Ok(0x4000));
        space
            .commit_reserved(GuestAddress(0x21000), 0x2000, MemoryPermissions::READ_WRITE)
            .unwrap();
        assert_eq!(space.read_u32_be(GuestAddress(0x21000)), Ok(0));
        space.release_reservation(GuestAddress(0x20000)).unwrap();
        assert_eq!(
            space.read_u32_be(GuestAddress(0x20000)),
            Err(AddressSpaceError::UnmappedAddress)
        );
    }

    #[test]
    fn protect_and_unmap_change_region_access() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x2800), 16, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .protect(GuestAddress(0x2800), MemoryPermissions::READ_ONLY)
            .unwrap();
        assert_eq!(
            space.write_u8(GuestAddress(0x2800), 1),
            Err(AddressSpaceError::PermissionDenied)
        );
        space.unmap(GuestAddress(0x2800)).unwrap();
        assert_eq!(
            space.read_u8(GuestAddress(0x2800)),
            Err(AddressSpaceError::UnmappedAddress)
        );
        assert_eq!(
            space.unmap(GuestAddress(0x2800)),
            Err(AddressSpaceError::RegionNotFound)
        );
    }

    #[test]
    fn rejects_empty_and_wrapping_regions() {
        let mut space = GuestAddressSpace::new();
        assert_eq!(
            space.map(GuestAddress(0x1000), 0, MemoryPermissions::READ_WRITE),
            Err(AddressSpaceError::EmptyRegion)
        );
        assert_eq!(
            space.map(GuestAddress(u32::MAX), 2, MemoryPermissions::READ_WRITE),
            Err(AddressSpaceError::AddressRangeOverflow)
        );
    }

    #[test]
    fn doubleword_access_checks_region_bounds_and_permissions() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x4000), 8, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .write_u64_be(GuestAddress(0x4000), 0x0123_4567_89AB_CDEF)
            .unwrap();
        assert_eq!(
            space.read_u64_be(GuestAddress(0x4000)),
            Ok(0x0123_4567_89AB_CDEF)
        );

        space
            .protect(GuestAddress(0x4000), MemoryPermissions::READ_ONLY)
            .unwrap();
        assert_eq!(
            space.write_u64_be(GuestAddress(0x4000), 0),
            Err(AddressSpaceError::PermissionDenied)
        );
    }

    #[test]
    fn doubleword_access_cannot_cross_adjacent_regions() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x5000), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .map(GuestAddress(0x5004), 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        assert_eq!(
            space.write_u64_be(GuestAddress(0x5000), u64::MAX),
            Err(AddressSpaceError::Memory(
                crate::memory::MemoryError::OutOfBounds
            ))
        );
        assert_eq!(space.read_u32_be(GuestAddress(0x5000)), Ok(0));
    }

    #[test]
    fn adjacent_regions_are_allowed_but_cross_region_word_access_is_rejected() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x3000), 2, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .map(GuestAddress(0x3002), 2, MemoryPermissions::READ_WRITE)
            .unwrap();
        assert_eq!(
            space.read_u32_be(GuestAddress(0x3000)),
            Err(AddressSpaceError::Memory(
                crate::memory::MemoryError::OutOfBounds
            ))
        );
    }
    #[test]
    fn atomic_guest_batch_cross_region_big_endian_and_rollback() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x1000), 8, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .map(GuestAddress(0x2000), 8, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .write_u32_be(GuestAddress(0x1000), 0xdead_beef)
            .unwrap();
        space
            .write_u32_be(GuestAddress(0x2000), 0xabcd_0123)
            .unwrap();
        space
            .write_u32_be_batch_atomic(&[
                (GuestAddress(0x1000), 0x1122_3344),
                (GuestAddress(0x2000), 0x5566_7788),
            ])
            .unwrap();
        assert_eq!(
            space.read_bytes(GuestAddress(0x1000), 4).unwrap(),
            &[0x11, 0x22, 0x33, 0x44]
        );
        assert_eq!(space.read_u32_be(GuestAddress(0x2000)), Ok(0x5566_7788));
        assert_eq!(
            space
                .write_u32_be_batch_atomic(
                    &[(GuestAddress(0x1000), 0), (GuestAddress(0x3000), 0),]
                ),
            Err(AddressSpaceError::UnmappedAddress)
        );
        assert_eq!(space.read_u32_be(GuestAddress(0x1000)), Ok(0x1122_3344));
        assert_eq!(space.read_u32_be(GuestAddress(0x2000)), Ok(0x5566_7788));
    }

    #[test]
    fn atomic_guest_batch_rejects_readonly_decommitted_boundary_and_alias() {
        let mut space = GuestAddressSpace::new();
        space
            .map(GuestAddress(0x1000), 8, MemoryPermissions::READ_WRITE)
            .unwrap();
        space
            .map(GuestAddress(0x2000), 4, MemoryPermissions::READ_ONLY)
            .unwrap();
        space.reserve(GuestAddress(0x3000), 0x1000).unwrap();
        space
            .write_u32_be(GuestAddress(0x1000), 0x1234_5678)
            .unwrap();
        for (address, error) in [
            (GuestAddress(0x2000), AddressSpaceError::PermissionDenied),
            (GuestAddress(0x3000), AddressSpaceError::PermissionDenied),
            (
                GuestAddress(0x1006),
                AddressSpaceError::AddressRangeOverflow,
            ),
        ] {
            assert_eq!(
                space.write_u32_be_batch_atomic(&[
                    (GuestAddress(0x1000), 0xaaaa_aaaa),
                    (address, 0xdead_beef),
                ]),
                Err(error)
            );
            assert_eq!(space.read_u32_be(GuestAddress(0x1000)), Ok(0x1234_5678));
        }
        assert_eq!(
            space
                .write_u32_be_batch_atomic(
                    &[(GuestAddress(0x1000), 1), (GuestAddress(0x1000), 2),]
                ),
            Err(AddressSpaceError::AddressRangeOverflow)
        );
        assert_eq!(
            space
                .write_u32_be_batch_atomic(
                    &[(GuestAddress(0x1000), 1), (GuestAddress(0x1008), 2),]
                ),
            Err(AddressSpaceError::UnmappedAddress)
        );
        assert_eq!(space.read_u32_be(GuestAddress(0x1000)), Ok(0x1234_5678));
    }
}
