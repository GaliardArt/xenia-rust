use std::io;
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("unrecognized format: {0}")]
    UnknownFormat(String),
    #[error("malformed content: {0}")]
    Malformed(String),
    #[error("integrity check failed: {0}")]
    Integrity(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("already in the library as {0}")]
    Duplicate(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("not enough disk space: {needed} bytes needed, {available} available")]
    DiskSpace { needed: u64, available: u64 },
    #[error("the library is in use by another process")]
    LibraryLocked,
    #[error("the Core cannot run this content: {0}")]
    NotLaunchable(String),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("unsupported version: {0}")]
    UnsupportedVersion(String),
    /// A job was paused, cancelled or stopped by shutdown; not a failure.
    #[error("interrupted")]
    Interrupted,
}

impl Error {
    pub fn io(path: impl AsRef<Path>, source: io::Error) -> Self {
        if source.kind() == io::ErrorKind::NotFound {
            return Self::NotFound(path.as_ref().display().to_string());
        }
        Self::Io {
            path: path.as_ref().to_owned(),
            source,
        }
    }

    /// Stable identifier used by the API; messages may change, codes may not.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "io",
            Self::UnknownFormat(_) => "unknown_format",
            Self::Malformed(_) => "malformed",
            Self::Integrity(_) => "integrity",
            Self::NotFound(_) => "not_found",
            Self::Duplicate(_) => "duplicate",
            Self::Conflict(_) => "conflict",
            Self::DiskSpace { .. } => "disk_space",
            Self::LibraryLocked => "library_locked",
            Self::NotLaunchable(_) => "not_launchable",
            Self::InvalidRequest(_) => "invalid_request",
            Self::UnsupportedVersion(_) => "unsupported_version",
            Self::Interrupted => "interrupted",
        }
    }
}
