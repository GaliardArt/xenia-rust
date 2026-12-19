//! Read-only reader for Xbox / Xbox 360 disc images (XISO / GDFX). The image is never loaded
//! whole: only the volume descriptor, the directory tree and the file ranges asked for are read,
//! through `Read + Seek`. Every directory entry is bounds-checked against the image length so a
//! malformed image is an error, not a panic or a huge allocation.

use std::io::{Read, Seek, SeekFrom};

const SECTOR: u64 = 2048;
const DESCRIPTOR_SECTOR: u64 = 32;
const MAGIC: &[u8; 20] = b"MICROSOFT*XBOX*MEDIA";
/// Where the game partition starts inside the image: none, XGD1, XGD2, XGD3.
const PARTITION_OFFSETS: [u64; 4] = [0, 0x0FB2_0000, 0x0FD9_0000, 0x0208_0000];
const MAX_ENTRIES: usize = 200_000;
const MAX_DEPTH: usize = 64;

#[derive(Debug, Eq, PartialEq)]
pub enum XisoError {
    Io,
    /// No `MICROSOFT*XBOX*MEDIA` descriptor at any known partition offset.
    NotAnXiso,
    /// A directory or file range lies outside the image, or the tree loops or is too large.
    Malformed,
    NotFound,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct XisoEntry {
    /// Backslash-separated path from the root, original case.
    pub path: String,
    pub directory: bool,
    /// Absolute byte offset of the data in the image.
    pub offset: u64,
    pub length: u64,
}

pub struct Xiso<R: Read + Seek> {
    reader: R,
    entries: Vec<XisoEntry>,
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

impl<R: Read + Seek> Xiso<R> {
    pub fn open(mut reader: R) -> Result<Self, XisoError> {
        let length = reader.seek(SeekFrom::End(0)).map_err(|_| XisoError::Io)?;
        let mut found = None;
        for partition in PARTITION_OFFSETS {
            let at = partition + DESCRIPTOR_SECTOR * SECTOR;
            if at + SECTOR > length {
                continue;
            }
            let mut sector = [0_u8; SECTOR as usize];
            reader
                .seek(SeekFrom::Start(at))
                .and_then(|_| reader.read_exact(&mut sector))
                .map_err(|_| XisoError::Io)?;
            if &sector[..20] == MAGIC {
                found = Some((partition, le32(&sector, 0x14), le32(&sector, 0x18)));
                break;
            }
        }
        let (partition, root_sector, root_size) = found.ok_or(XisoError::NotAnXiso)?;
        let mut image = Self {
            reader,
            entries: Vec::new(),
        };
        let root = partition + u64::from(root_sector) * SECTOR;
        image.walk(partition, root, u64::from(root_size), "", 0, length)?;
        Ok(image)
    }

    fn walk(
        &mut self,
        partition: u64,
        directory: u64,
        size: u64,
        prefix: &str,
        depth: usize,
        image_length: u64,
    ) -> Result<(), XisoError> {
        if depth > MAX_DEPTH
            || size > 64 * 1024 * 1024
            || directory
                .checked_add(size)
                .is_none_or(|end| end > image_length)
        {
            return Err(XisoError::Malformed);
        }
        let mut table = vec![0_u8; size as usize];
        self.reader
            .seek(SeekFrom::Start(directory))
            .and_then(|_| self.reader.read_exact(&mut table))
            .map_err(|_| XisoError::Io)?;
        if table.len() < 14 {
            return Ok(());
        }
        // The entries form a binary tree stored as 4-byte-aligned records; visiting every
        // reachable record once (tracked by offset) is enough and cannot loop.
        let mut pending = vec![0_usize];
        let mut seen = std::collections::BTreeSet::new();
        let mut subdirectories = Vec::new();
        while let Some(at) = pending.pop() {
            if !seen.insert(at) {
                continue;
            }
            if self.entries.len() >= MAX_ENTRIES || at + 14 > table.len() {
                return Err(XisoError::Malformed);
            }
            let left = usize::from(u16::from_le_bytes([table[at], table[at + 1]])) * 4;
            let right = usize::from(u16::from_le_bytes([table[at + 2], table[at + 3]])) * 4;
            if at == 0 && le32(&table, 4) == u32::MAX && left == 0xFFFF * 4 {
                // An empty directory is filled with 0xFF.
                return Ok(());
            }
            let start = u64::from(le32(&table, at + 4));
            let length = u64::from(le32(&table, at + 8));
            let attributes = table[at + 12];
            let name_length = usize::from(table[at + 13]);
            let name = table
                .get(at + 14..at + 14 + name_length)
                .ok_or(XisoError::Malformed)?;
            let name = String::from_utf8_lossy(name).into_owned();
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}\\{name}")
            };
            let directory_entry = attributes & 0x10 != 0;
            let offset = partition + start * SECTOR;
            if !directory_entry && (length > 0 && offset.saturating_add(length) > image_length) {
                return Err(XisoError::Malformed);
            }
            if directory_entry {
                subdirectories.push((path.clone(), offset, length));
            }
            self.entries.push(XisoEntry {
                path,
                directory: directory_entry,
                offset,
                length,
            });
            for next in [left, right] {
                if next != 0xFFFF * 4 && next != 0 {
                    pending.push(next);
                }
            }
        }
        for (path, offset, length) in subdirectories {
            self.walk(partition, offset, length, &path, depth + 1, image_length)?;
        }
        Ok(())
    }

