//! XEX2 import-library metadata parser.
//!
//! The optional header contains a bounded string table followed by variable-sized
//! library records. Import record entries are guest virtual addresses; their
//! pointed-to descriptors are intentionally resolved only after image mapping.

use core::fmt;

use crate::xex::XexHeader;

pub const XEX_HEADER_IMPORT_LIBRARIES: u32 = 0x0001_03FF;
const IMPORT_HEADER_SIZE: usize = 12;
const IMPORT_LIBRARY_FIXED_SIZE: usize = 0x28;
const MAX_IMPORT_LIBRARIES: usize = 256;
const MAX_IMPORT_RECORDS_PER_LIBRARY: usize = 16_384;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct XexImportLibrary {
    pub name: String,
    pub digest: [u8; 20],
    pub import_id: u32,
    pub version: u32,
    pub minimum_version: u32,
    /// Guest virtual addresses of import descriptors, in XEX record order.
    pub records: Vec<u32>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct XexImportTable {
    pub libraries: Vec<XexImportLibrary>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XexImportError {
    HeaderOutOfBounds,
    InvalidTotalSize,
    InvalidStringTable,
    InvalidLibraryCount,
    InvalidLibraryRecord,
    InvalidLibraryName,
    InvalidImportCount,
    InvalidImportAddress,
}

impl fmt::Display for XexImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid XEX import table: {self:?}")
    }
}

impl std::error::Error for XexImportError {}

/// Parses the XEX2 ImportLibraries optional header.
///
/// The optional-header value is a file offset, not an inline integer. A missing
/// optional header is valid and returns `Ok(None)`; malformed present data is
/// rejected rather than silently truncating the dependency list.
pub fn parse_xex_import_table(
    file: &[u8],
    header: &XexHeader,
) -> Result<Option<XexImportTable>, XexImportError> {
    let Some(offset) = header.optional_header_value(XEX_HEADER_IMPORT_LIBRARIES) else {
        return Ok(None);
    };
    let start = offset as usize;
    let fixed_end = start
        .checked_add(IMPORT_HEADER_SIZE)
        .ok_or(XexImportError::HeaderOutOfBounds)?;
    let fixed = file
        .get(start..fixed_end)
        .ok_or(XexImportError::HeaderOutOfBounds)?;
    let total_size = read_u32_be(fixed, 0) as usize;
    let string_table_size = read_u32_be(fixed, 4) as usize;
    let string_count = read_u32_be(fixed, 8) as usize;
    if total_size < IMPORT_HEADER_SIZE
        || start
            .checked_add(total_size)
            .is_none_or(|end| end > file.len())
    {
        return Err(XexImportError::InvalidTotalSize);
    }
    if string_count > MAX_IMPORT_LIBRARIES {
        return Err(XexImportError::InvalidLibraryCount);
    }
    let string_start = fixed_end;
    let string_end = string_start
        .checked_add(string_table_size)
        .ok_or(XexImportError::InvalidStringTable)?;
    let total_end = start + total_size;
    if string_end > total_end {
        return Err(XexImportError::InvalidStringTable);
    }
    let string_data = file
        .get(string_start..string_end)
        .ok_or(XexImportError::InvalidStringTable)?;
    let mut names = Vec::with_capacity(string_count);
    let mut cursor = 0usize;
    for _ in 0..string_count {
        if cursor >= string_data.len() {
            return Err(XexImportError::InvalidStringTable);
        }
        let relative_end = string_data[cursor..]
            .iter()
            .position(|byte| *byte == 0)
            .map(|length| cursor + length)
            .ok_or(XexImportError::InvalidLibraryName)?;
        if relative_end == cursor {
            return Err(XexImportError::InvalidLibraryName);
        }
        let name = core::str::from_utf8(&string_data[cursor..relative_end])
            .map_err(|_| XexImportError::InvalidLibraryName)?
            .to_owned();
        names.push(name);
        cursor = relative_end + 1;
        cursor = cursor
            .checked_add((4 - (cursor & 3)) & 3)
            .ok_or(XexImportError::InvalidStringTable)?;
    }
    if cursor < string_data.len() && string_data[cursor..].iter().any(|byte| *byte != 0) {
        return Err(XexImportError::InvalidStringTable);
    }

    let mut library_offset = string_end;
    let mut libraries = Vec::new();
    while library_offset < total_end {
        if libraries.len() >= MAX_IMPORT_LIBRARIES {
            return Err(XexImportError::InvalidLibraryCount);
        }
        let size_end = library_offset
            .checked_add(4)
            .ok_or(XexImportError::InvalidLibraryRecord)?;
        if size_end > total_end {
            return Err(XexImportError::InvalidLibraryRecord);
        }
        let entry_size = read_u32_be(file, library_offset) as usize;
        if entry_size == 0 {
            if file[library_offset..total_end]
                .iter()
                .any(|byte| *byte != 0)
            {
                return Err(XexImportError::InvalidLibraryRecord);
            }
            break;
        }
        let fixed_end = library_offset
            .checked_add(IMPORT_LIBRARY_FIXED_SIZE)
            .ok_or(XexImportError::InvalidLibraryRecord)?;
        if fixed_end > total_end {
            return Err(XexImportError::InvalidLibraryRecord);
        }
        let record = &file[library_offset..fixed_end];
        let name_index = (read_u16_be(record, 0x24) & 0x00FF) as usize;
        let import_count = read_u16_be(record, 0x26) as usize;
        if import_count > MAX_IMPORT_RECORDS_PER_LIBRARY {
            return Err(XexImportError::InvalidImportCount);
        }
        let records_size = import_count
            .checked_mul(4)
            .ok_or(XexImportError::InvalidImportCount)?;
        let minimum_size = IMPORT_LIBRARY_FIXED_SIZE
            .checked_add(records_size)
            .ok_or(XexImportError::InvalidLibraryRecord)?;
        if entry_size < minimum_size
            || library_offset
                .checked_add(entry_size)
                .is_none_or(|end| end > total_end)
        {
            return Err(XexImportError::InvalidLibraryRecord);
        }
        let name = names
            .get(name_index)
            .ok_or(XexImportError::InvalidLibraryName)?
            .clone();
        let mut digest = [0u8; 20];
        digest.copy_from_slice(&record[4..24]);
        let import_id = read_u32_be(record, 0x18);
        let version = read_u32_be(record, 0x1C);
        let minimum_version = read_u32_be(record, 0x20);
        let mut records = Vec::with_capacity(import_count);
        for index in 0..import_count {
            let address = read_u32_be(file, library_offset + IMPORT_LIBRARY_FIXED_SIZE + index * 4);
            if address == 0 {
                return Err(XexImportError::InvalidImportAddress);
            }
            records.push(address);
        }
        libraries.push(XexImportLibrary {
            name,
            digest,
            import_id,
            version,
            minimum_version,
            records,
        });
        library_offset += entry_size;
    }
    if library_offset > total_end {
        return Err(XexImportError::InvalidLibraryRecord);
    }
    Ok(Some(XexImportTable { libraries }))
}

