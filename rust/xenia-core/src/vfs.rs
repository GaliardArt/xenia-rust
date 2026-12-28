//! Deterministic, sandboxed guest NT filesystem foundation.
//!
//! This is not a host filesystem mount: file contents live in process-owned
//! guest-emulator state, or are ranges of a file the host opened for the title
//! (its disc image), which are read-only. Unrecognized Xbox device paths do not
//! grant host filesystem access.
use std::collections::HashMap;
use std::fs::File;
use std::sync::{Arc, Mutex};

use crate::file_reads::Range;
use crate::kernel::{NtStatus, STATUS_INVALID_HANDLE, STATUS_INVALID_PARAMETER};

const STATUS_OBJECT_NAME_INVALID: NtStatus = 0xC000_0033u32 as i32;
const STATUS_OBJECT_NAME_NOT_FOUND: NtStatus = 0xC000_0034u32 as i32;
const STATUS_OBJECT_PATH_NOT_FOUND: NtStatus = 0xC000_003Au32 as i32;
const STATUS_SHARING_VIOLATION: NtStatus = 0xC000_0043u32 as i32;
const STATUS_OBJECT_NAME_COLLISION: NtStatus = 0xC000_0035u32 as i32;
const STATUS_ACCESS_DENIED: NtStatus = 0xC000_0022u32 as i32;
pub(crate) const STATUS_UNEXPECTED_IO_ERROR: NtStatus = 0xC000_00E9u32 as i32;
const STATUS_END_OF_FILE: NtStatus = 0xC000_0011u32 as i32;
pub(crate) const STATUS_NO_MORE_FILES: NtStatus = 0x8000_0006u32 as i32;
const STATUS_DIRECTORY_NOT_EMPTY: NtStatus = 0xC000_0101u32 as i32;
const STATUS_NOT_A_DIRECTORY: NtStatus = 0xC000_0103u32 as i32;
const STATUS_FILE_IS_A_DIRECTORY: NtStatus = 0xC000_00BAu32 as i32;
const ROOTS: [&str; 4] = ["game:", "cache:", "hdd:", "mass:"];

pub(crate) const FILE_OPEN: u32 = 1;
pub(crate) const FILE_CREATE: u32 = 2;
pub(crate) const FILE_OPEN_IF: u32 = 3;
pub(crate) const FILE_OVERWRITE: u32 = 4;
pub(crate) const FILE_OVERWRITE_IF: u32 = 5;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_READ: u32 = 0x8000_0000;
/// Any of these lets a handle read: the generic rights, `MAXIMUM_ALLOWED` and `FILE_READ_DATA`.
const READ_RIGHTS: u32 = GENERIC_READ | 0x1200_0000 | 1;
/// The same for writing: `FILE_WRITE_DATA` and `FILE_APPEND_DATA`.
const WRITE_RIGHTS: u32 = GENERIC_WRITE | 0x1200_0000 | 2 | 4;
/// Create options: the name stands for a directory; the file goes away with its handle.
const DIRECTORY_FILE: u32 = 0x01;
const DELETE_ON_CLOSE: u32 = 0x1000;
/// Largest file a title may write; what the host mounts is already in memory.
const MAX_WRITTEN_FILE_SIZE: usize = 256 * 1024 * 1024;

/// On success, NtCreateFile returns FILE_OPENED=1 or FILE_CREATED=2.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct OpenedFile {
    pub handle: u32,
    pub information: u32,
}

#[derive(Clone, Debug)]
struct OpenHandle {
    path: String,
    process_id: u32,
    access: u32,
    offset: usize,
    directory: bool,
    /// Enumeration cursor of a directory handle.
    cursor: usize,
    /// Reads and writes say that they go on, even when they are done.
    overlapped: bool,
    /// Whether closing the handle deletes the file.
    deletes: bool,
    /// How often the title still has to close the handle.
    references: u32,
}

const CONTENT_ROOT: &str = "hdd:\\content\\";

/// Everything under the content root: package directories and their files,
/// as canonical lower-case guest paths. Used to keep saves between runs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ContentSnapshot {
    pub packages: Vec<String>,
    pub files: Vec<(String, Vec<u8>)>,
}

/// One directory entry as returned to NtQueryDirectoryFile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DirectoryEntry {
    /// Lower-cased: the VFS folds case when it stores paths.
    pub name: String,
    pub is_directory: bool,
    pub size: u64,
}

/// Contents of a guest file.
enum FileData {
    Memory(Vec<u8>),
    /// `length` bytes at `offset` of a host file, never written to.
    Host {
        file: Arc<File>,
        offset: u64,
        length: u64,
    },
}

/// What a read gives: bytes, or where in a host file they are.
pub(crate) enum Transfer {
    Done(Vec<u8>),
    Host(Range),
}

impl Transfer {
    fn len(&self) -> usize {
        match self {
            Self::Done(bytes) => bytes.len(),
            Self::Host(range) => range.length,
        }
    }
}

impl FileData {
    fn len(&self) -> u64 {
        match self {
            Self::Memory(bytes) => bytes.len() as u64,
            Self::Host { length, .. } => *length,
        }
    }

    /// The bytes from `start` on, `count` at most.
    fn read(&self, start: u64, count: usize) -> Result<Vec<u8>, NtStatus> {
        match self.start_read(start, count) {
            Transfer::Done(bytes) => Ok(bytes),
            Transfer::Host(range) => range.read().ok_or(STATUS_UNEXPECTED_IO_ERROR),
        }
    }

    fn start_read(&self, start: u64, count: usize) -> Transfer {
        let count = self.len().saturating_sub(start).min(count as u64) as usize;
        match self {
            Self::Memory(bytes) => {
                let start = usize::try_from(start)
                    .unwrap_or(usize::MAX)
                    .min(bytes.len());
                Transfer::Done(bytes[start..start + count].to_vec())
            }
            Self::Host { file, offset, .. } => Transfer::Host(Range {
                file: Arc::clone(file),
                offset: offset + start,
                length: count,
            }),
        }
    }

    /// The bytes of a file the title may change.
    fn writable(&mut self) -> Result<&mut Vec<u8>, NtStatus> {
        match self {
            Self::Memory(bytes) => Ok(bytes),
            Self::Host { .. } => Err(STATUS_ACCESS_DENIED),
        }
    }
}

#[derive(Default)]
struct VfsState {
    files: HashMap<String, FileData>,
    handles: HashMap<u32, OpenHandle>,
    next_handle: u32,
    /// Content packages and the directories titles made (others are implied by files).
    packages: std::collections::HashSet<String>,
    /// Changes made below the content root so far.
    content_revision: u64,
}

