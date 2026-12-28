//! Reads the execution info (title, media and disc numbers) from a XEX2 header. The header is
//! never encrypted or compressed, so no key is involved.

use std::io::{Read, Seek};

use super::{ExecutionInfo, array, be32};
use crate::{Error, Result};

const EXECUTION_INFO_KEY: u32 = 0x0004_0006;
const EXECUTION_INFO_SIZE: u64 = 24;
const MAX_HEADERS: u32 = 4096;

/// `base` and `length` locate the executable inside `reader`.
pub fn execution_info<R: Read + Seek>(
    reader: &mut R,
    base: u64,
    length: u64,
) -> Result<ExecutionInfo> {
    if length < 24 || &array::<4, _>(reader, base)? != b"XEX2" {
        return Err(Error::Malformed("default.xex is not a XEX2 file".into()));
    }
    let count = be32(reader, base + 0x14)?;
    if count > MAX_HEADERS || 24 + u64::from(count) * 8 > length {
        return Err(Error::Malformed("XEX header table out of range".into()));
    }
    for index in 0..u64::from(count) {
        let entry = base + 24 + index * 8;
        if be32(reader, entry)? != EXECUTION_INFO_KEY {
            continue;
        }
        let at = u64::from(be32(reader, entry + 4)?);
        if at + EXECUTION_INFO_SIZE > length {
            return Err(Error::Malformed("XEX execution info out of range".into()));
        }
        let info: [u8; 24] = array(reader, base + at)?;
        return Ok(ExecutionInfo {
            media_id: u32::from_be_bytes([info[0], info[1], info[2], info[3]]),
            title_id: u32::from_be_bytes([info[12], info[13], info[14], info[15]]),
            disc_number: info[18],
            disc_count: info[19],
        });
    }
    // Homebrew may leave it out.
    Ok(ExecutionInfo::default())
}
