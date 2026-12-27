//! Safe first-stage XEX2 image loading for the unencrypted, uncompressed profile.
//!
//! This module prepares owned image bytes and metadata. It deliberately does not
//! mutate guest memory, resolve imports, apply patches, or start execution.

use core::fmt;

use crate::address_space::{AddressSpaceError, GuestAddressSpace, MemoryPermissions};
use crate::imports::{XexImportError, XexImportTable, parse_xex_import_table};
use crate::kernel::{KernelError, KernelImportSymbol, KernelModuleRegistry};
use crate::kernel_exports::KernelExportKind;
use crate::layout::{ImageLayout, LayoutError, plan_image_layout};
use crate::memory::GuestAddress;
use crate::pe::{PeError, XboxPeImage, parse_xbox_pe32};
use crate::security::{SecurityInfoError, XexSecurityInfo, parse_xex2_security_info};
use crate::xex::{XexError, XexHeader, parse_xex2_header};
use crate::xex_crypto::Aes128;

pub const XEX_HEADER_FILE_FORMAT_INFO: u32 = 0x0000_03FF;
pub const XEX_HEADER_IMAGE_BASE_ADDRESS: u32 = 0x0001_0201;
pub const XEX_HEADER_EXECUTION_INFO: u32 = 0x0004_0006;
pub const XEX_EXECUTION_INFO_SIZE: usize = 24;
const FILE_FORMAT_FIXED_SIZE: usize = 8;
const XEX_ENCRYPTION_NONE: u16 = 0;
const XEX_ENCRYPTION_NORMAL: u16 = 1;
const XEX_COMPRESSION_NONE: u16 = 0;
const XEX_COMPRESSION_BASIC: u16 = 1;
const XEX_COMPRESSION_NORMAL: u16 = 2;
const BASIC_BLOCK_ENTRY_SIZE: usize = 8;
const MAX_IMAGE_SIZE: usize = 256 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct XexLoadedImage {
    pub header: XexHeader,
    pub security: XexSecurityInfo,
    pub pe: XboxPeImage,
    pub layout: ImageLayout,
    /// Complete uncompressed image payload, beginning at XEX header_size.
    pub image: Vec<u8>,
    /// Import-library names, versions and guest descriptor addresses from the XEX header.
    pub imports: Option<XexImportTable>,
    /// The title's execution info (title id, media id, versions), if the XEX has it.
    pub execution_info: Option<XexExecutionInfo>,
    /// The title's `__declspec(thread)` variables, if it has any.
    pub static_tls: Option<XexTlsInfo>,
    pub resources: Vec<XexResource>,
    /// Offset of the PE export directory in the image, if the XEX has one.
    pub exports_by_name: Option<u32>,
}

/// An entry of `XEX_HEADER_RESOURCE_INFO`: data the title finds by name in its own image.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct XexResource {
    /// Padded with zeros.
    pub name: [u8; 8],
    pub address: u32,
    pub size: u32,
}

impl XexResource {
    const KEY: u32 = 0x0000_02FF;

    pub fn parse_all(bytes: &[u8], header: &XexHeader) -> Vec<Self> {
        let table = || {
            let offset = header.optional_header_value(Self::KEY)? as usize;
            let size = bytes.get(offset..offset.checked_add(4)?)?;
            let size = u32::from_be_bytes(size.try_into().ok()?) as usize;
            bytes.get(offset + 4..offset.checked_add(size)?)
        };
        let entry = |raw: &[u8]| {
            let word = |at: usize| u32::from_be_bytes(raw[at..at + 4].try_into().expect("a word"));
            Self {
                name: raw[..8].try_into().expect("eight bytes"),
                address: word(8),
                size: word(12),
            }
        };
        table()
            .unwrap_or_default()
            .chunks_exact(16)
            .map(entry)
            .collect()
    }

    pub fn is_named(&self, name: &str) -> bool {
        let length = self.name.iter().position(|byte| *byte == 0).unwrap_or(8);
        self.name[..length] == *name.as_bytes()
    }
}

/// `XEX_HEADER_TLS_INFO`: the block of thread-local variables every thread gets a copy of.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct XexTlsInfo {
    /// Guest address of the initial values.
    pub raw_data_address: u32,
    pub data_size: u32,
    /// Bytes of initial values; the rest of the block is zero.
    pub raw_data_size: u32,
}

impl XexTlsInfo {
    const KEY: u32 = 0x0002_0104;
    const MAX_SIZE: u32 = 0x0010_0000;

    pub fn parse(bytes: &[u8], header: &XexHeader) -> Option<Self> {
        let offset = header.optional_header_value(Self::KEY)? as usize;
        let raw = bytes.get(offset..offset.checked_add(16)?)?;
        let word = |at: usize| u32::from_be_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]]);
        let info = Self {
            raw_data_address: word(4),
            data_size: word(8),
            raw_data_size: word(12).min(word(8)),
        };
        (1..=Self::MAX_SIZE)
            .contains(&info.data_size)
            .then_some(info)
    }
}

/// `XEX_EXECUTION_INFO`: 24 big-endian bytes at a header-relative offset.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct XexExecutionInfo {
    pub media_id: u32,
    pub version: u32,
    pub base_version: u32,
    pub title_id: u32,
    pub platform: u8,
    pub executable_type: u8,
    pub disc_number: u8,
    pub disc_count: u8,
    pub savegame_id: u32,
}

impl XexExecutionInfo {
    pub fn parse(bytes: &[u8], header: &XexHeader) -> Option<Self> {
        let offset = header.optional_header_value(XEX_HEADER_EXECUTION_INFO)? as usize;
        let raw = bytes.get(offset..offset.checked_add(XEX_EXECUTION_INFO_SIZE)?)?;
        let word = |at: usize| u32::from_be_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]]);
        Some(Self {
            media_id: word(0),
            version: word(4),
            base_version: word(8),
            title_id: word(12),
            platform: raw[16],
            executable_type: raw[17],
            disc_number: raw[18],
            disc_count: raw[19],
            savegame_id: word(20),
        })
    }

    /// The guest-visible big-endian layout.
    pub fn to_guest_bytes(self) -> [u8; XEX_EXECUTION_INFO_SIZE] {
        let mut out = [0_u8; XEX_EXECUTION_INFO_SIZE];
        out[0..4].copy_from_slice(&self.media_id.to_be_bytes());
        out[4..8].copy_from_slice(&self.version.to_be_bytes());
        out[8..12].copy_from_slice(&self.base_version.to_be_bytes());
        out[12..16].copy_from_slice(&self.title_id.to_be_bytes());
        out[16] = self.platform;
        out[17] = self.executable_type;
        out[18] = self.disc_number;
        out[19] = self.disc_count;
        out[20..24].copy_from_slice(&self.savegame_id.to_be_bytes());
        out
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XexLoadError {
    Header(XexError),
    SecurityInfo(SecurityInfoError),
    Pe(PeError),
    Layout(LayoutError),
    AddressSpace(AddressSpaceError),
    Imports(XexImportError),
    Kernel(KernelError),
    InvalidImportRecordType(u8),
    ImageSizeDoesNotMatchPageTable,
    SectionOutsideImage,
    MappedImageTooLarge,
    MissingFileFormatHeader,
    FileFormatHeaderOutOfBounds,
    InvalidFileFormatHeaderSize,
    UnsupportedEncryption(u16),
    /// The image is encrypted but none of the supplied key-encryption keys
    /// produced a PE image (`MZ`) when decrypting it.
    NoMatchingEncryptionKey,
    /// The "normal" (LZX) compressed payload is malformed.
    InvalidLzxPayload,
    UnsupportedCompression(u16),
    ImagePayloadOutOfBounds,
    ImageSmallerThanDeclared,
    InvalidPageLayout,
    ImageTooLarge,
    AllocationFailed,
}

impl fmt::Display for XexLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Header(error) => write!(f, "XEX header: {error}"),
            Self::SecurityInfo(error) => write!(f, "XEX security info: {error}"),
            Self::Pe(error) => write!(f, "embedded PE image: {error}"),
            Self::Layout(error) => write!(f, "PE image layout: {error}"),
            Self::AddressSpace(error) => write!(f, "guest memory mapping: {error}"),
            Self::Imports(error) => write!(f, "XEX imports: {error}"),
            Self::Kernel(error) => write!(f, "XEX import resolution: {error}"),
            Self::InvalidImportRecordType(value) => {
                write!(f, "unsupported XEX import record type {value}")
            }
            Self::SectionOutsideImage => {
                f.write_str("PE section extends beyond the loaded XEX image")
            }
            Self::ImageSizeDoesNotMatchPageTable => {
                f.write_str("XEX image size does not match its page-descriptor table")
            }
            Self::MappedImageTooLarge => f.write_str("mapped PE image exceeds the safety limit"),
            Self::MissingFileFormatHeader => {
                f.write_str("XEX file-format optional header is missing")
            }
            Self::FileFormatHeaderOutOfBounds => {
                f.write_str("XEX file-format header exceeds file bounds")
            }
            Self::InvalidFileFormatHeaderSize => {
                f.write_str("XEX file-format header size is invalid")
            }
            Self::InvalidLzxPayload => write!(f, "invalid XEX LZX compressed payload"),
            Self::NoMatchingEncryptionKey => {
                write!(f, "no supplied XEX key decrypts the image")
            }
            Self::UnsupportedEncryption(value) => {
                write!(f, "unsupported XEX encryption type {value}")
            }
            Self::UnsupportedCompression(value) => {
                write!(f, "unsupported XEX compression type {value}")
            }
            Self::ImagePayloadOutOfBounds => {
                f.write_str("XEX image payload starts beyond end of file")
            }
            Self::ImageSmallerThanDeclared => {
                f.write_str("XEX image payload is smaller than declared image size")
            }
            Self::InvalidPageLayout => f.write_str("XEX basic-compression page layout is invalid"),
            Self::ImageTooLarge => f.write_str("XEX image exceeds the configured safety limit"),
            Self::AllocationFailed => f.write_str("unable to allocate XEX image buffer"),
        }
    }
}