impl VfsState {
    /// Notes a change at a canonical path.
    fn changed(&mut self, path: &str) {
        if path.starts_with(CONTENT_ROOT) {
            self.content_revision += 1;
        }
    }

    fn remove_below(&mut self, inside: &str) {
        self.files.retain(|path, _| !path.starts_with(inside));
        self.packages.retain(|path| !path.starts_with(inside));
    }

    fn is_directory(&self, path: &str) -> bool {
        self.packages.contains(path) || is_directory(&self.files, path)
    }
}

#[derive(Clone, Default)]
pub(crate) struct GuestVfs {
    inner: Arc<Mutex<VfsState>>,
    /// Mounted content roots (`save` -> canonical package prefix), lower-case.
    mounts: Arc<Mutex<HashMap<String, String>>>,
}

impl GuestVfs {
    /// Normalize only recognized virtual Xbox device roots; reject attempts
    /// to escape a guest volume. Never concatenate a guest path with a host path.
    fn normalize(path: &str) -> Result<String, NtStatus> {
        let path = path.replace('/', "\\").to_ascii_lowercase();
        let canonical = if let Some(relative) = path.strip_prefix("game:\\") {
            format!("game:\\{relative}")
        } else if let Some(relative) = path
            .strip_prefix("d:\\")
            .or_else(|| path.strip_prefix("\\device\\cdrom0\\"))
        {
            // The title's own disc: retail code names it D: (or the Cdrom0 device) where
            // homebrew says game:, and both are the same mount.
            format!("game:\\{relative}")
        } else if let Some(relative) = path.strip_prefix("cache:\\") {
            format!("cache:\\{relative}")
        } else if let Some(relative) = path.strip_prefix("\\device\\harddisk0\\partition1\\") {
            format!("hdd:\\{relative}")
        } else if let Some(relative) = path.strip_prefix("hdd:\\") {
            format!("hdd:\\{relative}")
        } else if let Some(relative) = path.strip_prefix("\\device\\mass0\\") {
            format!("mass:\\{relative}")
        } else {
            return Err(STATUS_OBJECT_NAME_NOT_FOUND);
        };
        if canonical.len() > 1024
            || canonical.contains('\0')
            || canonical
                .split('\\')
                .any(|part| part == ".." || part == ".")
        {
            return Err(STATUS_OBJECT_NAME_INVALID);
        }
        Ok(canonical)
    }

    /// Rewrites a path under a mounted content root (`save:\x`) to its package
    /// location, then normalizes it.
    fn canonical(&self, name: &str) -> Result<String, NtStatus> {
        let lowered = name.replace('/', "\\").to_ascii_lowercase();
        if let Some((root, rest)) = lowered.split_once(":\\") {
            let mounts = self.mounts.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            if let Some(prefix) = mounts.get(root) {
                return Self::normalize(&format!("{prefix}\\{rest}"));
            }
        } else if let Some(prefix) = self
            .mounts
            .lock()
            .map_err(|_| STATUS_INVALID_PARAMETER)?
            .get(lowered.strip_suffix(':').unwrap_or("\0"))
        {
            return Self::normalize(prefix);
        }
        Self::normalize(name)
    }

    /// Differs from an earlier value if saved content has changed since.
    pub(crate) fn content_revision(&self) -> u64 {
        self.inner.lock().map_or(0, |state| state.content_revision)
    }

    pub(crate) fn content_snapshot(&self) -> ContentSnapshot {
        let Ok(state) = self.inner.lock() else {
            return ContentSnapshot::default();
        };
        let mut packages: Vec<String> = state
            .packages
            .iter()
            .filter(|package| package.starts_with(CONTENT_ROOT))
            .cloned()
            .collect();
        packages.sort();
        let mut files: Vec<(String, Vec<u8>)> = state
            .files
            .iter()
            .filter(|(path, _)| path.starts_with(CONTENT_ROOT))
            .filter_map(|(path, data)| Some((path.clone(), data.read(0, usize::MAX).ok()?)))
            .collect();
        files.sort();
        ContentSnapshot { packages, files }
    }

    /// Adds a snapshot's packages and files; paths outside the content root are refused.
    pub(crate) fn restore_content(&self, snapshot: &ContentSnapshot) -> Result<(), NtStatus> {
        for package in &snapshot.packages {
            if !package.starts_with(CONTENT_ROOT) {
                return Err(STATUS_OBJECT_NAME_INVALID);
            }
            self.create_package(package, false)?;
        }
        for (path, bytes) in &snapshot.files {
            if !path.starts_with(CONTENT_ROOT) {
                return Err(STATUS_OBJECT_NAME_INVALID);
            }
            self.mount_file(path, bytes.clone())?;
        }
        Ok(())
    }

    /// Whether the package at `prefix` (a canonical `hdd:\content\...` path) exists.
    pub(crate) fn package_exists(&self, prefix: &str) -> bool {
        self.inner
            .lock()
            .is_ok_and(|state| state.packages.contains(&prefix.to_ascii_lowercase()))
    }

    /// Creates an empty package (or empties an existing one) at `prefix`.
    pub(crate) fn create_package(&self, prefix: &str, truncate: bool) -> Result<(), NtStatus> {
        let prefix = Self::normalize(prefix)?;
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        if truncate {
            let inside = format!("{prefix}\\");
            state.remove_below(&inside);
        }
        state.changed(&prefix);
        state.packages.insert(prefix);
        Ok(())
    }

    /// Stores the package's display name block (the 256 bytes of XCONTENT_DATA) in a hidden
    /// file inside the package, so it persists with the rest of the content.
    pub(crate) fn set_package_meta(&self, prefix: &str, bytes: &[u8]) -> Result<(), NtStatus> {
        let prefix = Self::normalize(prefix)?;
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        if !state.packages.contains(&prefix) {
            return Err(STATUS_OBJECT_NAME_NOT_FOUND);
        }
        state.files.insert(
            format!("{prefix}\\{PACKAGE_META}"),
            FileData::Memory(bytes.to_vec()),
        );
        state.changed(&prefix);
        Ok(())
    }

    /// Stores the picture of the package at `prefix`. False if there is no such package.
    pub(crate) fn set_package_thumbnail(&self, prefix: &str, picture: Vec<u8>) -> bool {
        let Ok(prefix) = Self::normalize(prefix) else {
            return false;
        };
        let Ok(mut state) = self.inner.lock() else {
            return false;
        };
        if !state.packages.contains(&prefix) {
            return false;
        }
        state.files.insert(
            format!("{prefix}\\{PACKAGE_THUMBNAIL}"),
            FileData::Memory(picture),
        );
        state.changed(&prefix);
        true
    }

