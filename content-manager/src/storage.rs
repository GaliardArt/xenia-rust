//! Library layout on disk and every operation that touches game files.
//!
//! ```text
//! <library>/
//!   catalog.json  queue.json  library.lock
//!   icons/<id>.png
//!   games/<title id>/<title>-<id>/game.iso | package [+ package.data/Data0000...]
//!   .staging/<job>/      copies in progress; moved to games/ only once complete
//! ```

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use crate::format::{Format, Identity};
use crate::{Error, Result};

const CHUNK: usize = 1024 * 1024;

/// Told how many more bytes were processed; an error stops the operation.
pub type Progress<'a> = dyn FnMut(u64) -> Result<()> + 'a;

#[derive(Clone, Debug)]
pub struct Layout {
    pub root: PathBuf,
}

impl Layout {
    pub fn create(root: &Path) -> Result<Self> {
        let layout = Self {
            root: absolute(root)?,
        };
        for directory in [layout.games(), layout.icons(), layout.staging_root()] {
            create_dir(&directory)?;
        }
        Ok(layout)
    }

    pub fn catalog(&self) -> PathBuf {
        self.root.join("catalog.json")
    }

    pub fn queue(&self) -> PathBuf {
        self.root.join("queue.json")
    }

    pub fn lock(&self) -> PathBuf {
        self.root.join("library.lock")
    }

    pub fn games(&self) -> PathBuf {
        self.root.join("games")
    }

    fn icons(&self) -> PathBuf {
        self.root.join("icons")
    }

    pub fn icon(&self, id: &str) -> PathBuf {
        self.icons().join(format!("{id}.png"))
    }

    pub fn staging_root(&self) -> PathBuf {
        self.root.join(".staging")
    }

    pub fn staging(&self, job: u64) -> PathBuf {
        self.staging_root().join(job.to_string())
    }

    /// Location of a managed game, or an error if the catalog was edited to point elsewhere.
    pub fn managed(&self, relative: &str) -> Result<PathBuf> {
        let path = Path::new(relative);
        let plain = path.components().all(|c| matches!(c, Component::Normal(_)));
        if !plain || path.components().count() != 2 {
            return Err(Error::Malformed(format!(
                "invalid library path in the catalog: {relative}"
            )));
        }
        Ok(self.games().join(path))
    }
}

/// Absolute path without resolving links (and without `\\?\` prefixes on Windows).
pub fn absolute(path: &Path) -> Result<PathBuf> {
    std::path::absolute(path).map_err(|e| Error::io(path, e))
}

/// Folder of a managed game relative to `games/`, always `/`-separated.
pub fn managed_name(title_id: Option<&str>, title: &str, id: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "game" } else { slug };
    format!("{}/{slug}-{id}", title_id.unwrap_or("unknown"))
}

/// Name of the main file inside a managed game folder.
pub fn main_file(format: Format) -> &'static str {
    match format {
        Format::Iso => "game.iso",
        Format::Stfs | Format::God => "package",
        Format::Xex => "default.xex",
    }
}

/// SHA-256 of the files read one after the other; for a single file, its ordinary SHA-256.
pub fn hash_files(files: &[PathBuf], progress: &mut Progress) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; CHUNK];
    for path in files {
        let mut file = File::open(path).map_err(|e| Error::io(path, e))?;
        loop {
            let read = fill(&mut file, &mut buffer).map_err(|e| Error::io(path, e))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            progress(read as u64)?;
        }
    }
    Ok(hex(&hasher.finalize()))
}

/// Copies the content to `staging` and returns its SHA-256. If an earlier attempt left files
/// there, the part that still matches the source is kept and only the rest is written.
pub fn copy_to_staging(
    identity: &Identity,
    staging: &Path,
    progress: &mut Progress,
) -> Result<String> {
    let before = fingerprint(&identity.files)?;
    let mut hasher = Sha256::new();
    let main = main_file(identity.format);
    for (index, source) in identity.files.iter().enumerate() {
        let target = if index == 0 {
            staging.join(main)
        } else {
            staging
                .join(format!("{main}.data"))
                .join(source.file_name().unwrap_or_default())
        };
        create_dir(target.parent().unwrap_or(staging))?;
        copy_file(source, &target, &mut hasher, progress)?;
    }
    if fingerprint(&identity.files)? != before {
        return Err(Error::Conflict("the source changed during the copy".into()));
    }
    Ok(hex(&hasher.finalize()))
}