impl std::error::Error for XexLoadError {}

impl From<XexError> for XexLoadError {
    fn from(value: XexError) -> Self {
        Self::Header(value)
    }
}

impl From<SecurityInfoError> for XexLoadError {
    fn from(value: SecurityInfoError) -> Self {
        Self::SecurityInfo(value)
    }
}

impl From<PeError> for XexLoadError {
    fn from(value: PeError) -> Self {
        Self::Pe(value)
    }
}

impl From<KernelError> for XexLoadError {
    fn from(value: KernelError) -> Self {
        Self::Kernel(value)
    }
}

impl From<XexImportError> for XexLoadError {
    fn from(value: XexImportError) -> Self {
        Self::Imports(value)
    }
}

impl From<AddressSpaceError> for XexLoadError {
    fn from(value: AddressSpaceError) -> Self {
        Self::AddressSpace(value)
    }
}

impl From<LayoutError> for XexLoadError {
    fn from(value: LayoutError) -> Self {
        Self::Layout(value)
    }
}

/// A function import patched to the Xenia LEV=2 syscall thunk convention.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct XexResolvedImport {
    pub library_name: String,
    pub ordinal: u16,
    pub record_address: u32,
    pub syscall_id: u32,
    pub implemented: bool,
    pub variable_address: Option<u32>,
}

impl XexLoadedImage {
    /// Maps the image and resolves every import record as one transaction.
    ///
    /// Function thunks are rewritten to the four-instruction LEV=2 bridge used
    /// by the PPC runtime. The returned entries bind each thunk address to its
    /// registered syscall ID. Variable imports receive explicit unresolved
    /// sentinels until a guest-visible variable backing is registered.
    pub fn map_and_resolve_into(
        &self,
        address_space: &mut GuestAddressSpace,
        registry: &KernelModuleRegistry,
    ) -> Result<Vec<XexResolvedImport>, XexLoadError> {
        let mut staged = address_space.clone();
        self.map_into(&mut staged)?;
        let mut original_permissions: Vec<(GuestAddress, MemoryPermissions)> = Vec::new();
        let mut resolved = Vec::new();

        if let Some(imports) = &self.imports {
            for library in &imports.libraries {
                for record_address in &library.records {
                    let address = GuestAddress(*record_address);
                    let record_value = staged.read_u32_be(address)?;
                    let record_type = (record_value >> 24) as u8;
                    let ordinal = (record_value & 0xFFFF) as u16;
                    let export =
                        registry.resolve(&library.name, &KernelImportSymbol::Ordinal(ordinal))?;
                    let region = staged.query_region(address)?;
                    if !region.permissions.write
                        && !original_permissions
                            .iter()
                            .any(|(base, _)| *base == region.base)
                    {
                        original_permissions.push((region.base, region.permissions));
                        staged.protect(region.base, MemoryPermissions::READ_WRITE_EXECUTE)?;
                    }

                    match record_type {
                        0 => {
                            if export.kind == KernelExportKind::Function {
                                // Canary's XexModule::SetupLibraryImports treats
                                // type-0 descriptors for functions as metadata
                                // preceding the type-1 executable thunk. The
                                // descriptor is marked with a sentinel, not
                                // resolved as a guest variable.
                                staged.write_u32_be(address, 0xDEAD_C0DE)?;
                                continue;
                            }
                            let variable_address =
                                registry.resolve_variable_address(&library.name, ordinal)?;
                            staged.write_u32_be(address, variable_address)?;
                            resolved.push(XexResolvedImport {
                                library_name: library.name.clone(),
                                ordinal,
                                record_address: *record_address,
                                syscall_id: 0,
                                implemented: true,
                                variable_address: Some(variable_address),
                            });
                        }
                        1 => {
                            if export.kind != KernelExportKind::Function {
                                return Err(XexLoadError::InvalidImportRecordType(record_type));
                            }
                            for (offset, instruction) in [
                                0x4400_0042_u32,
                                0x4E80_0020_u32,
                                0x6000_0000_u32,
                                0x6000_0000_u32,
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                let target = record_address
                                    .checked_add((offset * 4) as u32)
                                    .ok_or(XexLoadError::MappedImageTooLarge)?;
                                let target_address = GuestAddress(target);
                                let target_region = staged.query_region(target_address)?;
                                if !target_region.permissions.write
                                    && !original_permissions
                                        .iter()
                                        .any(|(base, _)| *base == target_region.base)
                                {
                                    original_permissions
                                        .push((target_region.base, target_region.permissions));
                                    staged.protect(
                                        target_region.base,
                                        MemoryPermissions::READ_WRITE_EXECUTE,
                                    )?;
                                }
                                staged.write_u32_be(target_address, instruction)?;
                            }
                            resolved.push(XexResolvedImport {
                                library_name: library.name.clone(),
                                ordinal,
                                record_address: *record_address,
                                syscall_id: export.syscall_id,
                                implemented: export.implemented,
                                variable_address: None,
                            });
                        }
                        other => return Err(XexLoadError::InvalidImportRecordType(other)),
                    }
                }
            }
        }

        for (base, permissions) in original_permissions {
            staged.protect(base, permissions)?;
        }
        *address_space = staged;
        Ok(resolved)
    }

    /// Maps the decompressed image using XEX page descriptors.
    ///
    /// The operation is transactional: on any invalid descriptor or mapping
    /// conflict, the caller's address space remains unchanged.
    pub fn map_into(&self, address_space: &mut GuestAddressSpace) -> Result<(), XexLoadError> {
        let page_size = if self.security.image_flags & 0x1000_0000 != 0 {
            0x1000_usize
        } else {
            0x1_0000_usize
        };
        let mapped_size =
            self.security
                .page_descriptors
                .iter()
                .try_fold(0_usize, |total, descriptor| {
                    let descriptor_size = (descriptor.page_count as usize)
                        .checked_mul(page_size)
                        .ok_or(XexLoadError::MappedImageTooLarge)?;
                    total
                        .checked_add(descriptor_size)
                        .ok_or(XexLoadError::MappedImageTooLarge)
                })?;
        if mapped_size > MAX_IMAGE_SIZE {
            return Err(XexLoadError::MappedImageTooLarge);
        }
        if mapped_size == 0 || mapped_size != self.image.len() {
            return Err(XexLoadError::ImageSizeDoesNotMatchPageTable);
        }

        let mut staged = address_space.clone();
        let mut offset = 0_usize;
        for descriptor in &self.security.page_descriptors {
            let size = (descriptor.page_count as usize)
                .checked_mul(page_size)
                .ok_or(XexLoadError::MappedImageTooLarge)?;
            if size == 0 {
                continue;
            }
            let end = offset
                .checked_add(size)
                .ok_or(XexLoadError::MappedImageTooLarge)?;
            let bytes = self
                .image
                .get(offset..end)
                .ok_or(XexLoadError::ImageSizeDoesNotMatchPageTable)?;
            let permissions = match descriptor.section_type {
                1 => MemoryPermissions::READ_EXECUTE,
                2 => MemoryPermissions::READ_WRITE,
                3 => MemoryPermissions::READ_ONLY,
                _ => return Err(XexLoadError::ImageSizeDoesNotMatchPageTable),
            };
            let address = self
                .layout
                .load_base
                .checked_add(u32::try_from(offset).map_err(|_| XexLoadError::MappedImageTooLarge)?)
                .ok_or(XexLoadError::MappedImageTooLarge)?;
            staged.map_initialized(GuestAddress(address), size, permissions, bytes)?;
            offset = end;
        }

        *address_space = staged;
        Ok(())
    }
}

/// Loads an XEX2 with no encryption and either no compression or basic compression.
///
/// Encrypted, compressed, patched, and non-XEX2 formats are rejected explicitly.
/// The returned image is not mapped into guest memory.
pub fn load_xex2_image(bytes: &[u8]) -> Result<XexLoadedImage, XexLoadError> {
    load_xex2_image_with_keys(bytes, &[])
}

