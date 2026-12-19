//! Read-only reader for STFS packages (`LIVE`, `PIRS` and `CON ` containers), the format of
//! retail XBLA and Games on Demand content. Only parsing and reading: nothing is written, and
//! every offset is bounds-checked against the package so a malformed file is an error, not a
//! panic or an out-of-range read.
//!
//! Layout (Free60 / Canary `stfs_container_device`): a header whose size is stored at 0x340
//! (big endian), a volume descriptor at 0x379, then 4 KiB blocks starting at the header size
//! rounded up to a block. Every 0xAA data blocks are preceded by a hash block (one block in a
//! read-only package, two in a read-write one), and every 0xAA² by a level-1 block, and so on;
//! `data_block_offset` accounts for them. The file table is a chain of blocks of 0x40-byte
//! entries.

use std::collections::HashMap;

const BLOCK_SIZE: u64 = 0x1000;
const ENTRIES_PER_HASH_BLOCK: u64 = 0xAA;
const VOLUME_DESCRIPTOR_OFFSET: usize = 0x379;
const HEADER_SIZE_OFFSET: usize = 0x340;
const ENTRY_SIZE: usize = 0x40;
const MAX_FILE_TABLE_BLOCKS: u32 = 0x4000;
const MAX_CHAIN_BLOCKS: u64 = 0x40_0000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StfsError {
    /// The file is too short to hold the structure being read.
    Truncated,
    /// The magic is not `LIVE`, `PIRS` or `CON `.
    BadMagic,
    /// The volume descriptor is not the 0x24-byte STFS one.
    BadVolumeDescriptor,
    /// A block number or length points outside the package.
    OutOfRange,
    /// A non-contiguous file in a read/write package (its block chain lives in a hash table
    /// that has a primary and a secondary copy; not implemented).
    UnsupportedBlockChain,
    /// A block chain longer than the package could hold, or one that loops.
    BrokenBlockChain,
    NotFound,
}

/// One file or directory of the package.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StfsEntry {
    pub name: String,
    pub directory: bool,
    pub contiguous: bool,
    pub start_block: u32,
    pub length: u32,
    /// Index of the parent directory entry, or `None` for the root.
    pub parent: Option<usize>,
}

/// A parsed package over its bytes (kept in memory by the caller).
pub struct StfsPackage<'a> {
    data: &'a [u8],
    base: u64,
    blocks_per_hash_table: u64,
    read_only: bool,
    entries: Vec<StfsEntry>,
    by_path: HashMap<String, usize>,
}