    pub(crate) fn package_thumbnail(&self, prefix: &str) -> Option<Vec<u8>> {
        let prefix = Self::normalize(prefix).ok()?;
        let state = self.inner.lock().ok()?;
        let picture = state.files.get(&format!("{prefix}\\{PACKAGE_THUMBNAIL}"))?;
        picture.read(0, usize::MAX).ok()
    }

    pub(crate) fn package_meta(&self, prefix: &str) -> Option<Vec<u8>> {
        let prefix = Self::normalize(prefix).ok()?;
        self.inner
            .lock()
            .ok()?
            .files
            .get(&format!("{prefix}\\{PACKAGE_META}"))?
            .read(0, usize::MAX)
            .ok()
    }

    /// The packages directly below `prefix` (sorted), e.g. every saved game of one title.
    pub(crate) fn packages_under(&self, prefix: &str) -> Vec<String> {
        let Ok(prefix) = Self::normalize(prefix) else {
            return Vec::new();
        };
        let below = format!("{prefix}\\");
        let Ok(state) = self.inner.lock() else {
            return Vec::new();
        };
        let mut found: Vec<String> = state
            .packages
            .iter()
            .filter(|package| {
                package
                    .strip_prefix(&below)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains('\\'))
            })
            .cloned()
            .collect();
        found.sort();
        found
    }

    /// Removes a package and everything inside it. False if it does not exist or a root is
    /// still mounted on it.
    pub(crate) fn delete_package(&self, prefix: &str) -> Result<bool, NtStatus> {
        let prefix = Self::normalize(prefix)?;
        if self
            .mounts
            .lock()
            .map_err(|_| STATUS_INVALID_PARAMETER)?
            .values()
            .any(|mounted| *mounted == prefix)
        {
            return Err(STATUS_SHARING_VIOLATION);
        }
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        if !state.packages.remove(&prefix) {
            return Ok(false);
        }
        let inside = format!("{prefix}\\");
        state.remove_below(&inside);
        state.changed(&prefix);
        Ok(true)
    }

    /// Mounts `root:` onto an existing package. False if the root is taken.
    pub(crate) fn mount_root(&self, root: &str, prefix: &str) -> Result<bool, NtStatus> {
        let prefix = Self::normalize(prefix)?;
        let mut mounts = self.mounts.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let root = root.to_ascii_lowercase();
        if mounts.contains_key(&root) {
            return Ok(false);
        }
        mounts.insert(root, prefix);
        Ok(true)
    }

    /// The package a content root stands for.
    pub(crate) fn root_mount(&self, root: &str) -> Option<String> {
        let mounts = self.mounts.lock().ok()?;
        mounts.get(&root.to_ascii_lowercase()).cloned()
    }

    pub(crate) fn is_root_mounted(&self, root: &str) -> bool {
        self.mounts
            .lock()
            .is_ok_and(|mounts| mounts.contains_key(&root.to_ascii_lowercase()))
    }

    /// Unmounts a content root; false if it was not mounted.
    pub(crate) fn unmount_root(&self, root: &str) -> bool {
        self.mounts
            .lock()
            .is_ok_and(|mut mounts| mounts.remove(&root.to_ascii_lowercase()).is_some())
    }

    #[cfg(test)]
    pub(crate) fn open(
        &self,
        process_id: u32,
        name: &str,
        access: u32,
        disposition: u32,
    ) -> Result<OpenedFile, NtStatus> {
        self.open_with(process_id, name, access, disposition, 0)
    }

    pub(crate) fn open_with(
        &self,
        process_id: u32,
        name: &str,
        access: u32,
        disposition: u32,
        options: u32,
    ) -> Result<OpenedFile, NtStatus> {
        let path = self.canonical(name)?;
        if !(FILE_OPEN..=FILE_OVERWRITE_IF).contains(&disposition) {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let directory_path = path.trim_end_matches('\\').to_owned();
        if state.is_directory(&directory_path) {
            match disposition {
                FILE_OPEN | FILE_OPEN_IF => {}
                FILE_CREATE => return Err(STATUS_OBJECT_NAME_COLLISION),
                _ => return Err(STATUS_FILE_IS_A_DIRECTORY),
            }
            return Self::new_handle(&mut state, directory_path, process_id, access, true);
        }
        if options & DIRECTORY_FILE != 0 {
            if state.files.contains_key(&directory_path) {
                return Err(STATUS_NOT_A_DIRECTORY);
            }
            if !matches!(disposition, FILE_CREATE | FILE_OPEN_IF) {
                return Err(STATUS_OBJECT_NAME_NOT_FOUND);
            }
            state.packages.insert(directory_path.clone());
            state.changed(&directory_path);
            let mut opened =
                Self::new_handle(&mut state, directory_path, process_id, access, true)?;
            opened.information = 2;
            return Ok(opened);
        }
        if path.ends_with('\\') {
            // A trailing separator names a directory, which does not exist.
            return Err(STATUS_OBJECT_NAME_NOT_FOUND);
        }
        let existed = state.files.contains_key(&path);
        match disposition {
            FILE_OPEN | FILE_OVERWRITE if !existed => return Err(STATUS_OBJECT_NAME_NOT_FOUND),
            FILE_CREATE if existed => return Err(STATUS_OBJECT_NAME_COLLISION),
            FILE_CREATE | FILE_OPEN_IF | FILE_OVERWRITE_IF if !existed => {
                state
                    .files
                    .insert(path.clone(), FileData::Memory(Vec::new()));
                state.changed(&path);
            }
            _ => {}
        }
        if matches!(disposition, FILE_OVERWRITE | FILE_OVERWRITE_IF) && existed {
            if access & WRITE_RIGHTS == 0 {
                return Err(STATUS_ACCESS_DENIED);
            }
            let file = state
                .files
                .get_mut(&path)
                .ok_or(STATUS_OBJECT_NAME_NOT_FOUND)?;
            file.writable()?.clear();
            state.changed(&path);
        }
        let mut opened = Self::new_handle(&mut state, path, process_id, access, false)?;
        opened.information = if existed { 1 } else { 2 };
        Ok(opened)
    }

    /// Whether `name` exists, and its size, without opening or creating it:
    /// `(is_directory, size_in_bytes)`.
    pub(crate) fn query_attributes(&self, name: &str) -> Result<(bool, u64), NtStatus> {
        // Canary (`NtQueryFullAttributesFile`): a missing folder or device on the way fails with
        // PATH_NOT_FOUND, only a missing last name with NAME_NOT_FOUND.
        let has_parent = name
            .replace('/', "\\")
            .split_once(":\\")
            .is_some_and(|(_, rest)| !rest.is_empty());
        let path = match self.canonical(name) {
            Err(STATUS_OBJECT_NAME_NOT_FOUND) if has_parent => {
                return Err(STATUS_OBJECT_PATH_NOT_FOUND);
            }
            other => other?,
        };
        let state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let directory_path = path.trim_end_matches('\\').to_owned();
        if state.is_directory(&directory_path) {
            return Ok((true, 0));
        }
        if path.ends_with('\\') {
            return Err(STATUS_OBJECT_NAME_NOT_FOUND);
        }
        if let Some(entry) = state.files.get(&path) {
            return Ok((false, entry.len()));
        }
        // A device root (`game:`) always exists; a missing intermediate folder does not.
        let parent = path.rsplit_once('\\').map_or("", |(parent, _)| parent);
        if !parent.is_empty() && !parent.ends_with(':') && !state.is_directory(parent) {
            return Err(STATUS_OBJECT_PATH_NOT_FOUND);
        }
        Err(STATUS_OBJECT_NAME_NOT_FOUND)
    }

    fn new_handle(
        state: &mut VfsState,
        path: String,
        process_id: u32,
        access: u32,
        directory: bool,
    ) -> Result<OpenedFile, NtStatus> {
        let handle = 0xF100_0000u32
            .checked_add(state.next_handle)
            .ok_or(STATUS_INVALID_PARAMETER)?;
        state.next_handle = state
            .next_handle
            .checked_add(1)
            .ok_or(STATUS_INVALID_PARAMETER)?;
        state.handles.insert(
            handle,
            OpenHandle {
                path,
                process_id,
                access,
                offset: 0,
                directory,
                cursor: 0,
                overlapped: false,
                deletes: false,
                references: 1,
            },
        );
        Ok(OpenedFile {
            handle,
            information: 1,
        })
    }

    /// Next entry of a directory handle that matches `pattern` (`*`/`?`
    /// wildcards, case-insensitive; `None` matches everything). `restart`
    /// rewinds first. `STATUS_NO_MORE_FILES` ends the enumeration.
    pub(crate) fn next_directory_entry(
        &self,
        process_id: u32,
        handle: u32,
        pattern: Option<&str>,
        restart: bool,
    ) -> Result<DirectoryEntry, NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state.handles.get(&handle).ok_or(STATUS_INVALID_HANDLE)?;
        if open.process_id != process_id {
            return Err(STATUS_INVALID_HANDLE);
        }
        if !open.directory {
            return Err(STATUS_NOT_A_DIRECTORY);
        }
        let cursor = if restart { 0 } else { open.cursor };
        let entries = list_directory(&state, &open.path);
        let pattern = pattern.map(str::to_ascii_lowercase);
        let found = entries
            .into_iter()
            .enumerate()
            .skip(cursor)
            .find(|(_, entry)| {
                pattern
                    .as_deref()
                    .is_none_or(|pattern| wildcard_matches(pattern, &entry.name))
            });
        let Some((index, entry)) = found else {
            if let Some(open) = state.handles.get_mut(&handle) {
                open.cursor = usize::MAX;
            }
            return Err(STATUS_NO_MORE_FILES);
        };
        if let Some(open) = state.handles.get_mut(&handle) {
            open.cursor = index + 1;
        }
        Ok(entry)
    }

    pub(crate) fn close(&self, process_id: u32, handle: u32) -> Result<(), NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state
            .handles
            .get_mut(&handle)
            .filter(|open| open.process_id == process_id)
            .ok_or(STATUS_INVALID_HANDLE)?;
        open.references -= 1;
        if open.references == 0
            && let Some(closed) = state.handles.remove(&handle)
            && closed.deletes
        {
            if closed.directory {
                state.packages.remove(&closed.path);
            } else {
                state.files.remove(&closed.path);
            }
            state.changed(&closed.path);
        }
        Ok(())
    }

    /// Gives the title the handle once more: it has to be closed as often as it was given.
    pub(crate) fn duplicate(&self, handle: u32) -> Result<(), NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state.handles.get_mut(&handle);
        open.ok_or(STATUS_INVALID_HANDLE)?.references += 1;
        Ok(())
    }

    /// Notes the options a file was opened with. Transfers of an asynchronous handle without
    /// buffering are answered with `STATUS_PENDING`, as in Canary; titles wait for nothing else.
    pub(crate) fn set_open_options(&self, handle: u32, options: u32) {
        const NO_INTERMEDIATE_BUFFERING: u32 = 0x08;
        const SYNCHRONOUS: u32 = 0x10 | 0x20;
        if let Ok(mut state) = self.inner.lock()
            && let Some(open) = state.handles.get_mut(&handle)
        {
            open.deletes = options & DELETE_ON_CLOSE != 0;
            open.overlapped =
                options & SYNCHRONOUS == 0 && options & NO_INTERMEDIATE_BUFFERING != 0;
        }
    }

    pub(crate) fn is_overlapped(&self, handle: u32) -> bool {
        let state = self.inner.lock();
        state.is_ok_and(|state| {
            state
                .handles
                .get(&handle)
                .is_some_and(|open| open.overlapped)
        })
    }

    pub(crate) fn owns_handle(&self, handle: u32) -> bool {
        handle & 0xFF00_0000 == 0xF100_0000
    }

    #[cfg(test)]
    pub(crate) fn read(
        &self,
        process_id: u32,
        handle: u32,
        count: usize,
    ) -> Result<Vec<u8>, NtStatus> {
        self.read_at(process_id, handle, None, count)
    }

    /// Reads at `offset` (or the handle position when `None`); the handle
    /// position moves to the end of what was read, as NtReadFile does.
    pub(crate) fn read_at(
        &self,
        process_id: u32,
        handle: u32,
        offset: Option<u64>,
        count: usize,
    ) -> Result<Vec<u8>, NtStatus> {
        match self.start_read(process_id, handle, offset, count)? {
            Transfer::Done(bytes) => Ok(bytes),
            Transfer::Host(range) => range.read().ok_or(STATUS_UNEXPECTED_IO_ERROR),
        }
    }

    /// [`Self::read_at`] up to the point where a host file has to be read.
    pub(crate) fn start_read(
        &self,
        process_id: u32,
        handle: u32,
        offset: Option<u64>,
        count: usize,
    ) -> Result<Transfer, NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state.handles.get(&handle).ok_or(STATUS_INVALID_HANDLE)?;
        if open.process_id != process_id {
            return Err(STATUS_INVALID_HANDLE);
        }
        if open.directory {
            return Err(STATUS_FILE_IS_A_DIRECTORY);
        }
        if open.access & READ_RIGHTS == 0 {
            return Err(STATUS_ACCESS_DENIED);
        }
        let path = open.path.clone();
        let offset = match offset {
            Some(explicit) => usize::try_from(explicit).map_err(|_| STATUS_INVALID_PARAMETER)?,
            None => open.offset,
        };
        let data = state.files.get(&path).ok_or(STATUS_OBJECT_NAME_NOT_FOUND)?;
        if offset as u64 >= data.len() {
            return Err(STATUS_END_OF_FILE);
        }
        let transfer = data.start_read(offset as u64, count);
        state
            .handles
            .get_mut(&handle)
            .ok_or(STATUS_INVALID_HANDLE)?
            .offset = offset + transfer.len();
        Ok(transfer)
    }

    #[cfg(test)]
    pub(crate) fn write(
        &self,
        process_id: u32,
        handle: u32,
        bytes: &[u8],
    ) -> Result<usize, NtStatus> {
        self.write_at(process_id, handle, None, bytes)
    }

    pub(crate) fn write_at(
        &self,
        process_id: u32,
        handle: u32,
        offset: Option<u64>,
        bytes: &[u8],
    ) -> Result<usize, NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state.handles.get(&handle).ok_or(STATUS_INVALID_HANDLE)?;
        if open.process_id != process_id {
            return Err(STATUS_INVALID_HANDLE);
        }
        if open.directory {
            return Err(STATUS_FILE_IS_A_DIRECTORY);
        }
        if open.access & WRITE_RIGHTS == 0 {
            return Err(STATUS_ACCESS_DENIED);
        }
        let path = open.path.clone();
        let offset = match offset {
            Some(explicit) => usize::try_from(explicit).map_err(|_| STATUS_INVALID_PARAMETER)?,
            None => open.offset,
        };
        let end = offset
            .checked_add(bytes.len())
            .ok_or(STATUS_INVALID_PARAMETER)?;
        if end > MAX_WRITTEN_FILE_SIZE {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let file = state
            .files
            .get_mut(&path)
            .ok_or(STATUS_OBJECT_NAME_NOT_FOUND)?
            .writable()?;
        file.resize(file.len().max(end), 0);
        file[offset..end].copy_from_slice(bytes);
        state.changed(&path);
        state
            .handles
            .get_mut(&handle)
            .ok_or(STATUS_INVALID_HANDLE)?
            .offset = end;
        Ok(bytes.len())
    }

    /// Size and position of an open handle: (end of file, current offset).
    pub(crate) fn file_info(&self, process_id: u32, handle: u32) -> Result<(u64, u64), NtStatus> {
        let state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state.handles.get(&handle).ok_or(STATUS_INVALID_HANDLE)?;
        if open.process_id != process_id {
            return Err(STATUS_INVALID_HANDLE);
        }
        if open.directory {
            return Ok((0, 0));
        }
        let size = state
            .files
            .get(&open.path)
            .ok_or(STATUS_OBJECT_NAME_NOT_FOUND)?
            .len();
        Ok((size, open.offset as u64))
    }

    /// Whether the file goes away when the handle is closed (FileDispositionInformation).
    pub(crate) fn set_deletes(&self, handle: u32, deletes: bool) -> Result<(), NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state.handles.get(&handle).ok_or(STATUS_INVALID_HANDLE)?;
        if deletes && open.directory && !list_directory(&state, &open.path).is_empty() {
            return Err(STATUS_DIRECTORY_NOT_EMPTY);
        }
        if let Some(open) = state.handles.get_mut(&handle) {
            open.deletes = deletes;
        }
        Ok(())
    }

    /// Gives an open file or directory another name (FileRenameInformation).
    pub(crate) fn rename(&self, handle: u32, name: &str, replace: bool) -> Result<(), NtStatus> {
        let to = self.canonical(name)?.trim_end_matches('\\').to_owned();
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state.handles.get(&handle).ok_or(STATUS_INVALID_HANDLE)?;
        let from = open.path.clone();
        if from == to {
            return Ok(());
        }
        let below = format!("{from}\\");
        if to.starts_with(&below) {
            return Err(STATUS_INVALID_PARAMETER);
        }
        if state.is_directory(&to) || (!replace && state.files.contains_key(&to)) {
            return Err(STATUS_OBJECT_NAME_COLLISION);
        }
        let moved = |path: &str| {
            (path == from || path.starts_with(&below))
                .then(|| format!("{to}{}", &path[from.len()..]))
        };
        let files = std::mem::take(&mut state.files);
        // The moved ones last, so that they replace what had the name.
        let (gone, kept): (Vec<_>, Vec<_>) = files
            .into_iter()
            .partition(|(path, _)| moved(path).is_some());
        state.files.extend(kept);
        for (path, data) in gone {
            let path = moved(&path).unwrap_or(path);
            state.files.insert(path, data);
        }
        let packages = std::mem::take(&mut state.packages);
        state.packages = packages
            .into_iter()
            .map(|path| moved(&path).unwrap_or(path))
            .collect();
        for open in state.handles.values_mut() {
            if let Some(path) = moved(&open.path) {
                open.path = path;
            }
        }
        state.changed(&from);
        state.changed(&to);
        Ok(())
    }

    pub(crate) fn set_position(
        &self,
        process_id: u32,
        handle: u32,
        position: u64,
    ) -> Result<(), NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state
            .handles
            .get_mut(&handle)
            .ok_or(STATUS_INVALID_HANDLE)?;
        if open.process_id != process_id {
            return Err(STATUS_INVALID_HANDLE);
        }
        open.offset = usize::try_from(position).map_err(|_| STATUS_INVALID_PARAMETER)?;
        Ok(())
    }

    /// Truncates or zero-extends the file (FileEndOfFileInformation).
    pub(crate) fn set_end_of_file(
        &self,
        process_id: u32,
        handle: u32,
        length: u64,
    ) -> Result<(), NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state.handles.get(&handle).ok_or(STATUS_INVALID_HANDLE)?;
        if open.process_id != process_id {
            return Err(STATUS_INVALID_HANDLE);
        }
        if open.access & WRITE_RIGHTS == 0 {
            return Err(STATUS_ACCESS_DENIED);
        }
        let length = usize::try_from(length).map_err(|_| STATUS_INVALID_PARAMETER)?;
        if length > MAX_WRITTEN_FILE_SIZE {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let path = open.path.clone();
        state
            .files
            .get_mut(&path)
            .ok_or(STATUS_OBJECT_NAME_NOT_FOUND)?
            .writable()?
            .resize(length, 0);
        state.changed(&path);
        Ok(())
    }

    /// Installs a file at a virtual Xbox path (a title's content). The bytes
    /// are supplied by the caller; the VFS never reads the host itself.
    pub(crate) fn mount_file(&self, name: &str, bytes: Vec<u8>) -> Result<(), NtStatus> {
        let path = self.canonical(name)?;
        self.inner
            .lock()
            .map_err(|_| STATUS_INVALID_PARAMETER)?
            .files
            .insert(path, FileData::Memory(bytes));
        Ok(())
    }

    /// Installs a read-only file whose contents are a range of an open host file.
    pub(crate) fn mount_host_range(
        &self,
        name: &str,
        file: Arc<File>,
        offset: u64,
        length: u64,
    ) -> Result<(), NtStatus> {
        let path = self.canonical(name)?;
        let data = FileData::Host {
            file,
            offset,
            length,
        };
        self.inner
            .lock()
            .map_err(|_| STATUS_INVALID_PARAMETER)?
            .files
            .insert(path, data);
        Ok(())
    }

    /// Read-only diagnostic copy of the bytes written to a virtual Xbox file.
    /// Never opens a path on the host. The caller decides how much to display.
    pub(crate) fn snapshot_file(&self, name: &str) -> Option<Vec<u8>> {
        let path = self.canonical(name).ok()?;
        let state = self.inner.lock().ok()?;
        state.files.get(&path)?.read(0, usize::MAX).ok()
    }
}