fn read_u16_be(bytes: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32_be(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::{XEX_HEADER_IMPORT_LIBRARIES, XexImportError, parse_xex_import_table};
    use crate::xex::{XexHeader, XexOptionalHeader};

    fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
    }

    fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn header(offset: u32) -> XexHeader {
        XexHeader {
            module_flags: 0,
            header_size: 0x100,
            reserved: 0,
            security_info_offset: 0,
            optional_headers: vec![XexOptionalHeader {
                key: XEX_HEADER_IMPORT_LIBRARIES,
                value: offset,
            }],
        }
    }

    fn fixture() -> Vec<u8> {
        let mut bytes = vec![0u8; 0x100];
        let offset = 0x40;
        let strings = b"xboxkrnl.exe\0\0\0\0";
        let total_size = 12 + strings.len() + 0x2C;
        put_u32(&mut bytes, offset, total_size as u32);
        put_u32(&mut bytes, offset + 4, strings.len() as u32);
        put_u32(&mut bytes, offset + 8, 1);
        bytes[offset + 12..offset + 12 + strings.len()].copy_from_slice(strings);
        let library = offset + 12 + strings.len();
        put_u32(&mut bytes, library, 0x2C);
        bytes[library + 4..library + 24].copy_from_slice(&[0xA5; 20]);
        put_u32(&mut bytes, library + 0x18, 0x1234);
        put_u32(&mut bytes, library + 0x1C, 0x0102_0304);
        put_u32(&mut bytes, library + 0x20, 0x0102_0000);
        put_u16(&mut bytes, library + 0x24, 0);
        put_u16(&mut bytes, library + 0x26, 1);
        put_u32(&mut bytes, library + 0x28, 0x8200_4000);
        bytes
    }

    #[test]
    fn parses_import_library_metadata_and_guest_record_addresses() {
        let parsed = parse_xex_import_table(&fixture(), &header(0x40))
            .unwrap()
            .unwrap();
        assert_eq!(parsed.libraries.len(), 1);
        let library = &parsed.libraries[0];
        assert_eq!(library.name, "xboxkrnl.exe");
        assert_eq!(library.digest, [0xA5; 20]);
        assert_eq!(library.import_id, 0x1234);
        assert_eq!(library.version, 0x0102_0304);
        assert_eq!(library.minimum_version, 0x0102_0000);
        assert_eq!(library.records, [0x8200_4000]);
    }

    #[test]
    fn rejects_truncated_import_library_record() {
        let mut bytes = fixture();
        bytes[0x40..0x44].copy_from_slice(&0xFFFF_FFFF_u32.to_be_bytes());
        assert_eq!(
            parse_xex_import_table(&bytes, &header(0x40)),
            Err(XexImportError::InvalidTotalSize)
        );
    }

    #[test]
    fn absent_import_table_is_valid() {
        let mut image_header = header(0x40);
        image_header.optional_headers.clear();
        assert_eq!(
            parse_xex_import_table(&fixture(), &image_header).unwrap(),
            None
        );
    }
}