/// Like [`load_xex2_image`], but also loads "normal" (AES-128-CBC) encrypted
/// images. `key_encryption_keys` are the 16-byte keys that unwrap the file key
/// in the security info (AES-128-ECB); each is tried in order and accepted
/// only if the decrypted image begins with the PE `MZ` signature.
pub fn load_xex2_image_with_keys(
    bytes: &[u8],
    key_encryption_keys: &[[u8; 16]],
) -> Result<XexLoadedImage, XexLoadError> {
    let header = parse_xex2_header(bytes)?;
    let security = parse_xex2_security_info(bytes, &header)?;
    let imports = parse_xex_import_table(bytes, &header)?;

    let file_format_offset = header
        .optional_header_value(XEX_HEADER_FILE_FORMAT_INFO)
        .ok_or(XexLoadError::MissingFileFormatHeader)? as usize;
    let format_end = file_format_offset
        .checked_add(FILE_FORMAT_FIXED_SIZE)
        .ok_or(XexLoadError::FileFormatHeaderOutOfBounds)?;
    let file_format_fixed = bytes
        .get(file_format_offset..format_end)
        .ok_or(XexLoadError::FileFormatHeaderOutOfBounds)?;

    let info_size = read_u32_be(file_format_fixed, 0) as usize;
    if info_size < FILE_FORMAT_FIXED_SIZE {
        return Err(XexLoadError::InvalidFileFormatHeaderSize);
    }
    let info_end = file_format_offset
        .checked_add(info_size)
        .ok_or(XexLoadError::FileFormatHeaderOutOfBounds)?;
    if bytes.get(file_format_offset..info_end).is_none() {
        return Err(XexLoadError::FileFormatHeaderOutOfBounds);
    }
    if info_end > header.header_size as usize {
        return Err(XexLoadError::InvalidFileFormatHeaderSize);
    }
    let file_format = bytes
        .get(file_format_offset..info_end)
        .ok_or(XexLoadError::FileFormatHeaderOutOfBounds)?;

    let encryption_type = read_u16_be(file_format, 4);
    let compression_type = read_u16_be(file_format, 6);
    if encryption_type != XEX_ENCRYPTION_NONE && encryption_type != XEX_ENCRYPTION_NORMAL {
        return Err(XexLoadError::UnsupportedEncryption(encryption_type));
    }
    if encryption_type == XEX_ENCRYPTION_NORMAL && key_encryption_keys.is_empty() {
        return Err(XexLoadError::UnsupportedEncryption(encryption_type));
    }
    if compression_type != XEX_COMPRESSION_NONE
        && compression_type != XEX_COMPRESSION_BASIC
        && compression_type != XEX_COMPRESSION_NORMAL
    {
        return Err(XexLoadError::UnsupportedCompression(compression_type));
    }

    let payload_start = header.header_size as usize;
    if payload_start > bytes.len() {
        return Err(XexLoadError::ImagePayloadOutOfBounds);
    }
    let raw_payload = &bytes[payload_start..];
    let build_image = |payload: &[u8]| -> Result<Vec<u8>, XexLoadError> {
        if compression_type == XEX_COMPRESSION_NONE {
            if payload.len() < security.image_size as usize {
                return Err(XexLoadError::ImageSmallerThanDeclared);
            }
            if payload.len() > MAX_IMAGE_SIZE {
                return Err(XexLoadError::ImageTooLarge);
            }
            let mut image = Vec::new();
            image
                .try_reserve_exact(payload.len())
                .map_err(|_| XexLoadError::AllocationFailed)?;
            image.extend_from_slice(payload);
            Ok(image)
        } else if compression_type == XEX_COMPRESSION_NORMAL {
            decode_normal_compression(payload, file_format, &security)
        } else {
            decode_basic_compression(payload, file_format, &security)
        }
    };
    let image = if encryption_type == XEX_ENCRYPTION_NORMAL {
        let mut decrypted = None;
        for key in key_encryption_keys {
            let mut file_key = security.aes_key;
            Aes128::new(key).decrypt_block(&mut file_key);
            let mut payload = Vec::new();
            payload
                .try_reserve_exact(raw_payload.len())
                .map_err(|_| XexLoadError::AllocationFailed)?;
            payload.extend_from_slice(raw_payload);
            Aes128::new(&file_key).decrypt_cbc_zero_iv(&mut payload);
            if compression_type == XEX_COMPRESSION_NORMAL {
                // The payload starts with block headers, not "MZ": a wrong key yields garbage
                // that the block chain check or the LZX decoder rejects, so the key is judged
                // by whether the decompressed image is a PE.
                if let Ok(image) = build_image(&payload)
                    && image.starts_with(b"MZ")
                {
                    decrypted = Some(image);
                    break;
                }
            } else if payload.starts_with(b"MZ") {
                decrypted = Some(build_image(&payload)?);
                break;
            }
        }
        decrypted.ok_or(XexLoadError::NoMatchingEncryptionKey)?
    } else {
        build_image(raw_payload)?
    };

    let mut pe = parse_xbox_pe32(&image)?;
    // Homebrew tools strip sections such as `.idata`/`.reloc` from the loaded image, yet the PE
    // headers still list them. A section that starts at or after the end of the XEX image has
    // no bytes to map, so it is left out of the layout; one that starts inside the image but
    // runs past its end is still rejected below.
    pe.sections
        .retain(|section| (section.virtual_address as usize) < image.len());
    // Retail images can list a trailing section (resources) that runs past the declared image
    // size; the console loader only maps `image_size` bytes, so keep what exists in the image.
    for section in &mut pe.sections {
        let available = (image.len() - section.virtual_address as usize) as u32;
        section.virtual_size = section.virtual_size.min(available);
        section.raw_size = section.raw_size.min(available);
    }
    let load_base = header
        .optional_header_value(XEX_HEADER_IMAGE_BASE_ADDRESS)
        .unwrap_or(security.load_address);
    let layout = plan_image_layout(&pe, load_base)?;
    if layout.image_end_exclusive - load_base as u64 > image.len() as u64 {
        return Err(XexLoadError::SectionOutsideImage);
    }

    let execution_info = XexExecutionInfo::parse(bytes, &header);
    let static_tls = XexTlsInfo::parse(bytes, &header);
    let resources = XexResource::parse_all(bytes, &header);
    // XEX_HEADER_EXPORTS_BY_NAME: offset and size of the directory.
    let exports_by_name = header
        .optional_header_value(0x00E1_0402)
        .and_then(|at| bytes.get(at as usize..(at as usize).checked_add(4)?))
        .map(|bytes| read_u32_be(bytes, 0));
    Ok(XexLoadedImage {
        header,
        security,
        pe,
        layout,
        image,
        imports,
        execution_info,
        static_tls,
        resources,
        exports_by_name,
    })
}