fn is_directory(files: &HashMap<String, FileData>, path: &str) -> bool {
    if ROOTS.contains(&path) {
        return true;
    }
    let prefix = format!("{path}\\");
    files.keys().any(|key| key.starts_with(&prefix))
}

/// Hidden per-package file holding the XCONTENT_DATA display name.
const PACKAGE_META: &str = "$xcontent";
/// Hidden per-package file holding its picture, a PNG.
const PACKAGE_THUMBNAIL: &str = "$thumbnail";

/// Immediate children of `path`, files and subdirectories, sorted by name.
fn list_directory(state: &VfsState, path: &str) -> Vec<DirectoryEntry> {
    let prefix = format!("{path}\\");
    let mut entries: std::collections::BTreeMap<String, DirectoryEntry> = Default::default();
    for directory in &state.packages {
        if let Some(rest) = directory.strip_prefix(&prefix) {
            let name = rest.split('\\').next().unwrap_or(rest).to_owned();
            entries.insert(
                name.clone(),
                DirectoryEntry {
                    name,
                    is_directory: true,
                    size: 0,
                },
            );
        }
    }
    for (key, data) in &state.files {
        let Some(rest) = key.strip_prefix(&prefix) else {
            continue;
        };
        let (name, is_directory) = match rest.split_once('\\') {
            Some((first, _)) => (first, true),
            None => (rest, false),
        };
        if name == PACKAGE_META || name == PACKAGE_THUMBNAIL {
            continue;
        }
        entries.insert(
            name.to_owned(),
            DirectoryEntry {
                name: name.to_owned(),
                is_directory,
                size: if is_directory { 0 } else { data.len() },
            },
        );
    }
    entries.into_values().collect()
}

