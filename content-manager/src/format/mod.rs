//! Recognizes content by what is in the file, never by its extension. Only headers and
//! directory tables are read; every offset is checked against the file size.

pub mod package;
pub mod xex;
pub mod xiso;

use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// Disc image (XISO / GDFX).
    Iso,
    /// Single-file package (`LIVE`, `PIRS`, `CON `).
    Stfs,
    /// Games on Demand: a header file plus a `<name>.data` folder.
    God,
    /// `default.xex` of an extracted game; its folder holds the rest of the files.
    Xex,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentKind {
    Game,
    Demo,
    Dlc,
    TitleUpdate,
    SaveGame,
    Other,
}

/// Whether the Core on `rust-rewrite` has a reader for the content. It says nothing about
/// whether the game itself runs well.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoreSupport {
    Supported,
    UnsupportedFormat,
    NotATitle,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ExecutionInfo {
    pub media_id: u32,
    pub title_id: u32,
    pub disc_number: u8,
    pub disc_count: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Identity {
    pub format: Format,
    pub kind: ContentKind,
    /// Name stored in the content; disc images and executables do not carry a readable one.
    pub title: Option<String>,
    pub execution: ExecutionInfo,
    /// PNG stored in the content.
    pub icon: Option<Vec<u8>>,
    /// Every file that makes up the content, main file first.
    pub files: Vec<PathBuf>,
    pub size: u64,
}

impl Identity {
    pub fn core_support(&self) -> CoreSupport {
        core_support(self.kind, self.format)
    }
}

pub fn core_support(kind: ContentKind, format: Format) -> CoreSupport {
    match (kind, format) {
        (ContentKind::Game | ContentKind::Demo, Format::God) => CoreSupport::UnsupportedFormat,
        (ContentKind::Game | ContentKind::Demo, _) => CoreSupport::Supported,
        _ => CoreSupport::NotATitle,
    }
}

pub fn title_id_text(id: u32) -> Option<String> {
    (id != 0).then(|| format!("{id:08X}"))
}

/// Identifies the content at `path` and checks its structure.
pub fn identify(path: &Path) -> Result<Identity> {
    let metadata = fs::metadata(path).map_err(|e| Error::io(path, e))?;
    if !metadata.is_file() {
        return Err(Error::UnknownFormat(format!(
            "{} is not a file",
            path.display()
        )));
    }
    let size = metadata.len();
    let mut reader = BufReader::new(File::open(path).map_err(|e| Error::io(path, e))?);
    let magic = if size >= 4 {
        array::<4, _>(&mut reader, 0)?
    } else {
        [0; 4]
    };
    match &magic {
        b"LIVE" | b"PIRS" | b"CON " => package::identify(&mut reader, path, size),
        b"XEX2" => Ok(Identity {
            format: Format::Xex,
            kind: ContentKind::Game,
            title: None,
            execution: xex::execution_info(&mut reader, 0, size)?,
            icon: None,
            files: vec![path.to_owned()],
            size,
        }),
        _ => {
            let image = xiso::Xiso::open(&mut reader, size)?;
            let Some((offset, length)) = image.find_root_file("default.xex") else {
                return Err(if image.find_root_file("default.xbe").is_some() {
                    Error::UnknownFormat("original Xbox disc, not Xbox 360".into())
                } else {
                    Error::Malformed("the disc image has no default.xex".into())
                });
            };
            Ok(Identity {
                format: Format::Iso,
                kind: ContentKind::Game,
                title: None,
                execution: xex::execution_info(&mut reader, offset, length)?,
                icon: None,
                files: vec![path.to_owned()],
                size,
            })
        }
    }
}

fn bytes_at<R: Read + Seek>(reader: &mut R, at: u64, out: &mut [u8]) -> Result<()> {
    reader
        .seek(SeekFrom::Start(at))
        .and_then(|_| reader.read_exact(out))
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::UnexpectedEof => Error::Malformed("the file is truncated".into()),
            _ => Error::io("content", e),
        })
}

fn array<const N: usize, R: Read + Seek>(reader: &mut R, at: u64) -> Result<[u8; N]> {
    let mut out = [0; N];
    bytes_at(reader, at, &mut out)?;
    Ok(out)
}

fn be32<R: Read + Seek>(reader: &mut R, at: u64) -> Result<u32> {
    Ok(u32::from_be_bytes(array(reader, at)?))
}