fn copy_file(
    source: &Path,
    target: &Path,
    hasher: &mut Sha256,
    progress: &mut Progress,
) -> Result<()> {
    let mut input = File::open(source).map_err(|e| Error::io(source, e))?;
    let on_target = |e| Error::io(target, e);
    let mut output = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(target)
        .map_err(on_target)?;
    let mut buffer = vec![0; CHUNK];
    let mut existing = vec![0; CHUNK];
    let mut position = 0_u64;
    let mut resuming = true;
    loop {
        let read = fill(&mut input, &mut buffer).map_err(|e| Error::io(source, e))?;
        if resuming {
            let kept = fill(&mut output, &mut existing[..read]).map_err(on_target)?;
            if read == 0 || kept != read || existing[..read] != buffer[..read] {
                resuming = false;
                output
                    .set_len(position)
                    .and_then(|()| output.seek(SeekFrom::Start(position)))
                    .map_err(on_target)?;
            }
        }
        if read == 0 {
            break;
        }
        if !resuming {
            output.write_all(&buffer[..read]).map_err(on_target)?;
        }
        hasher.update(&buffer[..read]);
        position += read as u64;
        progress(read as u64)?;
    }
    output.sync_all().map_err(on_target)
}

/// Moves a finished copy into the library. Never replaces anything: if the destination already
/// exists it must hold exactly the same content (an import interrupted right before the catalog
/// was saved), otherwise it is a conflict.
pub fn publish(staging: &Path, target: &Path, identity: &Identity, sha256: &str) -> Result<()> {
    if target.exists() {
        let main = target.join(main_file(identity.format));
        let same = crate::format::identify(&main)
            .and_then(|found| hash_files(&found.files, &mut |_| Ok(())))
            .is_ok_and(|found| found == sha256);
        if !same {
            return Err(Error::Conflict(format!(
                "{} already exists with other content",
                target.display()
            )));
        }
        return remove_dir(staging);
    }
    let parent = target.parent().unwrap_or(target);
    create_dir(parent)?;
    fs::rename(staging, target).map_err(|e| Error::io(target, e))?;
    sync_dir(parent);
    Ok(())
}

pub fn available_space(path: &Path) -> Option<u64> {
    fs4::available_space(path).ok()
}

/// Sizes and modification times, to notice a source that is changing.
pub fn fingerprint(files: &[PathBuf]) -> Result<Vec<(u64, Option<SystemTime>)>> {
    files
        .iter()
        .map(|path| {
            let metadata = fs::metadata(path).map_err(|e| Error::io(path, e))?;
            Ok((metadata.len(), metadata.modified().ok()))
        })
        .collect()
}

pub fn create_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(|e| Error::io(path, e))
}

/// Removes a folder; one that does not exist is fine.
pub fn remove_dir(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::io(path, e)),
        _ => Ok(()),
    }
}

/// Replaces `path` so that a crash leaves either the old or the new contents, never a mix.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension("tmp");
    let write = || {
        let mut file = File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    };
    write().map_err(|e| Error::io(path, e))?;
    if let Some(parent) = path.parent() {
        sync_dir(parent);
    }
    Ok(())
}

pub fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| Error::Malformed(format!("{}: {e}", path.display())))?;
    write_atomic(path, &bytes)
}

/// `None` if the file does not exist. A damaged file is an error, so it is never overwritten
/// with an empty one.
pub fn load_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let bytes = match fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        other => other.map_err(|e| Error::io(path, e))?,
    };
    #[derive(serde::Deserialize)]
    struct Version {
        schema_version: u32,
    }
    let malformed = |e| Error::Malformed(format!("{}: {e}", path.display()));
    let version: Version = serde_json::from_slice(&bytes).map_err(malformed)?;
    if version.schema_version != crate::catalog::SCHEMA_VERSION {
        return Err(Error::UnsupportedVersion(format!(
            "{} uses schema {}",
            path.display(),
            version.schema_version
        )));
    }
    serde_json::from_slice(&bytes).map(Some).map_err(malformed)
}

/// Makes a rename survive a power loss. Best effort: Windows cannot sync a directory.
fn sync_dir(path: &Path) {
    #[cfg(unix)]
    let _ = File::open(path).and_then(|directory| directory.sync_all());
    #[cfg(not(unix))]
    let _ = path;
}

/// Reads until the buffer is full or the file ends.
fn fill(file: &mut File, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buffer.len() {
        match file.read(&mut buffer[total..]) {
            Ok(0) => break,
            Ok(read) => total += read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
