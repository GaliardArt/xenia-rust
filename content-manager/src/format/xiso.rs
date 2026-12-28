//! Directory reader for XISO / GDFX disc images. It accepts the same images as the Core's
//! `xenia-core::xiso` (same partition offsets and limits), so what is imported can be opened.

use std::collections::BTreeSet;
use std::io::{Read, Seek};

use super::{array, bytes_at};
use crate::{Error, Result};

const SECTOR: u64 = 2048;
const MAGIC: &[u8] = b"MICROSOFT*XBOX*MEDIA";
/// Start of the game partition: none, XGD1, XGD2, XGD3.
const PARTITIONS: [u64; 4] = [0, 0x0FB2_0000, 0x0FD9_0000, 0x0208_0000];
const MAX_ENTRIES: usize = 200_000;
const MAX_DEPTH: usize = 64;
const MAX_TABLE: u64 = 64 * 1024 * 1024;

pub struct Xiso {
    /// Root files: name, absolute offset, length.
    root: Vec<(String, u64, u64)>,
}

struct Directory {
    offset: u64,
    size: u64,
    depth: usize,
}

fn malformed(what: &str) -> Error {
    Error::Malformed(format!("disc image: {what}"))
}

impl Xiso {
    /// Walks the whole tree, so a truncated image is refused here and not in the middle of a game.
    pub fn open<R: Read + Seek>(reader: &mut R, length: u64) -> Result<Self> {
        let mut found = None;
        for partition in PARTITIONS {
            let at = partition + 32 * SECTOR;
            if at + SECTOR > length {
                continue;
            }
            let head: [u8; 0x1C] = array(reader, at)?;
            if &head[..20] == MAGIC {
                found = Some((partition, le32(&head, 0x14), le32(&head, 0x18)));
                break;
            }
        }
        let (partition, sector, size) = found
            .ok_or_else(|| Error::UnknownFormat("not an ISO, a package or a XEX2 file".into()))?;

        let mut root = Vec::new();
        let mut entries = 0;
        let mut visited = BTreeSet::new();
        let mut directories = vec![Directory {
            offset: partition + u64::from(sector) * SECTOR,
            size: size.into(),
            depth: 0,
        }];
        while let Some(directory) = directories.pop() {
            if directory.depth > MAX_DEPTH
                || directory.size > MAX_TABLE
                || directory.offset + directory.size > length
            {
                return Err(malformed("directory out of range"));
            }
            if directory.size < 14 {
                continue;
            }
            if !visited.insert(directory.offset) {
                return Err(malformed("directory loop"));
            }
            let mut table = vec![0; directory.size as usize];
            bytes_at(reader, directory.offset, &mut table)?;
            // Entries are the nodes of a binary tree, linked by offsets in 4-byte units.
            let mut pending = vec![0_usize];
            let mut seen = BTreeSet::new();
            while let Some(at) = pending.pop() {
                if !seen.insert(at) {
                    continue;
                }
                entries += 1;
                if entries > MAX_ENTRIES || at + 14 > table.len() {
                    return Err(malformed("invalid directory entry"));
                }
                let links = [le16(&table, at), le16(&table, at + 2)];
                if at == 0 && links[0] == 0xFFFF && le32(&table, 4) == u32::MAX {
                    break; // An empty directory is filled with 0xFF.
                }
                let offset = partition + u64::from(le32(&table, at + 4)) * SECTOR;
                let size = u64::from(le32(&table, at + 8));
                let name = table
                    .get(at + 14..at + 14 + usize::from(table[at + 13]))
                    .ok_or_else(|| malformed("invalid file name"))?;
                if table[at + 12] & 0x10 != 0 {
                    directories.push(Directory {
                        offset,
                        size,
                        depth: directory.depth + 1,
                    });
                } else if size > 0 && offset + size > length {
                    return Err(malformed(
                        "a file extends past the end; the image is incomplete",
                    ));
                } else if directory.depth == 0 {
                    root.push((String::from_utf8_lossy(name).into_owned(), offset, size));
                }
                pending.extend(
                    links
                        .into_iter()
                        .filter(|link| !matches!(link, 0 | 0xFFFF))
                        .map(|link| usize::from(link) * 4),
                );
            }
        }
        Ok(Self { root })
    }

    pub fn find_root_file(&self, name: &str) -> Option<(u64, u64)> {
        self.root
            .iter()
            .find(|(entry, ..)| entry.eq_ignore_ascii_case(name))
            .map(|(_, offset, length)| (*offset, *length))
    }
}

fn le16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}
