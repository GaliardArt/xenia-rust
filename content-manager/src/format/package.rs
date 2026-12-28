//! Metadata of `LIVE`, `PIRS` and `CON ` packages. Offsets follow the Xbox 360 content header
//! (Free60 "STFS"; Canary `xcontent_container_header`).

use std::fs;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use super::{ContentKind, ExecutionInfo, Format, Identity, array, be32, bytes_at};
use crate::{Error, Result};

const HEADER_END: u64 = 0x971A;
const HEADER_SIZE: u64 = 0x340;
const CONTENT_TYPE: u64 = 0x344;
const MEDIA_ID: u64 = 0x354;
const TITLE_ID: u64 = 0x360;
const DISC_NUMBER: u64 = 0x366;
const VOLUME_DESCRIPTOR: u64 = 0x379;
const DATA_FILE_COUNT: u64 = 0x39D;
const VOLUME_TYPE: u64 = 0x3A9;
const DISPLAY_NAME: u64 = 0x411;
const TITLE_NAME: u64 = 0x1691;
const THUMBNAIL_SIZE: u64 = 0x1712;
const THUMBNAIL: u64 = 0x171A;
const MAX_THUMBNAIL: u32 = 0x4000;
const MAX_DATA_FILES: u32 = 10_000;

fn malformed(what: impl std::fmt::Display) -> Error {
    Error::Malformed(format!("package: {what}"))
}

/// Folder that holds the data files of a Games on Demand header.
pub fn data_directory(header: &Path) -> PathBuf {
    let mut name = header.file_name().unwrap_or_default().to_owned();
    name.push(".data");
    header.with_file_name(name)
}

pub fn identify<R: Read + Seek>(reader: &mut R, path: &Path, size: u64) -> Result<Identity> {
    if size < HEADER_END {
        return Err(malformed("truncated header"));
    }
    let descriptor_size = array::<1, _>(reader, VOLUME_DESCRIPTOR)?[0];
    if descriptor_size != 0x24 {
        return Err(malformed("invalid volume descriptor"));
    }
    let mut files = vec![path.to_owned()];
    let mut total = size;
    let format = match be32(reader, VOLUME_TYPE)? {
        0 => {
            let header = u64::from(be32(reader, HEADER_SIZE)?);
            if header.next_multiple_of(0x1000) >= size {
                return Err(malformed("the file has no data blocks"));
            }
            Format::Stfs
        }
        1 => {
            let count = be32(reader, DATA_FILE_COUNT)?;
            total += data_files(path, count, &mut files)?;
            Format::God
        }
        other => return Err(malformed(format!("unknown volume type {other}"))),
    };
    let disc: [u8; 2] = array(reader, DISC_NUMBER)?;
    Ok(Identity {
        format,
        kind: kind(be32(reader, CONTENT_TYPE)?),
        title: [DISPLAY_NAME, TITLE_NAME]
            .into_iter()
            .find_map(|at| text(reader, at).transpose())
            .transpose()?,
        execution: ExecutionInfo {
            media_id: be32(reader, MEDIA_ID)?,
            title_id: be32(reader, TITLE_ID)?,
            disc_number: disc[0],
            disc_count: disc[1],
        },
        icon: icon(reader)?,
        files,
        size: total,
    })
}

fn kind(content_type: u32) -> ContentKind {
    match content_type {
        // Installed disc, Games on Demand, arcade, community game.
        0x4000 | 0x7000 | 0xD_0000 | 0x200_0000 => ContentKind::Game,
        0x8_0000 => ContentKind::Demo,
        0x2 => ContentKind::Dlc,
        0xB_0000 => ContentKind::TitleUpdate,
        0x1 => ContentKind::SaveGame,
        _ => ContentKind::Other,
    }
}

fn data_files(header: &Path, count: u32, files: &mut Vec<PathBuf>) -> Result<u64> {
    if count == 0 || count > MAX_DATA_FILES {
        return Err(malformed(format!("invalid data file count {count}")));
    }
    let directory = data_directory(header);
    let mut total = 0;
    let mut full_size = None;
    for index in 0..count {
        let path = directory.join(format!("Data{index:04}"));
        let metadata = fs::metadata(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                malformed(format!("missing data file {}", path.display()))
            }
            _ => Error::io(&path, e),
        })?;
        // Every data file but the last one has the same size.
        let size = metadata.len();
        let expected = *full_size.get_or_insert(size);
        let last = index + 1 == count;
        if !metadata.is_file() || size == 0 || size > expected || (!last && size != expected) {
            return Err(malformed(format!(
                "incomplete data file {}",
                path.display()
            )));
        }
        total += size;
        files.push(path);
    }
    Ok(total)
}

/// First localized string (UTF-16BE, 128 bytes) at `at`.
fn text<R: Read + Seek>(reader: &mut R, at: u64) -> Result<Option<String>> {
    let bytes: [u8; 128] = array(reader, at)?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_be_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    let text = String::from_utf16_lossy(&units);
    let text = text.trim();
    Ok((!text.is_empty()).then(|| text.to_owned()))
}

fn icon<R: Read + Seek>(reader: &mut R) -> Result<Option<Vec<u8>>> {
    let size = be32(reader, THUMBNAIL_SIZE)?;
    if size == 0 || size > MAX_THUMBNAIL {
        return Ok(None);
    }
    let mut bytes = vec![0; size as usize];
    bytes_at(reader, THUMBNAIL, &mut bytes)?;
    Ok(bytes.starts_with(b"\x89PNG\r\n\x1a\n").then_some(bytes))
}