/// "Normal" compression: the payload is a chain of blocks. Each block starts
/// with the size and SHA-1 of the *next* block (24 bytes), followed by chunks
/// `{u16 size, LZX data}` ending at a zero size; every chunk is one LZX frame
/// of up to 32 KiB. The LZX window persists across chunks and blocks.
fn decode_normal_compression(
    payload: &[u8],
    file_format: &[u8],
    security: &XexSecurityInfo,
) -> Result<Vec<u8>, XexLoadError> {
    const BLOCK_HEADER: usize = 24;
    if file_format.len() < FILE_FORMAT_FIXED_SIZE + 4 + BLOCK_HEADER {
        return Err(XexLoadError::InvalidFileFormatHeaderSize);
    }
    let window_size = read_u32_be(file_format, FILE_FORMAT_FIXED_SIZE);
    if !window_size.is_power_of_two() {
        return Err(XexLoadError::InvalidLzxPayload);
    }
    let mut decoder = crate::lzx::LzxDecoder::new(window_size.trailing_zeros())
        .map_err(|_| XexLoadError::InvalidLzxPayload)?;
    let output_size = security.image_size as usize;
    if output_size > MAX_IMAGE_SIZE {
        return Err(XexLoadError::ImageTooLarge);
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(output_size)
        .map_err(|_| XexLoadError::AllocationFailed)?;
    let mut block_size = read_u32_be(file_format, FILE_FORMAT_FIXED_SIZE + 4) as usize;
    let mut cursor = 0_usize;
    while block_size != 0 {
        let block = payload
            .get(
                cursor
                    ..cursor
                        .checked_add(block_size)
                        .ok_or(XexLoadError::InvalidLzxPayload)?,
            )
            .ok_or(XexLoadError::ImagePayloadOutOfBounds)?;
        if block.len() < BLOCK_HEADER {
            return Err(XexLoadError::InvalidLzxPayload);
        }
        let next_block_size = read_u32_be(block, 0) as usize;
        let mut at = BLOCK_HEADER;
        loop {
            let size_bytes = block
                .get(at..at + 2)
                .ok_or(XexLoadError::InvalidLzxPayload)?;
            let chunk_size = u16::from_be_bytes([size_bytes[0], size_bytes[1]]) as usize;
            at += 2;
            if chunk_size == 0 {
                break;
            }
            let chunk = block
                .get(at..at + chunk_size)
                .ok_or(XexLoadError::InvalidLzxPayload)?;
            at += chunk_size;
            let wanted = (output_size - output.len()).min(crate::lzx::FRAME_SIZE);
            if wanted == 0 {
                return Err(XexLoadError::InvalidLzxPayload);
            }
            output.extend(
                decoder
                    .decode_frame(chunk, wanted)
                    .map_err(|_| XexLoadError::InvalidLzxPayload)?,
            );
        }
        cursor += block_size;
        block_size = next_block_size;
    }
    if output.len() < output_size {
        return Err(XexLoadError::ImageSmallerThanDeclared);
    }
    Ok(output)
}

fn decode_basic_compression(
    payload: &[u8],
    file_format: &[u8],
    security: &XexSecurityInfo,
) -> Result<Vec<u8>, XexLoadError> {
    let page_size = if security.image_flags & 0x1000_0000 != 0 {
        0x1000_usize
    } else {
        0x1_0000_usize
    };
    let page_count = security
        .page_descriptors
        .iter()
        .try_fold(0_usize, |total, descriptor| {
            total
                .checked_add(descriptor.page_count as usize)
                .ok_or(XexLoadError::InvalidPageLayout)
        })?;
    let output_size = page_count
        .checked_mul(page_size)
        .ok_or(XexLoadError::InvalidPageLayout)?;
    if output_size == 0 {
        return Err(XexLoadError::InvalidPageLayout);
    }
    if output_size > MAX_IMAGE_SIZE {
        return Err(XexLoadError::ImageTooLarge);
    }

    let info_size = read_u32_be(file_format, 0) as usize;
    let block_table_size = info_size
        .checked_sub(FILE_FORMAT_FIXED_SIZE)
        .ok_or(XexLoadError::InvalidFileFormatHeaderSize)?;
    if block_table_size == 0 || block_table_size % BASIC_BLOCK_ENTRY_SIZE != 0 {
        return Err(XexLoadError::InvalidFileFormatHeaderSize);
    }

    let block_count = block_table_size / BASIC_BLOCK_ENTRY_SIZE;
    let mut output = Vec::new();
    output
        .try_reserve_exact(output_size)
        .map_err(|_| XexLoadError::AllocationFailed)?;
    output.resize(output_size, 0);

    let mut source_offset = 0_usize;
    let mut destination_offset = 0_usize;
    for index in 0..block_count {
        let entry_offset = FILE_FORMAT_FIXED_SIZE + index * BASIC_BLOCK_ENTRY_SIZE;
        let data_size = read_u32_be(file_format, entry_offset) as usize;
        let zero_size = read_u32_be(file_format, entry_offset + 4) as usize;
        let source_end = source_offset
            .checked_add(data_size)
            .ok_or(XexLoadError::InvalidPageLayout)?;
        let destination_data_end = destination_offset
            .checked_add(data_size)
            .ok_or(XexLoadError::InvalidPageLayout)?;
        let destination_end = destination_data_end
            .checked_add(zero_size)
            .ok_or(XexLoadError::InvalidPageLayout)?;
        let source = payload
            .get(source_offset..source_end)
            .ok_or(XexLoadError::ImagePayloadOutOfBounds)?;
        if destination_end > output_size {
            return Err(XexLoadError::InvalidPageLayout);
        }
        output[destination_offset..destination_data_end].copy_from_slice(source);
        output[destination_data_end..destination_end].fill(0);
        source_offset = source_end;
        destination_offset = destination_end;
    }

    // Canary allocates the complete page table and initializes it to zero,
    // but does NOT require the basic-compression blocks to span every byte.
    // The remaining bytes stay zero-filled; each block is still checked
    // against output_size above to reject overflows and invalid ranges.
    if output.len() < security.image_size as usize {
        return Err(XexLoadError::ImageSmallerThanDeclared);
    }
    Ok(output)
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
    use super::{XEX_HEADER_EXECUTION_INFO, XexExecutionInfo};
    use super::{
        XEX_HEADER_FILE_FORMAT_INFO, XexLoadError, load_xex2_image, load_xex2_image_with_keys,
    };
    use crate::address_space::{AddressSpaceError, GuestAddressSpace, MemoryPermissions};
    use crate::imports::{XexImportLibrary, XexImportTable};
    use crate::kernel::KernelRuntime;
    use crate::memory::GuestAddress;
    use crate::xex::parse_xex2_header;
    use crate::xex_crypto::Aes128;

    fn put_u16_le(bytes: &mut [u8], offset: usize, value: u16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u16_be(bytes: &mut [u8], offset: usize, value: u16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
    }

    fn put_u32_be(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn put_u32_le(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn valid_pe() -> Vec<u8> {
        let nt = 0x80;
        let file_header = nt + 4;
        let optional = file_header + 20;
        let section = optional + 224;
        let mut bytes = vec![0; section + 40];
        bytes.resize(0x300, 0);
        bytes[0x200..0x300].fill(0xA5);
        bytes[0..2].copy_from_slice(b"MZ");
        put_u32_le(&mut bytes, 0x3C, nt as u32);
        bytes[nt..nt + 4].copy_from_slice(b"PE\0\0");
        put_u16_le(&mut bytes, file_header, 0x01F2);
        put_u16_le(&mut bytes, file_header + 2, 1);
        put_u16_le(&mut bytes, file_header + 16, 224);
        put_u16_le(&mut bytes, file_header + 18, 0x0100);
        put_u16_le(&mut bytes, optional, 0x010B);
        put_u32_le(&mut bytes, optional + 16, 0x1000);
        put_u32_le(&mut bytes, optional + 28, 0x8200_0000);
        put_u16_le(&mut bytes, optional + 68, 14);
        bytes[section..section + 5].copy_from_slice(b".text");
        put_u32_le(&mut bytes, section + 8, 0x100);
        put_u32_le(&mut bytes, section + 12, 0x1000);
        put_u32_le(&mut bytes, section + 16, 0x100);
        put_u32_le(&mut bytes, section + 20, 0x200);
        put_u32_le(&mut bytes, section + 36, 0x6000_0020);
        bytes
    }

    fn valid_xex() -> Vec<u8> {
        let payload = valid_pe();
        let security_offset = 0x40;
        let security_size = 0x184 + 0x18;
        let format_offset = security_offset + security_size;
        let format_size = 8;
        let header_size = format_offset + format_size;
        let image_offset = header_size;
        let mut bytes = vec![0; image_offset + 0x2000];

        bytes[0..4].copy_from_slice(b"XEX2");
        put_u32_be(&mut bytes, 4, 0);
        put_u32_be(&mut bytes, 8, header_size as u32);
        put_u32_be(&mut bytes, 12, 0);
        put_u32_be(&mut bytes, 16, security_offset as u32);
        put_u32_be(&mut bytes, 20, 1);
        put_u32_be(&mut bytes, 24, XEX_HEADER_FILE_FORMAT_INFO);
        put_u32_be(&mut bytes, 28, format_offset as u32);

        put_u32_be(&mut bytes, security_offset, security_size as u32);
        put_u32_be(&mut bytes, security_offset + 4, 0x2000);
        put_u32_be(&mut bytes, security_offset + 0x108, security_size as u32);
        put_u32_be(&mut bytes, security_offset + 0x10C, 0x1000_0000);
        put_u32_be(&mut bytes, security_offset + 0x110, 0x8200_0000);
        put_u32_be(&mut bytes, security_offset + 0x180, 1);
        put_u32_be(&mut bytes, security_offset + 0x184, (2 << 4) | 1);

        put_u32_be(&mut bytes, format_offset, format_size as u32);
        put_u16_be(&mut bytes, format_offset + 4, 0);
        put_u16_be(&mut bytes, format_offset + 6, 0);
        bytes[image_offset..image_offset + payload.len()].copy_from_slice(&payload);
        bytes
    }

    #[test]
    fn loads_unencrypted_uncompressed_xex2_and_plans_image() {
        let loaded = load_xex2_image(&valid_xex()).unwrap();
        assert_eq!(loaded.security.load_address, 0x8200_0000);
        assert_eq!(&loaded.image[..valid_pe().len()], valid_pe().as_slice());
        assert!(
            loaded.image[valid_pe().len()..]
                .iter()
                .all(|byte| *byte == 0)
        );
        assert_eq!(loaded.layout.entry_point, 0x8200_1000);
    }

    /// `valid_xex` with a second PE section header at the given RVA and virtual size.
    fn xex_with_extra_section(virtual_address: u32, virtual_size: u32) -> Vec<u8> {
        let mut bytes = valid_xex();
        let image_offset = 0x40 + 0x184 + 0x18 + 8;
        let file_header = image_offset + 0x80 + 4;
        let section = file_header + 20 + 224;
        bytes[file_header + 2..file_header + 4].copy_from_slice(&2_u16.to_le_bytes());
        let extra = section + 40;
        bytes[extra..extra + 6].copy_from_slice(b".idata");
        bytes[extra + 8..extra + 12].copy_from_slice(&virtual_size.to_le_bytes());
        bytes[extra + 12..extra + 16].copy_from_slice(&virtual_address.to_le_bytes());
        bytes[extra + 36..extra + 40].copy_from_slice(&0x4000_0040_u32.to_le_bytes());
        bytes
    }

    #[test]
    fn sections_stripped_from_the_loaded_image_are_left_out_not_fatal() {
        // The image is 0x2000 bytes. A section that starts at its end has nothing to map
        // (homebrew tools strip `.idata`/`.reloc`) ...
        let loaded = load_xex2_image(&xex_with_extra_section(0x2000, 0x100)).unwrap();
        assert_eq!(loaded.pe.sections.len(), 1);
        assert_eq!(loaded.layout.sections.len(), 1);
        // ... and one that starts inside the image but runs past its end (a retail trailing
        // resource section) is kept only as far as the image goes, as the console loader maps
        // just `image_size` bytes.
        let clamped = load_xex2_image(&xex_with_extra_section(0x1F80, 0x100)).unwrap();
        assert_eq!(clamped.pe.sections.len(), 2);
        assert_eq!(clamped.pe.sections[1].virtual_size, 0x80);
        assert_eq!(clamped.layout.sections.len(), 2);
    }

    fn basic_fixture() -> Vec<u8> {
        let payload = valid_pe();
        let security_offset = 0x40;
        let security_size = 0x184 + 0x18;
        let format_offset = security_offset + security_size;
        let format_size = 16;
        let header_size = format_offset + format_size;
        let mut bytes = vec![0; header_size + 0x2000];

        bytes[0..4].copy_from_slice(b"XEX2");
        put_u32_be(&mut bytes, 8, header_size as u32);
        put_u32_be(&mut bytes, 16, security_offset as u32);
        put_u32_be(&mut bytes, 20, 1);
        put_u32_be(&mut bytes, 24, XEX_HEADER_FILE_FORMAT_INFO);
        put_u32_be(&mut bytes, 28, format_offset as u32);

        put_u32_be(&mut bytes, security_offset, security_size as u32);
        put_u32_be(&mut bytes, security_offset + 4, 0x2000);
        put_u32_be(&mut bytes, security_offset + 0x108, security_size as u32);
        put_u32_be(&mut bytes, security_offset + 0x10C, 0x1000_0000);
        put_u32_be(&mut bytes, security_offset + 0x110, 0x8200_0000);
        put_u32_be(&mut bytes, security_offset + 0x180, 1);
        put_u32_be(&mut bytes, security_offset + 0x184, (2 << 4) | 1);

        put_u32_be(&mut bytes, format_offset, format_size as u32);
        put_u16_be(&mut bytes, format_offset + 4, 0);
        put_u16_be(&mut bytes, format_offset + 6, 1);
        put_u32_be(&mut bytes, format_offset + 8, payload.len() as u32);
        put_u32_be(
            &mut bytes,
            format_offset + 12,
            0x2000 - payload.len() as u32,
        );
        bytes[header_size..header_size + payload.len()].copy_from_slice(&payload);
        bytes
    }

    #[test]
    fn basic_compression_preserves_zero_filled_page_tail_like_canary() {
        let mut xex = basic_fixture();
        let format_offset = 0x40 + 0x184 + 0x18;
        let zero_size_offset = format_offset + 12;
        let old_zero_size = u32::from_be_bytes(
            xex[zero_size_offset..zero_size_offset + 4]
                .try_into()
                .unwrap(),
        );
        assert!(old_zero_size > 0x100);
        put_u32_be(&mut xex, zero_size_offset, old_zero_size - 0x100);
        let loaded = load_xex2_image(&xex).unwrap();
        assert_eq!(loaded.image.len(), 0x2000);
        assert!(loaded.image[0x1F00..0x2000].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn basic_compression_rejects_block_overflow_past_page_table() {
        let mut xex = basic_fixture();
        let format_offset = 0x40 + 0x184 + 0x18;
        put_u32_be(&mut xex, format_offset + 12, 0xFFFF_FFFF);
        assert_eq!(load_xex2_image(&xex), Err(XexLoadError::InvalidPageLayout));
    }

    #[test]
    fn loads_unencrypted_basic_compressed_xex2() {
        let loaded = load_xex2_image(&basic_fixture()).unwrap();
        assert_eq!(loaded.image.len(), 0x2000);
        assert_eq!(&loaded.image[..2], b"MZ");
        assert!(
            loaded.image[valid_pe().len()..]
                .iter()
                .all(|byte| *byte == 0)
        );
        assert_eq!(loaded.layout.entry_point, 0x8200_1000);
    }

    #[test]
    fn maps_page_descriptors_and_enforces_executable_permissions() {
        let loaded = load_xex2_image(&valid_xex()).unwrap();
        let mut memory = GuestAddressSpace::new();
        loaded.map_into(&mut memory).unwrap();

        assert_eq!(
            memory.read_bytes(GuestAddress(0x8200_0200), 4).unwrap(),
            &[0xA5; 4]
        );
        assert_eq!(
            memory.read_bytes(GuestAddress(0x8200_02FC), 4).unwrap(),
            &[0xA5; 4]
        );
        assert_eq!(
            memory.read_bytes(GuestAddress(0x8200_1FFF), 2),
            Err(AddressSpaceError::Memory(
                crate::memory::MemoryError::OutOfBounds
            ))
        );
        assert_eq!(
            memory.write_u8(GuestAddress(0x8200_0200), 0),
            Err(AddressSpaceError::PermissionDenied)
        );
        assert_eq!(
            crate::memory::GuestMemoryAccess::fetch_u32_be(&memory, GuestAddress(0x8200_0200)),
            Ok(0xA5A5_A5A5)
        );
    }

    #[test]
    fn applies_code_data_and_read_only_page_permissions() {
        let mut loaded = load_xex2_image(&valid_xex()).unwrap();
        loaded.image.resize(0x3000, 0);
        loaded.security.page_descriptors = vec![
            crate::security::XexPageDescriptor {
                section_type: 1,
                page_count: 1,
                digest: [0; 20],
            },
            crate::security::XexPageDescriptor {
                section_type: 2,
                page_count: 1,
                digest: [0; 20],
            },
            crate::security::XexPageDescriptor {
                section_type: 3,
                page_count: 1,
                digest: [0; 20],
            },
        ];
        let mut memory = GuestAddressSpace::new();
        loaded.map_into(&mut memory).unwrap();

        assert_eq!(
            memory.write_u8(GuestAddress(0x8200_0000), 1),
            Err(AddressSpaceError::PermissionDenied)
        );
        assert_eq!(memory.write_u8(GuestAddress(0x8200_1000), 2), Ok(()));
        assert_eq!(
            memory.write_u8(GuestAddress(0x8200_2000), 3),
            Err(AddressSpaceError::PermissionDenied)
        );
        assert_eq!(
            crate::memory::GuestMemoryAccess::fetch_u32_be(&memory, GuestAddress(0x8200_1000)),
            Err(AddressSpaceError::PermissionDenied)
        );
    }

    #[test]
    fn failed_mapping_does_not_mutate_existing_address_space() {
        let loaded = load_xex2_image(&valid_xex()).unwrap();
        let mut memory = GuestAddressSpace::new();
        memory
            .map(
                GuestAddress(0x8200_0000),
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        memory.write_u8(GuestAddress(0x8200_0000), 0x7B).unwrap();

        assert!(matches!(
            loaded.map_into(&mut memory),
            Err(XexLoadError::AddressSpace(
                AddressSpaceError::OverlappingRegion
            ))
        ));
        assert_eq!(memory.read_u8(GuestAddress(0x8200_0000)), Ok(0x7B));
    }

    #[test]
    fn rejects_page_table_larger_than_decompressed_image() {
        let mut loaded = load_xex2_image(&valid_xex()).unwrap();
        loaded.security.page_descriptors[0].page_count = 3;
        let mut memory = GuestAddressSpace::new();
        assert_eq!(
            loaded.map_into(&mut memory),
            Err(XexLoadError::ImageSizeDoesNotMatchPageTable)
        );
        assert_eq!(
            memory.read_u8(GuestAddress(0x8200_0000)),
            Err(AddressSpaceError::UnmappedAddress)
        );
    }

    #[test]
    fn rejects_encrypted_or_compressed_images() {
        let mut encrypted = valid_xex();
        let format_offset = 0x40 + 0x184 + 0x18;
        put_u16_be(&mut encrypted, format_offset + 4, 1);
        assert_eq!(
            load_xex2_image(&encrypted),
            Err(XexLoadError::UnsupportedEncryption(1))
        );

        let mut compressed = valid_xex();
        put_u16_be(&mut compressed, format_offset + 6, 3);
        assert_eq!(
            load_xex2_image(&compressed),
            Err(XexLoadError::UnsupportedCompression(3))
        );
    }

    /// Encrypts `valid_xex()` the way a packer does: a random file key wrapped
    /// with `kek` (AES-ECB) in the security info, the payload AES-CBC (zero IV).
    fn encrypted_xex(kek: &[u8; 16], file_key: &[u8; 16]) -> Vec<u8> {
        let mut xex = valid_xex();
        let header = parse_xex2_header(&xex).unwrap();
        let format_offset = 0x40 + 0x184 + 0x18;
        put_u16_be(&mut xex, format_offset + 4, 1);
        let mut wrapped = *file_key;
        Aes128::new(kek).encrypt_block(&mut wrapped);
        xex[0x40 + 0x150..0x40 + 0x160].copy_from_slice(&wrapped);
        let cipher = Aes128::new(file_key);
        let mut previous = [0_u8; 16];
        for chunk in xex[header.header_size as usize..].chunks_exact_mut(16) {
            let mut block: [u8; 16] = chunk.try_into().unwrap();
            for (byte, mask) in block.iter_mut().zip(previous) {
                *byte ^= mask;
            }
            cipher.encrypt_block(&mut block);
            chunk.copy_from_slice(&block);
            previous = block;
        }
        xex
    }

    #[test]
    fn loads_an_aes_cbc_encrypted_image_with_the_matching_key() {
        let plain = load_xex2_image(&valid_xex()).unwrap();
        let (kek, other) = ([0x11_u8; 16], [0x22_u8; 16]);
        let encrypted = encrypted_xex(&kek, &[0x5A; 16]);
        // Without keys, or with only wrong keys, the image is rejected.
        assert_eq!(
            load_xex2_image(&encrypted),
            Err(XexLoadError::UnsupportedEncryption(1))
        );
        assert_eq!(
            load_xex2_image_with_keys(&encrypted, &[other]),
            Err(XexLoadError::NoMatchingEncryptionKey)
        );
        // The right key is found among several and yields the identical image.
        let loaded = load_xex2_image_with_keys(&encrypted, &[other, kek]).unwrap();
        assert_eq!(loaded.image, plain.image);
        assert_eq!(loaded.layout, plain.layout);
    }

    /// One LZX frame holding `data` as a single raw (type 3) block, the first
    /// frame of a stream (E8 header bit = 0). Data must have even length.
    fn lzx_raw_frame(data: &[u8]) -> Vec<u8> {
        assert_eq!(data.len() % 2, 0);
        // 1 bit E8 header (0), 3 bits block type (3), 24 bits size: 28 bits,
        // MSB first, then 4 bits of padding to reach a 16-bit word boundary.
        let bits = (3_u32 << 24) | data.len() as u32;
        let padded = bits << 4;
        let mut frame = Vec::new();
        for word in [(padded >> 16) as u16, padded as u16] {
            frame.extend_from_slice(&word.to_le_bytes());
        }
        for repeat in [1_u32, 1, 1] {
            frame.extend_from_slice(&repeat.to_le_bytes());
        }
        frame.extend_from_slice(data);
        frame
    }

    #[test]
    fn execution_info_is_read_from_its_header_offset_and_round_trips() {
        let mut xex = valid_xex();
        let mut header = parse_xex2_header(&xex).unwrap();
        let offset = 0x20_usize;
        let raw: [u8; 24] = [
            0, 0, 0, 7, 0, 1, 0, 2, 0, 1, 0, 0, 0x58, 0x53, 0x44, 0x4B, 6, 1, 2, 3, 0, 0, 0, 9,
        ];
        xex[offset..offset + 24].copy_from_slice(&raw);
        assert_eq!(XexExecutionInfo::parse(&xex, &header), None);
        header.optional_headers.push(crate::xex::XexOptionalHeader {
            key: XEX_HEADER_EXECUTION_INFO,
            value: offset as u32,
        });
        let info = XexExecutionInfo::parse(&xex, &header).unwrap();
        assert_eq!(info.title_id, 0x5853_444B);
        assert_eq!(info.media_id, 7);
        assert_eq!(
            (info.platform, info.disc_number, info.disc_count),
            (6, 2, 3)
        );
        assert_eq!(info.savegame_id, 9);
        assert_eq!(info.to_guest_bytes(), raw);
        // An offset past the file is absent, not a panic.
        header.optional_headers.last_mut().unwrap().value = xex.len() as u32 - 4;
        assert_eq!(XexExecutionInfo::parse(&xex, &header), None);
    }

    #[test]
    fn loads_a_normal_lzx_compressed_xex2() {
        let plain = load_xex2_image(&valid_xex()).unwrap();
        let xex = valid_xex();
        let header = parse_xex2_header(&xex).unwrap();
        let image = xex[header.header_size as usize..header.header_size as usize + 0x2000].to_vec();
        let frame = lzx_raw_frame(&image);
        // Block: 24-byte "next block" header (size 0), chunk size, chunk, end marker.
        let mut block = vec![0_u8; 24];
        block.extend_from_slice(&(frame.len() as u16).to_be_bytes());
        block.extend_from_slice(&frame);
        block.extend_from_slice(&0_u16.to_be_bytes());
        // Rebuild the header with a 36-byte file-format info (normal compression).
        let format_offset = 0x40 + 0x184 + 0x18;
        let mut rebuilt = xex[..format_offset].to_vec();
        let mut info = vec![0_u8; 36];
        info[0..4].copy_from_slice(&36_u32.to_be_bytes());
        info[6..8].copy_from_slice(&2_u16.to_be_bytes());
        info[8..12].copy_from_slice(&0x8000_u32.to_be_bytes()); // window size
        info[12..16].copy_from_slice(&(block.len() as u32).to_be_bytes());
        rebuilt.extend_from_slice(&info);
        let new_header_size = rebuilt.len();
        put_u32_be(&mut rebuilt, 8, new_header_size as u32);
        rebuilt.extend_from_slice(&block);
        let loaded = load_xex2_image(&rebuilt).unwrap();
        assert_eq!(loaded.image, plain.image);
        // A corrupted chunk is rejected, not silently accepted.
        let mut broken = rebuilt.clone();
        let at = new_header_size + 24 + 2;
        broken[at] = 0xFF;
        broken[at + 1] = 0xFF;
        assert!(load_xex2_image(&broken).is_err());
    }

    #[test]
    fn loads_an_encrypted_and_lzx_compressed_xex2_judging_the_key_by_the_decoded_pe() {
        // Retail images are both: after decryption the payload starts with a block header, not
        // "MZ", so the key must be judged by the decompressed image.
        let plain = load_xex2_image(&valid_xex()).unwrap();
        let xex = valid_xex();
        let header = parse_xex2_header(&xex).unwrap();
        let image = xex[header.header_size as usize..header.header_size as usize + 0x2000].to_vec();
        let frame = lzx_raw_frame(&image);
        let mut block = vec![0_u8; 24];
        block.extend_from_slice(&(frame.len() as u16).to_be_bytes());
        block.extend_from_slice(&frame);
        block.extend_from_slice(&0_u16.to_be_bytes());
        let format_offset = 0x40 + 0x184 + 0x18;
        let mut rebuilt = xex[..format_offset].to_vec();
        let mut info = vec![0_u8; 36];
        info[0..4].copy_from_slice(&36_u32.to_be_bytes());
        info[4..6].copy_from_slice(&1_u16.to_be_bytes()); // normal encryption
        info[6..8].copy_from_slice(&2_u16.to_be_bytes());
        info[8..12].copy_from_slice(&0x8000_u32.to_be_bytes());
        info[12..16].copy_from_slice(&(block.len() as u32).to_be_bytes());
        rebuilt.extend_from_slice(&info);
        let new_header_size = rebuilt.len();
        put_u32_be(&mut rebuilt, 8, new_header_size as u32);
        while block.len() % 16 != 0 {
            block.push(0);
        }
        let (kek, file_key, other) = ([0x11_u8; 16], [0x5A_u8; 16], [0x22_u8; 16]);
        let mut wrapped = file_key;
        Aes128::new(&kek).encrypt_block(&mut wrapped);
        rebuilt[0x40 + 0x150..0x40 + 0x160].copy_from_slice(&wrapped);
        let cipher = Aes128::new(&file_key);
        let mut previous = [0_u8; 16];
        for chunk in block.chunks_exact_mut(16) {
            let mut plain_block: [u8; 16] = chunk.try_into().unwrap();
            for (byte, mask) in plain_block.iter_mut().zip(previous) {
                *byte ^= mask;
            }
            cipher.encrypt_block(&mut plain_block);
            chunk.copy_from_slice(&plain_block);
            previous = plain_block;
        }
        rebuilt.extend_from_slice(&block);
        assert_eq!(
            load_xex2_image_with_keys(&rebuilt, &[other]),
            Err(XexLoadError::NoMatchingEncryptionKey)
        );
        let loaded = load_xex2_image_with_keys(&rebuilt, &[other, kek]).unwrap();
        assert_eq!(loaded.image, plain.image);
    }

    #[test]
    fn import_function_descriptor_precedes_thunk_and_uses_canary_sentinel() {
        use crate::kernel::{KernelExportDescriptor, KernelModuleRegistry};
        use crate::kernel_exports::KernelExportKind;
        let mut loaded = load_xex2_image(&valid_xex()).unwrap();
        loaded.image[0x100..0x104].copy_from_slice(&1_u32.to_be_bytes());
        loaded.image[0x110..0x114].copy_from_slice(&0x0100_0001_u32.to_be_bytes());
        loaded.imports = Some(XexImportTable {
            libraries: vec![XexImportLibrary {
                name: "xboxkrnl.exe".to_owned(),
                digest: [0; 20],
                import_id: 1,
                version: 0,
                minimum_version: 0,
                records: vec![0x8200_0100, 0x8200_0110],
            }],
        });
        let registry = KernelModuleRegistry::new();
        registry.register_module("xboxkrnl.exe").unwrap();
        registry
            .register_export(
                "xboxkrnl.exe",
                KernelExportDescriptor {
                    name: "DbgBreakPoint".to_owned(),
                    ordinal: 1,
                    kind: KernelExportKind::Function,
                    syscall_id: 0x0001_0001,
                    implemented: true,
                },
            )
            .unwrap();
        let mut memory = GuestAddressSpace::new();
        let imports = loaded.map_and_resolve_into(&mut memory, &registry).unwrap();
        assert_eq!(imports.len(), 1);
        assert_eq!(imports[0].record_address, 0x8200_0110);
        assert_eq!(
            memory.read_u32_be(GuestAddress(0x8200_0100)),
            Ok(0xDEAD_C0DE)
        );
        assert_eq!(
            memory.read_u32_be(GuestAddress(0x8200_0110)),
            Ok(0x4400_0042)
        );
        assert_eq!(
            memory
                .query_region(GuestAddress(0x8200_0100))
                .unwrap()
                .permissions,
            MemoryPermissions::READ_EXECUTE
        );
    }

    #[test]
    fn runtime_process_loader_resolves_and_patches_kernel_import_thunks() {
        let mut loaded = load_xex2_image(&valid_xex()).unwrap();
        loaded.image[0x100..0x104].copy_from_slice(&0x0100_0001_u32.to_be_bytes());
        loaded.imports = Some(XexImportTable {
            libraries: vec![XexImportLibrary {
                name: "xboxkrnl.exe".to_owned(),
                digest: [0; 20],
                import_id: 1,
                version: 0,
                minimum_version: 0,
                records: vec![0x8200_0100],
            }],
        });

        let runtime = KernelRuntime::new().unwrap();
        let boot = runtime.load_xex_process(0xCAFE, &loaded).unwrap();
        assert_eq!(boot.imports.len(), 1);
        assert_eq!(boot.imports[0].ordinal, 1);
        assert_eq!(boot.imports[0].record_address, 0x8200_0100);
        assert_eq!(
            runtime
                .processes
                .read_guest_bytes(boot.process_id, GuestAddress(0x8200_0100), 8)
                .unwrap(),
            [0x44, 0x00, 0x00, 0x42, 0x4E, 0x80, 0x00, 0x20]
        );
    }

    #[test]
    fn runtime_process_loader_patches_registered_kernel_variable_import() {
        let mut loaded = load_xex2_image(&valid_xex()).unwrap();
        loaded.image[0x100..0x104].copy_from_slice(&12_u32.to_be_bytes());
        loaded.imports = Some(XexImportTable {
            libraries: vec![XexImportLibrary {
                name: "xboxkrnl.exe".to_owned(),
                digest: [0; 20],
                import_id: 1,
                version: 0,
                minimum_version: 0,
                records: vec![0x8200_0100],
            }],
        });

        let runtime = KernelRuntime::new().unwrap();
        let variable_address = runtime
            .processes
            .allocate_shared_kernel_memory(4, 4, MemoryPermissions::READ_WRITE)
            .unwrap();
        runtime
            .modules
            .register_variable_address("xboxkrnl.exe", 12, variable_address.0)
            .unwrap();

        let boot = runtime.load_xex_process(0xCAFE, &loaded).unwrap();
        assert_eq!(boot.imports.len(), 1);
        assert_eq!(boot.imports[0].ordinal, 12);
        assert_eq!(boot.imports[0].variable_address, Some(variable_address.0));
        assert_eq!(
            runtime
                .processes
                .read_guest_bytes(boot.process_id, GuestAddress(0x8200_0100), 4)
                .unwrap(),
            variable_address.0.to_be_bytes()
        );
        assert_eq!(
            runtime
                .processes
                .read_guest_bytes(boot.process_id, variable_address, 4)
                .unwrap(),
            [0; 4]
        );
    }

    #[test]
    fn process_loader_rolls_back_image_when_import_resolution_fails() {
        let mut loaded = load_xex2_image(&valid_xex()).unwrap();
        loaded.image[0x100..0x104].copy_from_slice(&0x0100_FFFF_u32.to_be_bytes());
        loaded.imports = Some(XexImportTable {
            libraries: vec![XexImportLibrary {
                name: "xboxkrnl.exe".to_owned(),
                digest: [0; 20],
                import_id: 1,
                version: 0,
                minimum_version: 0,
                records: vec![0x8200_0100],
            }],
        });

        let runtime = KernelRuntime::new().unwrap();
        assert!(runtime.load_xex_process(0xCAFE, &loaded).is_err());
        let failed_process = runtime.processes.process(1).unwrap();
        assert_eq!(
            failed_process.state,
            crate::kernel::GuestProcessState::Terminated
        );
        assert!(
            failed_process
                .address_space
                .query_region(GuestAddress(loaded.layout.load_base))
                .is_err()
        );
        assert!(failed_process.threads.is_empty());
    }

    #[test]
    fn xex_bootstrap_executes_guest_entrypoint_through_kernel_quantum() {
        use crate::cpu::PpcInterpreter;
        use crate::kernel::STATUS_NOT_SUPPORTED;

        let mut bytes = valid_xex();
        let image_offset = u32::from_be_bytes(bytes[8..12].try_into().unwrap()) as usize;
        put_u32_be(&mut bytes, image_offset + 0x1000, 0x3860_002A);
        put_u32_be(&mut bytes, image_offset + 0x1004, 0x6000_0000);

        let runtime = KernelRuntime::new().unwrap();
        let boot = runtime.load_xex_process_from_bytes(0xCAFE, &bytes).unwrap();
        let entry_point = runtime
            .processes
            .process(boot.process_id)
            .unwrap()
            .entry_point;
        let mut interpreter = PpcInterpreter::default();

        assert_eq!(
            runtime
                .run_guest_quantum(0, &mut interpreter, 2, |_, _| { Err(STATUS_NOT_SUPPORTED) })
                .unwrap(),
            Some((boot.main_thread_id, 2))
        );
        assert_eq!(interpreter.state.gpr[3], 42);
        assert_eq!(interpreter.state.pc, entry_point + 8);
        assert_eq!(
            runtime
                .scheduler
                .thread(boot.main_thread_id)
                .unwrap()
                .context
                .pc,
            entry_point + 8
        );
    }

    #[test]
    fn patches_variable_imports_with_registered_guest_addresses() {
        use crate::kernel::{KernelExportDescriptor, KernelModuleRegistry};
        use crate::kernel_exports::KernelExportKind;

        let mut loaded = load_xex2_image(&valid_xex()).unwrap();
        loaded.image[0x100..0x104].copy_from_slice(&1_u32.to_be_bytes());
        loaded.imports = Some(XexImportTable {
            libraries: vec![XexImportLibrary {
                name: "xboxkrnl.exe".to_owned(),
                digest: [0; 20],
                import_id: 1,
                version: 0,
                minimum_version: 0,
                records: vec![0x8200_0100],
            }],
        });

        let registry = KernelModuleRegistry::new();
        registry.register_module("xboxkrnl.exe").unwrap();
        registry
            .register_export(
                "xboxkrnl.exe",
                KernelExportDescriptor {
                    name: "KeDebugMonitorData".to_owned(),
                    ordinal: 1,
                    kind: KernelExportKind::Variable,
                    syscall_id: 0,
                    implemented: false,
                },
            )
            .unwrap();
        registry
            .register_variable_address("xboxkrnl.exe", 1, 0x8000_1000)
            .unwrap();

        let mut memory = GuestAddressSpace::new();
        let resolved = loaded.map_and_resolve_into(&mut memory, &registry).unwrap();

        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].ordinal, 1);
        assert_eq!(resolved[0].variable_address, Some(0x8000_1000));
        assert_eq!(
            memory.read_u32_be(GuestAddress(0x8200_0100)),
            Ok(0x8000_1000)
        );
    }

    #[test]
    fn unresolved_variable_import_fails_without_committing_image_mapping() {
        use crate::kernel::{KernelExportDescriptor, KernelModuleRegistry};
        use crate::kernel_exports::KernelExportKind;

        let mut loaded = load_xex2_image(&valid_xex()).unwrap();
        loaded.image[0x100..0x104].copy_from_slice(&1_u32.to_be_bytes());
        loaded.imports = Some(XexImportTable {
            libraries: vec![XexImportLibrary {
                name: "xboxkrnl.exe".to_owned(),
                digest: [0; 20],
                import_id: 1,
                version: 0,
                minimum_version: 0,
                records: vec![0x8200_0100],
            }],
        });

        let registry = KernelModuleRegistry::new();
        registry.register_module("xboxkrnl.exe").unwrap();
        registry
            .register_export(
                "xboxkrnl.exe",
                KernelExportDescriptor {
                    name: "KeDebugMonitorData".to_owned(),
                    ordinal: 1,
                    kind: KernelExportKind::Variable,
                    syscall_id: 0,
                    implemented: false,
                },
            )
            .unwrap();

        let mut memory = GuestAddressSpace::new();
        assert_eq!(
            loaded.map_and_resolve_into(&mut memory, &registry),
            Err(XexLoadError::Kernel(
                crate::kernel::KernelError::ExportNotFound
            ))
        );
        assert!(memory.query_region(GuestAddress(0x8200_0000)).is_err());
    }

    #[test]
    fn maps_and_patches_kernel_function_import_thunks_transactionally() {
        use crate::imports::{XexImportLibrary, XexImportTable};
        use crate::kernel::{KernelExportDescriptor, KernelModuleRegistry};
        use crate::kernel_exports::KernelExportKind;

        let mut loaded = load_xex2_image(&valid_xex()).unwrap();
        loaded.image[0x100..0x104].copy_from_slice(&0x0100_0001_u32.to_be_bytes());
        loaded.imports = Some(XexImportTable {
            libraries: vec![XexImportLibrary {
                name: "xboxkrnl.exe".to_owned(),
                digest: [0; 20],
                import_id: 1,
                version: 0,
                minimum_version: 0,
                records: vec![0x8200_0100],
            }],
        });

        let registry = KernelModuleRegistry::new();
        registry.register_module("xboxkrnl.exe").unwrap();
        registry
            .register_export(
                "xboxkrnl.exe",
                KernelExportDescriptor {
                    name: "DbgBreakPoint".to_owned(),
                    ordinal: 1,
                    kind: KernelExportKind::Function,
                    syscall_id: 0x0001_0001,
                    implemented: true,
                },
            )
            .unwrap();

        let mut memory = GuestAddressSpace::new();
        let resolved = loaded.map_and_resolve_into(&mut memory, &registry).unwrap();

        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].library_name, "xboxkrnl.exe");
        assert_eq!(resolved[0].ordinal, 1);
        assert_eq!(resolved[0].record_address, 0x8200_0100);
        assert_eq!(resolved[0].syscall_id, 0x0001_0001);
        assert!(resolved[0].implemented);
        assert_eq!(resolved[0].variable_address, None);
        assert_eq!(
            memory.read_u32_be(GuestAddress(0x8200_0100)),
            Ok(0x4400_0042)
        );
        assert_eq!(
            memory.read_u32_be(GuestAddress(0x8200_0104)),
            Ok(0x4E80_0020)
        );
        assert_eq!(
            memory
                .query_region(GuestAddress(0x8200_0100))
                .unwrap()
                .permissions,
            MemoryPermissions::READ_EXECUTE
        );
    }

    #[test]
    fn integrated_synthetic_xex_boot_syscall_exception_and_shutdown() {
        use crate::cpu::{PPC_DATA_STORAGE_VECTOR, PpcInterpreter};
        use crate::kernel::{
            GuestProcessState, GuestThreadState, STATUS_NOT_SUPPORTED, STATUS_SUCCESS,
        };

        // One legally synthetic XEX enters through the real byte parser,
        // maps the PPC image, creates a process and runnable main thread.
        let mut bytes = valid_xex();
        let image_offset = u32::from_be_bytes(bytes[8..12].try_into().unwrap()) as usize;
        put_u32_be(&mut bytes, image_offset + 0x1000, 0x3860_002A); // li r3,42
        put_u32_be(&mut bytes, image_offset + 0x1004, 0x4400_0002); // sc LEV=0
        put_u32_be(&mut bytes, image_offset + 0x1008, 0x8064_0000); // lwz r3,0(r4)

        let runtime = KernelRuntime::new().unwrap();
        let boot = runtime.load_xex_process_from_bytes(0xCAFE, &bytes).unwrap();
        let entry = runtime
            .processes
            .process(boot.process_id)
            .unwrap()
            .entry_point;
        assert_eq!(entry, 0x8200_1000);
        assert_eq!(
            runtime.processes.thread_owner(boot.main_thread_id),
            Some(boot.process_id)
        );

        let syscall = runtime
            .modules
            .resolve(
                "xboxkrnl.exe",
                &crate::kernel::KernelImportSymbol::Name("KeQueryPerformanceFrequency".to_owned()),
            )
            .unwrap()
            .syscall_id;
        let mut interpreter = PpcInterpreter::default();
        let first = runtime
            .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
            .unwrap();
        assert_eq!(first, Some((boot.main_thread_id, 1)));
        assert_eq!(interpreter.state.gpr[3], 42);
        assert_eq!(
            runtime
                .scheduler
                .load_context(boot.main_thread_id)
                .unwrap()
                .pc,
            entry + 4
        );

        // The same thread executes a kernel syscall via the PPC trap bridge.
        let syscall_quantum = runtime
            .run_guest_quantum(0, &mut interpreter, 1, |pc, level| {
                assert_eq!((pc, level), (entry + 4, 0));
                Ok(syscall)
            })
            .unwrap();
        assert_eq!(syscall_quantum, Some((boot.main_thread_id, 1)));
        assert_eq!(interpreter.state.pc, entry + 8);
        let expected_frequency = 50_000_000;
        assert_eq!(interpreter.state.gpr[3], expected_frequency);

        // Attempt to read unmapped guest address zero. The CPU must preserve
        // SRR0 and route the fault to the architectural data-storage vector.
        let fault_quantum = runtime
            .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
            .unwrap();
        assert_eq!(fault_quantum, Some((boot.main_thread_id, 1)));
        assert_eq!(interpreter.state.pc, PPC_DATA_STORAGE_VECTOR);
        assert_eq!(interpreter.state.srr0, u64::from(entry + 8));
        assert_eq!(
            runtime
                .scheduler
                .load_context(boot.main_thread_id)
                .unwrap()
                .pc,
            PPC_DATA_STORAGE_VECTOR
        );

        runtime
            .terminate_thread(boot.main_thread_id, STATUS_SUCCESS)
            .unwrap();
        assert_eq!(
            runtime.scheduler.thread(boot.main_thread_id).unwrap().state,
            GuestThreadState::Terminated
        );
        runtime
            .terminate_process(boot.process_id, STATUS_SUCCESS)
            .unwrap();
        let exited = runtime.processes.process(boot.process_id).unwrap();
        assert_eq!(exited.state, GuestProcessState::Terminated);
        assert_eq!(exited.exit_status, Some(STATUS_SUCCESS));
        assert!(exited.threads.is_empty());
    }

    #[test]
    fn integrated_xex_import_thunk_branches_into_kernel_syscall() {
        use crate::cpu::PpcInterpreter;
        use crate::kernel::{KernelImportSymbol, STATUS_NOT_SUPPORTED};

        let runtime = KernelRuntime::new().unwrap();
        let export = runtime
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeQueryPerformanceFrequency".to_owned()),
            )
            .unwrap();
        let mut image = load_xex2_image(&valid_xex()).unwrap();

        // The executable calls an import thunk using BL so LR carries
        // the return site required by the Xenon LEV=2 ABI.
        // The image mapper must patch the thunk before any guest execution.
        let delta = 0x8200_0100_i64 - 0x8200_1000_i64;
        let branch = 0x4800_0001_u32 | ((delta as i32 as u32) & 0x03FF_FFFC);
        image.image[0x1000..0x1004].copy_from_slice(&branch.to_be_bytes());
        let record = 0x0100_0000_u32 | u32::from(export.ordinal);
        image.image[0x100..0x104].copy_from_slice(&record.to_be_bytes());
        image.imports = Some(XexImportTable {
            libraries: vec![XexImportLibrary {
                name: "xboxkrnl.exe".to_owned(),
                digest: [0; 20],
                import_id: 1,
                version: 0,
                minimum_version: 0,
                records: vec![0x8200_0100],
            }],
        });

        let boot = runtime.load_xex_process(0xCAFE, &image).unwrap();
        assert_eq!(boot.imports.len(), 1);
        assert_eq!(boot.imports[0].ordinal, export.ordinal);
        assert_eq!(
            runtime
                .processes
                .read_guest_bytes(boot.process_id, GuestAddress(0x8200_0100), 8)
                .unwrap(),
            [0x44, 0x00, 0x00, 0x42, 0x4E, 0x80, 0x00, 0x20]
        );

        let mut cpu = PpcInterpreter::default();
        assert_eq!(
            runtime
                .run_guest_quantum(0, &mut cpu, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .unwrap(),
            Some((boot.main_thread_id, 1))
        );
        assert_eq!(cpu.state.pc, 0x8200_0100);
        assert_eq!(
            runtime
                .run_guest_quantum(0, &mut cpu, 1, |pc, level| {
                    assert_eq!((pc, level), (0x8200_0100, 2));
                    Ok(export.syscall_id)
                })
                .unwrap(),
            Some((boot.main_thread_id, 1))
        );
        let expected_frequency = 50_000_000;
        assert_eq!(cpu.state.gpr[3], expected_frequency);
        assert_eq!(cpu.state.pc, 0x8200_1004);

        runtime
            .terminate_process(boot.process_id, crate::kernel::STATUS_SUCCESS)
            .unwrap();
        assert_eq!(
            runtime.processes.process(boot.process_id).unwrap().state,
            crate::kernel::GuestProcessState::Terminated
        );
    }

    #[test]
    fn synthetic_title_single_process_imports_syscalls_fault_apc_and_shutdown() {
        use crate::cpu::{PPC_DATA_STORAGE_VECTOR, PpcInterpreter};
        use crate::kernel::{
            GuestProcessState, GuestThreadState, KernelApc, KernelImportSymbol,
            STATUS_NOT_SUPPORTED, STATUS_SUCCESS,
        };
        use crate::kernel_abi::{
            GUEST_APC_SIZE, GUEST_KPCR_SIZE, GuestApc, GuestKpcr, GuestListEntry, GuestObjectType,
        };

        let runtime = KernelRuntime::new().unwrap();
        let export = runtime
            .modules
            .resolve(
                "xboxkrnl.exe",
                &KernelImportSymbol::Name("KeQueryPerformanceFrequency".to_owned()),
            )
            .unwrap();
        let mut image = load_xex2_image(&valid_xex()).unwrap();
        let entry = image.layout.entry_point;
        let thunk = image.layout.load_base + 0x100;
        let delta = i64::from(thunk) - i64::from(entry);
        let call = 0x4800_0001_u32 | ((delta as i32 as u32) & 0x03FF_FFFC);
        for (offset, opcode) in [
            (0x1000, call),        // bl xboxkrnl thunk
            (0x1004, 0x3860_002A), // li r3,42
            (0x1008, 0x4400_0002), // sc LEV=0
            (0x100C, 0x8064_0000), // lwz r3,0(r4): data storage fault
            (0x1040, 0x4E80_0020), // APC rundown: blr
        ] {
            image.image[offset..offset + 4].copy_from_slice(&opcode.to_be_bytes());
        }
        image.image[0x100..0x104]
            .copy_from_slice(&(0x0100_0000_u32 | u32::from(export.ordinal)).to_be_bytes());
        image.imports = Some(XexImportTable {
            libraries: vec![XexImportLibrary {
                name: "xboxkrnl.exe".to_owned(),
                digest: [0; 20],
                import_id: 1,
                version: 0,
                minimum_version: 0,
                records: vec![thunk],
            }],
        });

        let boot = runtime.load_xex_process(0xCAFE, &image).unwrap();
        let thread_id = boot.main_thread_id;
        let process_id = boot.process_id;
        assert_eq!(boot.imports.len(), 1);
        assert_eq!(boot.imports[0].ordinal, export.ordinal);
        assert_eq!(
            runtime
                .processes
                .read_guest_bytes(process_id, GuestAddress(thunk), 8)
                .unwrap(),
            [0x44, 0x00, 0x00, 0x42, 0x4E, 0x80, 0x00, 0x20]
        );

        let mut cpu = PpcInterpreter::default();
        let step = |cpu: &mut PpcInterpreter,
                    resolver: &mut dyn FnMut(u32, u8) -> Result<u32, i32>| {
            runtime.run_guest_quantum(0, cpu, 1, resolver).unwrap()
        };
        let mut unsupported = |_: u32, _: u8| Err(STATUS_NOT_SUPPORTED);
        assert_eq!(step(&mut cpu, &mut unsupported), Some((thread_id, 1)));
        assert_eq!(cpu.state.pc, thunk);
        assert_eq!(cpu.state.lr as u32, entry + 4);
        let mut thunk_resolver = |pc, lev| {
            assert_eq!((pc, lev), (thunk, 2));
            Ok(export.syscall_id)
        };
        assert_eq!(step(&mut cpu, &mut thunk_resolver), Some((thread_id, 1)));
        assert_eq!(cpu.state.pc, entry + 4);
        let expected_frequency = 50_000_000_u64;
        assert_eq!(cpu.state.gpr[3], expected_frequency);

        assert_eq!(step(&mut cpu, &mut unsupported), Some((thread_id, 1)));
        assert_eq!(cpu.state.gpr[3], 42);
        assert_eq!(cpu.state.pc, entry + 8);
        let mut level_zero = |pc, lev| {
            assert_eq!((pc, lev), (entry + 8, 0));
            Ok(export.syscall_id)
        };
        assert_eq!(step(&mut cpu, &mut level_zero), Some((thread_id, 1)));
        assert_eq!(cpu.state.pc, entry + 12);
        assert_eq!(cpu.state.gpr[3], expected_frequency);
        assert_eq!(step(&mut cpu, &mut unsupported), Some((thread_id, 1)));
        assert_eq!(cpu.state.pc, PPC_DATA_STORAGE_VECTOR);
        assert_eq!(cpu.state.srr0, u64::from(entry + 12));
        assert_eq!(cpu.state.dar, 0);

        // The APC is registered in the SAME process after its guest code
        // faults. The process must execute the guest rundown callback before
        // detaching the thread and marking itself terminated.
        let kpcr_addr = runtime.scheduler.load_context(thread_id).unwrap().gpr[13] as u32;
        let kpcr_bytes = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(kpcr_addr), GUEST_KPCR_SIZE)
            .unwrap();
        let thread_address = GuestKpcr::decode(&kpcr_bytes).unwrap().current_thread();
        assert_ne!(thread_address, 0);
        let apc_address = runtime
            .processes
            .allocate_memory(
                process_id,
                None,
                GUEST_APC_SIZE,
                0x100,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap()
            .0;
        let list = apc_address + 8;
        let guest_apc = GuestApc {
            object_type: GuestObjectType::Apc as u16,
            processor_mode: 1,
            enqueued: 1,
            thread: thread_address,
            list_entry: GuestListEntry {
                forward: list,
                backward: list,
            },
            kernel_routine: 0,
            rundown_routine: entry + 0x40,
            normal_routine: 0,
            normal_context: 0,
            argument1: 0,
            argument2: 0,
        };
        runtime
            .processes
            .write_guest_bytes(process_id, GuestAddress(apc_address), &guest_apc.encode())
            .unwrap();
        assert_eq!(
            runtime.scheduler.insert_apc(KernelApc {
                apc_address,
                thread_id,
                kernel_routine: 0,
                rundown_routine: entry + 0x40,
                normal_routine: 0,
                normal_context: 0,
                argument1: 0,
                argument2: 0,
                processor_mode: 1,
            }),
            Ok(true)
        );
        runtime
            .terminate_process(process_id, STATUS_SUCCESS)
            .unwrap();
        assert_eq!(
            runtime.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Ready
        );
        assert_eq!(step(&mut cpu, &mut unsupported), Some((thread_id, 1)));
        assert_eq!(cpu.state.pc, entry + 0x40);
        assert_eq!(step(&mut cpu, &mut unsupported), Some((thread_id, 1)));
        // One quantum restores the caller frame and the following quantum
        // completes the pending termination.
        for _ in 0..4 {
            if runtime.scheduler.thread(thread_id).unwrap().state == GuestThreadState::Terminated {
                break;
            }
            step(&mut cpu, &mut unsupported);
        }
        assert_eq!(
            runtime.scheduler.thread(thread_id).unwrap().state,
            GuestThreadState::Terminated
        );
        assert_eq!(runtime.scheduler.pending_apc_count(thread_id), Ok(0));
        let cleared = runtime
            .processes
            .read_guest_bytes(process_id, GuestAddress(apc_address), GUEST_APC_SIZE)
            .unwrap();
        let cleared = GuestApc::decode(&cleared).unwrap();
        assert_eq!(cleared.enqueued, 0);
        assert_eq!(cleared.list_entry.forward, list);
        assert_eq!(cleared.list_entry.backward, list);
        let exited = runtime.processes.process(process_id).unwrap();
        assert_eq!(exited.state, GuestProcessState::Terminated);
        assert_eq!(exited.exit_status, Some(STATUS_SUCCESS));
        assert!(exited.threads.is_empty());
    }
}