/// Case-insensitive `*` / `?` match; both inputs are already lower-case.
fn wildcard_matches(pattern: &str, name: &str) -> bool {
    fn go(pattern: &[u8], name: &[u8]) -> bool {
        match pattern.split_first() {
            None => name.is_empty(),
            Some((b'*', rest)) => (0..=name.len()).any(|skip| go(rest, &name[skip..])),
            Some((b'?', rest)) => name.split_first().is_some_and(|(_, tail)| go(rest, tail)),
            Some((byte, rest)) => name
                .split_first()
                .is_some_and(|(first, tail)| first == byte && go(rest, tail)),
        }
    }
    go(pattern.as_bytes(), name.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_specific_rights_read_and_write_like_the_generic_ones() {
        let vfs = GuestVfs::default();
        // SYNCHRONIZE and FILE_READ_ATTRIBUTES, with and without the right to the data.
        let attributes = 0x0010_0080;
        let open = |access| {
            let opened = vfs.open(1, "game:\\a.bin", access, FILE_OPEN_IF);
            opened.unwrap().handle
        };
        let (none, read, write) = (open(attributes), open(attributes | 1), open(attributes | 2));
        assert_eq!(vfs.write_at(1, write, Some(0), b"data"), Ok(4));
        assert_eq!(vfs.read_at(1, read, Some(0), 4).unwrap(), b"data");
        assert_eq!(vfs.read_at(1, none, Some(0), 4), Err(STATUS_ACCESS_DENIED));
        assert_eq!(vfs.read_at(1, write, Some(0), 4), Err(STATUS_ACCESS_DENIED));
        assert_eq!(
            vfs.write_at(1, read, Some(0), b"x"),
            Err(STATUS_ACCESS_DENIED)
        );
    }

    #[test]
    fn a_host_range_is_read_in_place_and_never_written() {
        let path = std::env::temp_dir().join(format!("xenia-vfs-range-{}", std::process::id()));
        std::fs::write(&path, b"....disc file....").unwrap();
        let file = Arc::new(File::open(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        let vfs = GuestVfs::default();
        vfs.mount_host_range("game:\\Data\\a.bin", file, 4, 9)
            .unwrap();
        assert_eq!(vfs.query_attributes("d:\\data\\A.bin"), Ok((false, 9)));
        let access = GENERIC_READ | GENERIC_WRITE;
        let handle = vfs
            .open(1, "game:\\data\\a.bin", access, FILE_OPEN)
            .unwrap()
            .handle;
        assert_eq!(vfs.read_at(1, handle, Some(5), 100).unwrap(), b"file");
        assert_eq!(vfs.read_at(1, handle, None, 1), Err(STATUS_END_OF_FILE));
        assert_eq!(
            vfs.write_at(1, handle, Some(0), b"x"),
            Err(STATUS_ACCESS_DENIED)
        );
        assert!(
            vfs.open(1, "game:\\data\\a.bin", access, FILE_OVERWRITE)
                .is_err()
        );
        assert_eq!(vfs.read_at(1, handle, Some(0), 4).unwrap(), b"disc");
    }

    #[test]
    fn guest_file_snapshots_are_read_only_and_cannot_escape_virtual_roots() {
        let vfs = GuestVfs::default();
        assert!(vfs.snapshot_file("game:\\store.log").is_none());
        let file = vfs
            .open(1, "game:\\store.log", GENERIC_WRITE, FILE_OVERWRITE_IF)
            .unwrap();
        vfs.write(1, file.handle, b"start").unwrap();
        let initial = vfs.snapshot_file("GAME:\\STORE.LOG").unwrap();
        assert_eq!(initial, b"start");
        vfs.write(1, file.handle, b" next").unwrap();
        assert_eq!(initial, b"start");
        assert_eq!(
            vfs.snapshot_file("game:\\store.log").unwrap(),
            b"start next",
        );
        assert!(vfs.snapshot_file("game:\\..\\private.log").is_none());
        assert!(vfs.snapshot_file("/tmp/host.log").is_none());
    }

    #[test]
    fn a_missing_device_or_folder_is_path_not_found_and_a_missing_name_is_name_not_found() {
        // Canary's `NtQueryFullAttributesFile`: the D3D runtime of a real title probes
        // "ShaderDumpxe:\\CompareBackEnds" and takes a different path on a different status.
        let vfs = GuestVfs::default();
        assert_eq!(
            vfs.query_attributes("ShaderDumpxe:\\CompareBackEnds"),
            Err(STATUS_OBJECT_PATH_NOT_FOUND)
        );
        assert_eq!(
            vfs.query_attributes("game:\\missing\\file.bin"),
            Err(STATUS_OBJECT_PATH_NOT_FOUND)
        );
        assert_eq!(
            vfs.query_attributes("game:\\missing.bin"),
            Err(STATUS_OBJECT_NAME_NOT_FOUND)
        );
        let file = vfs
            .open(1, "game:\\dir\\a.bin", GENERIC_WRITE, FILE_OVERWRITE_IF)
            .unwrap();
        vfs.write(1, file.handle, b"abc").unwrap();
        assert_eq!(vfs.query_attributes("game:\\dir\\a.bin"), Ok((false, 3)));
        assert_eq!(
            vfs.query_attributes("game:\\dir\\b.bin"),
            Err(STATUS_OBJECT_NAME_NOT_FOUND)
        );
    }

    #[test]
    fn absent_guest_files_are_not_found_not_unimplemented() {
        let vfs = GuestVfs::default();
        assert_eq!(
            vfs.open(1, "game:\\dbgprint.txt", GENERIC_READ, FILE_OPEN),
            Err(STATUS_OBJECT_NAME_NOT_FOUND)
        );
        assert_eq!(
            vfs.open(1, "cache:\\net_log.txt", GENERIC_READ, FILE_OPEN),
            Err(STATUS_OBJECT_NAME_NOT_FOUND)
        );
    }

    #[test]
    fn guest_log_create_write_read_and_close_are_isolated() {
        let vfs = GuestVfs::default();
        let created = vfs
            .open(1, "game:\\xsdk.log", GENERIC_WRITE, FILE_OVERWRITE_IF)
            .unwrap();
        assert_eq!(created.information, 2);
        assert_eq!(vfs.write(1, created.handle, b"hello"), Ok(5));
        assert_eq!(vfs.close(1, created.handle), Ok(()));
        assert_eq!(vfs.read(1, created.handle, 5), Err(STATUS_INVALID_HANDLE));
        let reopened = vfs
            .open(1, "game:\\xsdk.log", GENERIC_READ, FILE_OPEN)
            .unwrap();
        assert_eq!(reopened.information, 1);
        assert_eq!(vfs.read(1, reopened.handle, 5), Ok(b"hello".to_vec()));
        assert_eq!(vfs.read(1, reopened.handle, 5), Err(STATUS_END_OF_FILE));
        assert_eq!(vfs.read(2, reopened.handle, 5), Err(STATUS_INVALID_HANDLE));
    }

    #[test]
    fn explicit_offsets_position_size_and_truncation() {
        let vfs = GuestVfs::default();
        vfs.mount_file("game:\\data.bin", (0..=9).collect())
            .unwrap();
        let file = vfs
            .open(
                1,
                "GAME:\\Data.bin",
                GENERIC_READ | GENERIC_WRITE,
                FILE_OPEN,
            )
            .unwrap();
        assert_eq!(vfs.file_info(1, file.handle), Ok((10, 0)));
        assert_eq!(vfs.read_at(1, file.handle, Some(6), 3), Ok(vec![6, 7, 8]));
        assert_eq!(vfs.file_info(1, file.handle), Ok((10, 9)));
        assert_eq!(
            vfs.read_at(1, file.handle, Some(10), 1),
            Err(STATUS_END_OF_FILE)
        );
        vfs.set_position(1, file.handle, 2).unwrap();
        assert_eq!(vfs.read(1, file.handle, 2), Ok(vec![2, 3]));
        assert_eq!(vfs.write_at(1, file.handle, Some(8), &[0xAA; 4]), Ok(4));
        assert_eq!(vfs.file_info(1, file.handle), Ok((12, 12)));
        vfs.set_end_of_file(1, file.handle, 4).unwrap();
        assert_eq!(vfs.file_info(1, file.handle).unwrap().0, 4);
        assert_eq!(vfs.file_info(2, file.handle), Err(STATUS_INVALID_HANDLE));
        assert!(vfs.mount_file("C:\\x", vec![]).is_err());
    }

    #[test]
    fn directories_are_implied_by_files_and_enumerate_sorted_with_patterns() {
        let vfs = GuestVfs::default();
        for (name, size) in [
            ("game:\\media\\b.txt", 3),
            ("game:\\media\\a.bin", 5),
            ("game:\\media\\sub\\deep.dat", 1),
            ("game:\\root.xex", 2),
        ] {
            vfs.mount_file(name, vec![0; size]).unwrap();
        }
        let root = vfs.open(1, "game:\\", GENERIC_READ, FILE_OPEN).unwrap();
        let first = vfs
            .next_directory_entry(1, root.handle, None, false)
            .unwrap();
        assert_eq!((first.name.as_str(), first.is_directory), ("media", true));
        let second = vfs
            .next_directory_entry(1, root.handle, None, false)
            .unwrap();
        assert_eq!((second.name.as_str(), second.size), ("root.xex", 2));
        assert_eq!(
            vfs.next_directory_entry(1, root.handle, None, false),
            Err(STATUS_NO_MORE_FILES)
        );
        let media = vfs
            .open(1, "GAME:\\Media\\", GENERIC_READ, FILE_OPEN)
            .unwrap();
        let names: Vec<_> =
            std::iter::from_fn(|| vfs.next_directory_entry(1, media.handle, None, false).ok())
                .map(|entry| entry.name)
                .collect();
        assert_eq!(names, ["a.bin", "b.txt", "sub"]);
        let only_txt = vfs
            .next_directory_entry(1, media.handle, Some("*.TXT"), true)
            .unwrap();
        assert_eq!(only_txt.name, "b.txt");
        // Files and directories keep to their own operations.
        assert_eq!(
            vfs.read_at(1, media.handle, None, 1),
            Err(STATUS_FILE_IS_A_DIRECTORY)
        );
        let file = vfs
            .open(1, "game:\\root.xex", GENERIC_READ, FILE_OPEN)
            .unwrap();
        assert_eq!(
            vfs.next_directory_entry(1, file.handle, None, true),
            Err(STATUS_NOT_A_DIRECTORY)
        );
        assert_eq!(
            vfs.open(1, "game:\\missing\\", GENERIC_READ, FILE_OPEN),
            Err(STATUS_OBJECT_NAME_NOT_FOUND)
        );
        assert!(wildcard_matches("a?c*", "abcdef"));
        assert!(!wildcard_matches("a?c", "abcd"));
    }

    #[test]
    fn the_disc_is_reachable_as_d_and_cdrom0_as_well_as_game() {
        let vfs = GuestVfs::default();
        vfs.mount_file("game:\\RoboGame\\Config.ini", b"cfg".to_vec())
            .unwrap();
        for name in [
            "D:\\RoboGame\\Config.ini",
            "d:\\robogame\\config.ini",
            "\\Device\\Cdrom0\\RoboGame\\Config.ini",
        ] {
            let file = vfs.open(1, name, GENERIC_READ, FILE_OPEN).unwrap();
            assert_eq!(vfs.read_at(1, file.handle, Some(0), 3).unwrap(), b"cfg");
        }
        assert_eq!(
            vfs.open(1, "e:\\RoboGame\\Config.ini", GENERIC_READ, FILE_OPEN),
            Err(STATUS_OBJECT_NAME_NOT_FOUND)
        );
    }

    #[test]
    fn titles_make_directories_and_rename_and_delete_files() {
        let vfs = GuestVfs::default();
        let write = GENERIC_READ | GENERIC_WRITE;
        let make = |name, disposition| vfs.open_with(1, name, write, disposition, DIRECTORY_FILE);
        let made = make("cache:\\cars", FILE_CREATE).unwrap();
        assert_eq!(made.information, 2);
        assert_eq!(make("cache:\\cars\\", FILE_OPEN_IF).unwrap().information, 1);
        assert_eq!(
            make("cache:\\cars", FILE_CREATE),
            Err(STATUS_OBJECT_NAME_COLLISION)
        );
        let file = vfs.open(1, "cache:\\cars\\new.tmp", write, FILE_CREATE);
        let file = file.unwrap().handle;
        assert_eq!(
            vfs.set_deletes(made.handle, true),
            Err(STATUS_DIRECTORY_NOT_EMPTY)
        );
        vfs.open(1, "cache:\\cars\\a", write, FILE_CREATE).unwrap();
        assert_eq!(
            vfs.rename(file, "cache:\\cars\\a", false),
            Err(STATUS_OBJECT_NAME_COLLISION)
        );
        vfs.rename(file, "cache:\\cars\\a", true).unwrap();
        assert!(vfs.query_attributes("cache:\\cars\\new.tmp").is_err());
        vfs.rename(made.handle, "cache:\\boats", false).unwrap();
        assert!(vfs.query_attributes("cache:\\boats\\a").is_ok());
        vfs.set_deletes(file, true).unwrap();
        vfs.close(1, file).unwrap();
        assert!(vfs.query_attributes("cache:\\boats\\a").is_err());
        assert_eq!(vfs.query_attributes("cache:\\boats"), Ok((true, 0)));
    }

    #[test]
    fn content_packages_mount_under_a_root_and_unmount() {
        let vfs = GuestVfs::default();
        let package = "hdd:\\content\\0000000000000000\\5853444b\\00000001\\slot1";
        assert!(!vfs.package_exists(package));
        assert_eq!(
            vfs.open(1, "save:\\a.dat", GENERIC_WRITE, FILE_CREATE),
            Err(STATUS_OBJECT_NAME_NOT_FOUND)
        );
        vfs.create_package(package, false).unwrap();
        assert!(vfs.package_exists(package));
        assert_eq!(vfs.mount_root("save", package), Ok(true));
        assert_eq!(vfs.mount_root("SAVE", package), Ok(false));
        let file = vfs
            .open(1, "SAVE:\\a.dat", GENERIC_WRITE, FILE_CREATE)
            .unwrap();
        vfs.write_at(1, file.handle, None, b"slot").unwrap();
        vfs.close(1, file.handle).unwrap();
        // The root itself opens as the package directory.
        let root = vfs.open(1, "save:\\", GENERIC_READ, FILE_OPEN).unwrap();
        assert_eq!(
            vfs.next_directory_entry(1, root.handle, None, false)
                .unwrap()
                .name,
            "a.dat"
        );
        assert!(vfs.unmount_root("save"));
        assert!(!vfs.unmount_root("save"));
        assert_eq!(
            vfs.open(1, "save:\\a.dat", GENERIC_READ, FILE_OPEN),
            Err(STATUS_OBJECT_NAME_NOT_FOUND)
        );
        // The data survives the unmount and is reachable by remounting.
        assert_eq!(vfs.mount_root("again", package), Ok(true));
        assert!(
            vfs.open(1, "again:\\a.dat", GENERIC_READ, FILE_OPEN)
                .is_ok()
        );
        vfs.create_package(package, true).unwrap();
        assert_eq!(
            vfs.open(1, "again:\\a.dat", GENERIC_READ, FILE_OPEN),
            Err(STATUS_OBJECT_NAME_NOT_FOUND)
        );
    }

    #[test]
    fn content_snapshots_round_trip_and_stay_inside_the_content_root() {
        let vfs = GuestVfs::default();
        let package = "hdd:\\content\\0000000000000000\\5853444b\\00000001\\slot1";
        vfs.create_package(package, false).unwrap();
        vfs.mount_root("save", package).unwrap();
        vfs.mount_file("save:\\a.dat", b"one".to_vec()).unwrap();
        vfs.mount_file("game:\\not-content.bin", vec![9]).unwrap();
        let snapshot = vfs.content_snapshot();
        assert_eq!(snapshot.packages, [package]);
        assert_eq!(snapshot.files.len(), 1, "game: files are not content");
        let fresh = GuestVfs::default();
        fresh.restore_content(&snapshot).unwrap();
        assert!(fresh.package_exists(package));
        assert_eq!(fresh.content_snapshot(), snapshot);
        let outside = ContentSnapshot {
            packages: vec!["game:\\x".to_owned()],
            files: Vec::new(),
        };
        assert!(fresh.restore_content(&outside).is_err());
    }

    #[test]
    fn traversal_and_host_paths_are_not_mapped() {
        let vfs = GuestVfs::default();
        for name in [
            "../../etc/passwd",
            "game:\\..\\etc",
            "C:\\windows\\system32",
            "game:\\a\\.\\b",
        ] {
            assert!(vfs.open(1, name, GENERIC_WRITE, FILE_CREATE).is_err());
        }
    }
}