    pub fn entries(&self) -> &[XisoEntry] {
        &self.entries
    }

    /// Every file (not directory), sorted by path.
    pub fn files(&self) -> Vec<&XisoEntry> {
        let mut files: Vec<_> = self.entries.iter().filter(|e| !e.directory).collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files
    }

    pub fn read_range(&mut self, offset: u64, length: u64) -> Result<Vec<u8>, XisoError> {
        let mut bytes = vec![0_u8; usize::try_from(length).map_err(|_| XisoError::Malformed)?];
        self.reader
            .seek(SeekFrom::Start(offset))
            .and_then(|_| self.reader.read_exact(&mut bytes))
            .map_err(|_| XisoError::Io)?;
        Ok(bytes)
    }

    /// Contents of the file at `path` (case-insensitive, `\` or `/` separated).
    pub fn read_file(&mut self, path: &str) -> Result<Vec<u8>, XisoError> {
        let key = path.replace('/', "\\").to_ascii_lowercase();
        let entry = self
            .entries
            .iter()
            .find(|e| !e.directory && e.path.to_ascii_lowercase() == key)
            .cloned()
            .ok_or(XisoError::NotFound)?;
        self.read_range(entry.offset, entry.length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn record(left: u16, right: u16, sector: u32, length: u32, attr: u8, name: &str) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&left.to_le_bytes());
        out.extend_from_slice(&right.to_le_bytes());
        out.extend_from_slice(&sector.to_le_bytes());
        out.extend_from_slice(&length.to_le_bytes());
        out.push(attr);
        out.push(name.len() as u8);
        out.extend_from_slice(name.as_bytes());
        while out.len() % 4 != 0 {
            out.push(0xFF);
        }
        out
    }

    fn image() -> Vec<u8> {
        let mut bytes = vec![0_u8; 40 * 2048];
        let descriptor = 32 * 2048;
        bytes[descriptor..descriptor + 20].copy_from_slice(MAGIC);
        bytes[descriptor + 0x14..descriptor + 0x18].copy_from_slice(&34_u32.to_le_bytes());
        bytes[descriptor + 0x18..descriptor + 0x1C].copy_from_slice(&2048_u32.to_le_bytes());
        // Root (sector 34): "default.xex" with "media" as its right child.
        let first = record(0xFFFF, 0, 36, 5, 0x20, "default.xex");
        let right = (first.len() / 4) as u16;
        let mut root = record(0xFFFF, right, 36, 5, 0x20, "default.xex");
        root.extend(record(0xFFFF, 0xFFFF, 35, 2048, 0x10, "media"));
        bytes[34 * 2048..34 * 2048 + root.len()].copy_from_slice(&root);
        // media (sector 35): one file "a.bin" at sector 37.
        let media = record(0xFFFF, 0xFFFF, 37, 3, 0x20, "a.bin");
        bytes[35 * 2048..35 * 2048 + media.len()].copy_from_slice(&media);
        bytes[36 * 2048..36 * 2048 + 5].copy_from_slice(b"HELLO");
        bytes[37 * 2048..37 * 2048 + 3].copy_from_slice(b"abc");
        bytes
    }

    #[test]
    fn lists_and_reads_files_through_the_directory_tree() {
        let mut xiso = Xiso::open(Cursor::new(image())).unwrap();
        let paths: Vec<_> = xiso.files().iter().map(|e| e.path.clone()).collect();
        assert_eq!(paths, ["default.xex", "media\\a.bin"]);
        assert_eq!(xiso.read_file("DEFAULT.XEX").unwrap(), b"HELLO");
        assert_eq!(xiso.read_file("media/a.bin").unwrap(), b"abc");
        assert_eq!(xiso.read_file("nope"), Err(XisoError::NotFound));
    }

    #[test]
    fn malformed_images_are_errors_not_panics() {
        assert_eq!(
            Xiso::open(Cursor::new(vec![0_u8; 100])).err(),
            Some(XisoError::NotAnXiso)
        );
        let mut bytes = image();
        // A file that runs past the end of the image.
        let at = 34 * 2048 + 8;
        bytes[at..at + 4].copy_from_slice(&0x7FFF_FFFF_u32.to_le_bytes());
        assert_eq!(
            Xiso::open(Cursor::new(bytes)).err(),
            Some(XisoError::Malformed)
        );
        // A root directory larger than the image.
        let mut bytes = image();
        let at = 32 * 2048 + 0x18;
        bytes[at..at + 4].copy_from_slice(&0x0100_0000_u32.to_le_bytes());
        assert_eq!(
            Xiso::open(Cursor::new(bytes)).err(),
            Some(XisoError::Malformed)
        );
    }
}
