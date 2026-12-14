//! Deterministic, sandboxed guest NT filesystem foundation.
//!
//! This is not a host filesystem mount: file contents live in process-owned
//! guest-emulator state. Unrecognized Xbox device paths do not grant host
//! filesystem access. A later VFS backend can supply explicit mounted files.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::kernel::{NtStatus, STATUS_INVALID_HANDLE, STATUS_INVALID_PARAMETER};

const STATUS_OBJECT_NAME_INVALID: NtStatus = 0xC000_0033u32 as i32;
const STATUS_OBJECT_NAME_NOT_FOUND: NtStatus = 0xC000_0034u32 as i32;
const STATUS_OBJECT_NAME_COLLISION: NtStatus = 0xC000_0035u32 as i32;
const STATUS_ACCESS_DENIED: NtStatus = 0xC000_0022u32 as i32;
const STATUS_END_OF_FILE: NtStatus = 0xC000_0011u32 as i32;

pub(crate) const FILE_OPEN: u32 = 1;
pub(crate) const FILE_CREATE: u32 = 2;
pub(crate) const FILE_OPEN_IF: u32 = 3;
pub(crate) const FILE_OVERWRITE: u32 = 4;
pub(crate) const FILE_OVERWRITE_IF: u32 = 5;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_READ: u32 = 0x8000_0000;
const MAX_VFS_FILE_SIZE: usize = 16 * 1024 * 1024;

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
}

#[derive(Default)]
struct VfsState {
    files: HashMap<String, Vec<u8>>,
    handles: HashMap<u32, OpenHandle>,
    next_handle: u32,
}

#[derive(Clone, Default)]
pub(crate) struct GuestVfs {
    inner: Arc<Mutex<VfsState>>,
}

impl GuestVfs {
    /// Normalize only recognized virtual Xbox device roots; reject attempts
    /// to escape a guest volume. Never concatenate a guest path with a host path.
    fn normalize(path: &str) -> Result<String, NtStatus> {
        let path = path.replace('/', "\\").to_ascii_lowercase();
        let canonical = if let Some(relative) = path.strip_prefix("game:\\") {
            format!("game:\\{relative}")
        } else if let Some(relative) = path.strip_prefix("cache:\\") {
            format!("cache:\\{relative}")
        } else if let Some(relative) = path.strip_prefix("\\device\\harddisk0\\partition1\\") {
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
        if canonical.ends_with('\\') {
            return Err(STATUS_OBJECT_NAME_INVALID);
        }
        Ok(canonical)
    }

    pub(crate) fn open(
        &self,
        process_id: u32,
        name: &str,
        access: u32,
        disposition: u32,
    ) -> Result<OpenedFile, NtStatus> {
        let path = Self::normalize(name)?;
        if !(FILE_OPEN..=FILE_OVERWRITE_IF).contains(&disposition) {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let existed = state.files.contains_key(&path);
        match disposition {
            FILE_OPEN | FILE_OVERWRITE if !existed => return Err(STATUS_OBJECT_NAME_NOT_FOUND),
            FILE_CREATE if existed => return Err(STATUS_OBJECT_NAME_COLLISION),
            FILE_CREATE | FILE_OPEN_IF | FILE_OVERWRITE_IF if !existed => {
                state.files.insert(path.clone(), Vec::new());
            }
            _ => {}
        }
        if matches!(disposition, FILE_OVERWRITE | FILE_OVERWRITE_IF) && existed {
            if access & GENERIC_WRITE == 0 {
                return Err(STATUS_ACCESS_DENIED);
            }
            state.files.insert(path.clone(), Vec::new());
        }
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
            },
        );
        Ok(OpenedFile {
            handle,
            information: if existed { 1 } else { 2 },
        })
    }

    pub(crate) fn close(&self, process_id: u32, handle: u32) -> Result<(), NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        if state
            .handles
            .get(&handle)
            .is_none_or(|open| open.process_id != process_id)
        {
            return Err(STATUS_INVALID_HANDLE);
        }
        state.handles.remove(&handle);
        Ok(())
    }

    pub(crate) fn owns_handle(&self, handle: u32) -> bool {
        handle & 0xFF00_0000 == 0xF100_0000
    }

    pub(crate) fn read(
        &self,
        process_id: u32,
        handle: u32,
        count: usize,
    ) -> Result<Vec<u8>, NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state.handles.get(&handle).ok_or(STATUS_INVALID_HANDLE)?;
        if open.process_id != process_id {
            return Err(STATUS_INVALID_HANDLE);
        }
        if open.access & GENERIC_READ == 0 {
            return Err(STATUS_ACCESS_DENIED);
        }
        let (path, offset) = (open.path.clone(), open.offset);
        let data = state.files.get(&path).ok_or(STATUS_OBJECT_NAME_NOT_FOUND)?;
        if offset >= data.len() {
            return Err(STATUS_END_OF_FILE);
        }
        let bytes = data[offset..data.len().min(offset.saturating_add(count))].to_vec();
        state
            .handles
            .get_mut(&handle)
            .ok_or(STATUS_INVALID_HANDLE)?
            .offset += bytes.len();
        Ok(bytes)
    }

    pub(crate) fn write(
        &self,
        process_id: u32,
        handle: u32,
        bytes: &[u8],
    ) -> Result<usize, NtStatus> {
        let mut state = self.inner.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
        let open = state.handles.get(&handle).ok_or(STATUS_INVALID_HANDLE)?;
        if open.process_id != process_id {
            return Err(STATUS_INVALID_HANDLE);
        }
        if open.access & GENERIC_WRITE == 0 {
            return Err(STATUS_ACCESS_DENIED);
        }
        let (path, offset) = (open.path.clone(), open.offset);
        let end = offset
            .checked_add(bytes.len())
            .ok_or(STATUS_INVALID_PARAMETER)?;
        if end > MAX_VFS_FILE_SIZE {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let file = state
            .files
            .get_mut(&path)
            .ok_or(STATUS_OBJECT_NAME_NOT_FOUND)?;
        file.resize(file.len().max(end), 0);
        file[offset..end].copy_from_slice(bytes);
        state
            .handles
            .get_mut(&handle)
            .ok_or(STATUS_INVALID_HANDLE)?
            .offset = end;
        Ok(bytes.len())
    }

    /// Read-only diagnostic copy of the bytes written to a virtual Xbox file.
    /// Never opens a path on the host. The caller decides how much to display.
    pub(crate) fn snapshot_file(&self, name: &str) -> Option<Vec<u8>> {
        let path = Self::normalize(name).ok()?;
        let state = self.inner.lock().ok()?;
        state.files.get(&path).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
