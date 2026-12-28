//! Sources of candidates to import. A provider only lists files that are already on this
//! computer; the manager does the importing.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::format::{self, Format, Identity};
use crate::queue::ImportRequest;
use crate::storage::absolute;
use crate::{Error, Result};

const MAX_SCAN_DEPTH: usize = 16;
const MANIFEST_VERSION: u32 = 1;

pub trait ContentProvider {
    fn name(&self) -> &str;
    fn list(&self) -> Result<Listing>;
}

#[derive(Debug, Default)]
pub struct Listing {
    pub candidates: Vec<Candidate>,
    /// Files that looked like content but could not be used.
    pub problems: Vec<Problem>,
}

#[derive(Debug)]
pub struct Candidate {
    pub request: ImportRequest,
    pub identity: Identity,
}

#[derive(Clone, Debug, Serialize)]
pub struct Problem {
    pub path: PathBuf,
    pub code: &'static str,
    pub message: String,
}

impl Listing {
    fn add(&mut self, request: ImportRequest, skip_unknown: bool) {
        match format::identify(&request.path) {
            Ok(identity) => self.candidates.push(Candidate { request, identity }),
            Err(Error::UnknownFormat(_)) if skip_unknown => {}
            Err(error) => self.problems.push(Problem {
                path: request.path,
                code: error.code(),
                message: error.to_string(),
            }),
        }
    }
}

/// Every game under a folder. Links are not followed.
pub struct FolderProvider {
    root: PathBuf,
    exclude: Option<PathBuf>,
}

impl FolderProvider {
    pub fn new(root: &Path) -> Result<Self> {
        Ok(Self {
            root: absolute(root)?,
            exclude: None,
        })
    }

    /// Skips a folder, such as the library itself.
    pub fn excluding(mut self, path: &Path) -> Self {
        self.exclude = Some(path.to_owned());
        self
    }

    fn walk(&self, directory: &Path, depth: usize, listing: &mut Listing) -> Result<()> {
        if self.exclude.as_deref() == Some(directory) || depth > MAX_SCAN_DEPTH {
            return Ok(());
        }
        let on_error = |e| Error::io(directory, e);
        let mut entries = fs::read_dir(directory)
            .map_err(on_error)?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(on_error)?;
        entries.sort_by_key(std::fs::DirEntry::file_name);

        // An extracted game is one item, not one per file.
        if let Some(executable) = entries
            .iter()
            .find(|entry| entry.file_name().eq_ignore_ascii_case("default.xex"))
        {
            let mut request = ImportRequest::new(executable.path());
            request.mode = crate::queue::ImportMode::Reference;
            listing.add(request, false);
            return Ok(());
        }
        for entry in entries {
            let path = entry.path();
            let kind = entry.file_type().map_err(on_error)?;
            if kind.is_file() {
                listing.add(ImportRequest::new(path), true);
            } else if kind.is_dir() {
                let is_package_data = path.extension().is_some_and(|e| e == "data")
                    && path.with_extension("").is_file();
                if !is_package_data && let Err(error) = self.walk(&path, depth + 1, listing) {
                    listing.problems.push(Problem {
                        path,
                        code: error.code(),
                        message: error.to_string(),
                    });
                }
            }
        }
        Ok(())
    }
}

impl ContentProvider for FolderProvider {
    fn name(&self) -> &str {
        "folder"
    }

    fn list(&self) -> Result<Listing> {
        let mut listing = Listing::default();
        self.walk(&self.root, 0, &mut listing)?;
        // A loose XEX without its game folder is not something to import from a scan.
        listing.candidates.retain(|candidate| {
            candidate.identity.format != Format::Xex
                || candidate.request.mode == crate::queue::ImportMode::Reference
        });
        Ok(listing)
    }
}

/// A JSON file describing games already on disk. Relative paths start at the manifest's folder.
pub struct ManifestProvider {
    requests: Vec<ImportRequest>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    games: Vec<ImportRequest>,
}

impl ManifestProvider {
    pub fn load(path: &Path) -> Result<Self> {
        let path = absolute(path)?;
        let bytes = fs::read(&path).map_err(|e| Error::io(&path, e))?;
        let manifest: Manifest = serde_json::from_slice(&bytes)
            .map_err(|e| Error::InvalidRequest(format!("{}: {e}", path.display())))?;
        if manifest.version != MANIFEST_VERSION {
            return Err(Error::UnsupportedVersion(format!(
                "manifest version {}",
                manifest.version
            )));
        }
        let folder = path.parent().unwrap_or(&path);
        let requests = manifest
            .games
            .into_iter()
            .map(|mut request| {
                if request.path.to_string_lossy().contains("://") {
                    return Err(Error::InvalidRequest(format!(
                        "{} is an address; the manifest only takes local files",
                        request.path.display()
                    )));
                }
                request.path = absolute(&folder.join(&request.path))?;
                Ok(request)
            })
            .collect::<Result<_>>()?;
        Ok(Self { requests })
    }
}

impl ContentProvider for ManifestProvider {
    fn name(&self) -> &str {
        "manifest"
    }

    fn list(&self) -> Result<Listing> {
        let mut listing = Listing::default();
        for request in &self.requests {
            listing.add(request.clone(), false);
        }
        Ok(listing)
    }
}