fn be32(bytes: &[u8], at: usize) -> Result<u32, StfsError> {
    bytes
        .get(at..at + 4)
        .map(|word| u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
        .ok_or(StfsError::Truncated)
}

fn le24(bytes: &[u8]) -> u32 {
    u32::from(bytes[0]) | (u32::from(bytes[1]) << 8) | (u32::from(bytes[2]) << 16)
}

impl<'a> StfsPackage<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, StfsError> {
        let magic = data.get(..4).ok_or(StfsError::Truncated)?;
        if magic != b"LIVE" && magic != b"PIRS" && magic != b"CON " {
            return Err(StfsError::BadMagic);
        }
        let header = data
            .get(VOLUME_DESCRIPTOR_OFFSET..VOLUME_DESCRIPTOR_OFFSET + 0x24)
            .ok_or(StfsError::Truncated)?;
        if header[0] != 0x24 {
            return Err(StfsError::BadVolumeDescriptor);
        }
        let read_only = header[2] & 1 != 0;
        let file_table_blocks = u32::from(u16::from_le_bytes([header[3], header[4]]));
        let file_table_first = le24(&header[5..8]);
        if file_table_blocks == 0 || file_table_blocks > MAX_FILE_TABLE_BLOCKS {
            return Err(StfsError::BadVolumeDescriptor);
        }
        let header_size = u64::from(be32(data, HEADER_SIZE_OFFSET)?);
        let base = (header_size + BLOCK_SIZE - 1) & !(BLOCK_SIZE - 1);
        let mut package = Self {
            data,
            base: base.max(BLOCK_SIZE),
            blocks_per_hash_table: if read_only { 1 } else { 2 },
            read_only,
            entries: Vec::new(),
            by_path: HashMap::new(),
        };
        package.read_file_table(file_table_first, file_table_blocks)?;
        package.index_paths();
        Ok(package)
    }

    /// Byte offset of data block `block`, skipping the hash blocks interleaved with the data.
    fn data_block_offset(&self, block: u32) -> u64 {
        let block = u64::from(block);
        let mut true_block = block;
        let mut level = ENTRIES_PER_HASH_BLOCK;
        for _ in 0..3 {
            true_block += ((block + level) / level) * self.blocks_per_hash_table;
            if block < level {
                break;
            }
            level *= ENTRIES_PER_HASH_BLOCK;
        }
        self.base + (true_block << 12)
    }

    fn block(&self, block: u32) -> Result<&'a [u8], StfsError> {
        let offset = self.data_block_offset(block);
        let end = offset + BLOCK_SIZE;
        if end > self.data.len() as u64 {
            return Err(StfsError::OutOfRange);
        }
        Ok(&self.data[offset as usize..end as usize])
    }

    /// The block that follows `block` in a non-contiguous chain: the level-0 hash entry of
    /// `block` (0x18 bytes: a 20-byte hash, a status byte and a 24-bit big-endian next block).
    fn next_block(&self, block: u32) -> Result<u32, StfsError> {
        if !self.read_only {
            return Err(StfsError::UnsupportedBlockChain);
        }
        let group = u64::from(block) / ENTRIES_PER_HASH_BLOCK;
        let first_in_group = (group * ENTRIES_PER_HASH_BLOCK) as u32;
        // The hash block sits right before the first data block of its group.
        let hash_offset = self.data_block_offset(first_in_group) - BLOCK_SIZE;
        let within = u64::from(block) % ENTRIES_PER_HASH_BLOCK;
        let at = hash_offset + within * 0x18 + 0x15;
        let bytes = self
            .data
            .get(at as usize..at as usize + 3)
            .ok_or(StfsError::OutOfRange)?;
        Ok((u32::from(bytes[0]) << 16) | (u32::from(bytes[1]) << 8) | u32::from(bytes[2]))
    }

    fn read_file_table(&mut self, first: u32, blocks: u32) -> Result<(), StfsError> {
        // The file table is itself a (usually contiguous) run of blocks.
        for index in 0..blocks {
            let block = self.block(first + index)?;
            for slot in 0..(BLOCK_SIZE as usize / ENTRY_SIZE) {
                let entry = &block[slot * ENTRY_SIZE..(slot + 1) * ENTRY_SIZE];
                if entry[0] == 0 {
                    return Ok(());
                }
                let flags = entry[0x28];
                let name_length = usize::from(flags & 0x3F);
                let name = String::from_utf8_lossy(&entry[..name_length]).into_owned();
                let parent = u16::from_be_bytes([entry[0x32], entry[0x33]]);
                self.entries.push(StfsEntry {
                    name,
                    directory: flags & 0x80 != 0,
                    contiguous: flags & 0x40 != 0,
                    start_block: le24(&entry[0x2F..0x32]),
                    length: be32(entry, 0x34)?,
                    // 0xFFFF is the root.
                    parent: (parent != 0xFFFF).then_some(usize::from(parent)),
                });
            }
        }
        Ok(())
    }

    fn index_paths(&mut self) {
        for index in 0..self.entries.len() {
            if self.entries[index].directory {
                continue;
            }
            let mut parts = vec![self.entries[index].name.to_ascii_lowercase()];
            let mut parent = self.entries[index].parent;
            let mut depth = 0;
            while let Some(directory) = parent {
                depth += 1;
                if depth > 64 || directory >= self.entries.len() {
                    parts.clear();
                    break;
                }
                parts.push(self.entries[directory].name.to_ascii_lowercase());
                parent = self.entries[directory].parent;
            }
            if parts.is_empty() {
                continue;
            }
            parts.reverse();
            self.by_path.insert(parts.join("\\"), index);
        }
    }

    pub fn entries(&self) -> &[StfsEntry] {
        &self.entries
    }

    /// Backslash-separated path (relative to the package root, lower case) of an entry.
    pub fn path_of(&self, index: usize) -> Option<String> {
        self.by_path
            .iter()
            .find(|(_, entry)| **entry == index)
            .map(|(path, _)| path.clone())
    }

    /// Every file as `(lower-case relative path, entry index)`, sorted by path.
    pub fn files(&self) -> Vec<(String, usize)> {
        let mut files: Vec<_> = self
            .by_path
            .iter()
            .map(|(path, index)| (path.clone(), *index))
            .collect();
        files.sort();
        files
    }

    /// Contents of the file at `path` (case-insensitive, `\` or `/` separated).
    pub fn read_file(&self, path: &str) -> Result<Vec<u8>, StfsError> {
        let key = path.replace('/', "\\").to_ascii_lowercase();
        let index = *self.by_path.get(&key).ok_or(StfsError::NotFound)?;
        self.read_entry(index)
    }

    pub fn read_entry(&self, index: usize) -> Result<Vec<u8>, StfsError> {
        let entry = self.entries.get(index).ok_or(StfsError::NotFound)?;
        if entry.directory {
            return Err(StfsError::NotFound);
        }
        let length = u64::from(entry.length);
        // A file cannot be longer than the package that contains it.
        if length > self.data.len() as u64 {
            return Err(StfsError::OutOfRange);
        }
        let blocks = length.div_ceil(BLOCK_SIZE);
        let mut out = Vec::with_capacity(length as usize);
        let mut block = entry.start_block;
        for index in 0..blocks {
            if index > MAX_CHAIN_BLOCKS {
                return Err(StfsError::BrokenBlockChain);
            }
            let bytes = self.block(block)?;
            let wanted = (length - out.len() as u64).min(BLOCK_SIZE) as usize;
            out.extend_from_slice(&bytes[..wanted]);
            if index + 1 < blocks {
                block = if entry.contiguous {
                    block + 1
                } else {
                    let next = self.next_block(block)?;
                    if next == 0xFF_FFFF || next == block {
                        return Err(StfsError::BrokenBlockChain);
                    }
                    next
                };
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a read-only package: header (0xB000 bytes), then hash block + data blocks.
    struct Builder {
        bytes: Vec<u8>,
    }

    const BASE: usize = 0xB000;

    impl Builder {
        fn new(blocks: usize) -> Self {
            let mut bytes = vec![0_u8; BASE + (blocks + blocks / 0xAA + 2) * 0x1000];
            bytes[..4].copy_from_slice(b"LIVE");
            bytes[HEADER_SIZE_OFFSET..HEADER_SIZE_OFFSET + 4]
                .copy_from_slice(&0xB000_u32.to_be_bytes());
            let vd = VOLUME_DESCRIPTOR_OFFSET;
            bytes[vd] = 0x24;
            bytes[vd + 2] = 1; // read-only
            bytes[vd + 3..vd + 5].copy_from_slice(&1_u16.to_le_bytes());
            bytes[vd + 5..vd + 8].copy_from_slice(&[0, 0, 0]); // file table at block 0
            Self { bytes }
        }

        fn offset(block: u64) -> usize {
            // Read-only: one hash block before every 0xAA data blocks.
            let mut true_block = block;
            let mut level = 0xAA;
            for _ in 0..3 {
                true_block += (block + level) / level;
                if block < level {
                    break;
                }
                level *= 0xAA;
            }
            BASE + (true_block as usize) * 0x1000
        }

        fn entry(&mut self, slot: usize, name: &str, flags: u8, start: u32, parent: u16, len: u32) {
            let at = Self::offset(0) + slot * 0x40;
            let entry = &mut self.bytes[at..at + 0x40];
            entry[..name.len()].copy_from_slice(name.as_bytes());
            entry[0x28] = flags | name.len() as u8;
            entry[0x2F..0x32].copy_from_slice(&start.to_le_bytes()[..3]);
            entry[0x32..0x34].copy_from_slice(&parent.to_be_bytes());
            entry[0x34..0x38].copy_from_slice(&len.to_be_bytes());
        }

        fn fill(&mut self, block: u64, value: u8) {
            let at = Self::offset(block);
            self.bytes[at..at + 0x1000].fill(value);
        }

        fn link(&mut self, block: u64, next: u32) {
            let group = block / 0xAA;
            let hash = Self::offset(group * 0xAA) - 0x1000;
            let at = hash + (block % 0xAA) as usize * 0x18 + 0x15;
            self.bytes[at..at + 3].copy_from_slice(&next.to_be_bytes()[1..]);
        }
    }

    #[test]
    fn reads_contiguous_and_chained_files_across_a_hash_block() {
        let mut package = Builder::new(0x200);
        package.entry(0, "media", 0x80, 0, 0xFFFF, 0);
        package.entry(1, "Default.XEX", 0x40, 1, 0, 0x2800);
        // A chained file: blocks 0xA9 -> 0xAB -> 0xAA... crossing the first hash block.
        package.entry(2, "chain.bin", 0, 0xA9, 0xFFFF, 0x2400);
        package.fill(1, 0x11);
        package.fill(2, 0x22);
        package.fill(3, 0x33);
        package.fill(0xA9, 0xA1);
        package.fill(0xAB, 0xB2);
        package.fill(0xAA, 0xC3);
        package.link(0xA9, 0xAB);
        package.link(0xAB, 0xAA);
        let parsed = StfsPackage::parse(&package.bytes).unwrap();
        assert_eq!(parsed.entries().len(), 3);
        let xex = parsed.read_file("MEDIA/default.xex").unwrap();
        assert_eq!(xex.len(), 0x2800);
        assert!(xex[..0x1000].iter().all(|byte| *byte == 0x11));
        assert!(xex[0x1000..0x2000].iter().all(|byte| *byte == 0x22));
        assert!(xex[0x2000..].iter().all(|byte| *byte == 0x33));
        let chained = parsed.read_file("chain.bin").unwrap();
        assert_eq!(chained.len(), 0x2400);
        assert!(chained[..0x1000].iter().all(|byte| *byte == 0xA1));
        assert!(chained[0x1000..0x2000].iter().all(|byte| *byte == 0xB2));
        assert!(chained[0x2000..].iter().all(|byte| *byte == 0xC3));
        assert_eq!(parsed.files().len(), 2);
    }

    #[test]
    fn malformed_packages_are_errors_not_panics() {
        assert_eq!(StfsPackage::parse(b"LI").err(), Some(StfsError::Truncated));
        let mut bytes = vec![0_u8; 0x2000];
        assert_eq!(StfsPackage::parse(&bytes).err(), Some(StfsError::BadMagic));
        bytes[..4].copy_from_slice(b"LIVE");
        assert_eq!(
            StfsPackage::parse(&bytes).err(),
            Some(StfsError::BadVolumeDescriptor)
        );
        // A file longer than the package, and a chain that loops.
        let mut package = Builder::new(4);
        package.entry(0, "big.bin", 0x40, 1, 0xFFFF, 0x7FFF_FFFF);
        package.entry(1, "loop.bin", 0, 1, 0xFFFF, 0x3000);
        package.link(1, 1);
        let parsed = StfsPackage::parse(&package.bytes).unwrap();
        assert_eq!(parsed.read_file("big.bin"), Err(StfsError::OutOfRange));
        assert_eq!(
            parsed.read_file("loop.bin"),
            Err(StfsError::BrokenBlockChain)
        );
        assert_eq!(parsed.read_file("missing"), Err(StfsError::NotFound));
    }
}
