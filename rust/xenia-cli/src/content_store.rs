//! Saved games on the host: the guest's content packages, one directory each, and what titles
//! store in the profile.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use xenia_core::kernel::KernelRuntime;
use xenia_core::vfs::ContentSnapshot;

/// Keeps the guest's content in a host directory, also while the title runs.
pub struct ContentStore {
    directory: PathBuf,
    /// What the directory holds.
    saved: ContentSnapshot,
    saved_revision: u64,
    /// The revision seen last, and when it was first seen.
    latest: (u64, Instant),
    next_look: Instant,
    /// One file per profile setting of this title.
    settings_directory: PathBuf,
    settings: BTreeMap<u32, Vec<u8>>,
}

impl ContentStore {
    const LOOK_EVERY: Duration = Duration::from_millis(250);
    /// A title writes a save in several calls; it is stored once it has stopped changing.
    const QUIET: Duration = Duration::from_secs(1);

    /// Loads the directory into the guest.
    pub fn open(
        directory: PathBuf,
        title: u32,
        runtime: &KernelRuntime,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        // Outside the four levels of a content package, so never taken for one.
        let settings_directory = directory.join(format!("profile-settings/{title:08x}"));
        let settings = read_settings(&settings_directory)?;
        runtime.restore_profile_settings(&settings);
        let saved = read_content_directory(&directory)?;
        runtime
            .restore_guest_content(&saved)
            .map_err(|status| io::Error::other(format!("content restore: 0x{status:08X}")))?;
        println!(
            "probe-title: restored {} content package(s), {} file(s) from the content directory",
            saved.packages.len(),
            saved.files.len()
        );
        let revision = runtime.guest_content_revision();
        let now = Instant::now();
        Ok(Self {
            directory,
            saved,
            saved_revision: revision,
            latest: (revision, now),
            next_look: now,
            settings_directory,
            settings,
        })
    }

    /// Stores new content once the guest has finished writing it.
    pub fn poll(&mut self, runtime: &KernelRuntime) -> Result<(), Box<dyn std::error::Error>> {
        let now = Instant::now();
        if now < self.next_look {
            return Ok(());
        }
        self.next_look = now + Self::LOOK_EVERY;
        self.save_settings(runtime)?;
        let revision = runtime.guest_content_revision();
        if revision != self.latest.0 {
            self.latest = (revision, now);
        } else if revision != self.saved_revision && now - self.latest.1 >= Self::QUIET {
            if let Err(error) = self.save(runtime) {
                // The game goes on, and the next look tries again.
                eprintln!("probe-title: the saved games could not be written: {error}");
                self.latest.1 = now;
            }
        }
        Ok(())
    }

    fn save_settings(&mut self, runtime: &KernelRuntime) -> io::Result<()> {
        let settings = runtime.profile_settings();
        if settings != self.settings {
            write_settings(&self.settings_directory, &self.settings, &settings)?;
            self.settings = settings;
        }
        Ok(())
    }

    /// Makes the directory match the guest's content.
    pub fn save(&mut self, runtime: &KernelRuntime) -> Result<(), Box<dyn std::error::Error>> {
        self.save_settings(runtime)?;
        let revision = runtime.guest_content_revision();
        if revision == self.saved_revision {
            return Ok(());
        }
        let content = runtime.guest_content_snapshot();
        update_content_directory(&self.directory, &self.saved, &content)?;
        println!(
            "probe-title: saved {} content package(s), {} file(s) to the content directory",
            content.packages.len(),
            content.files.len()
        );
        self.saved = content;
        self.saved_revision = revision;
        Ok(())
    }
}

/// Writes what differs from `old`, and removes what `old` had and `new` lacks. Anything else in
/// the directory is left alone.
fn update_content_directory(
    root: &Path,
    old: &ContentSnapshot,
    new: &ContentSnapshot,
) -> Result<(), Box<dyn std::error::Error>> {
    let changed = ContentSnapshot {
        packages: new.packages.clone(),
        files: new
            .files
            .iter()
            .filter(|file| !old.files.contains(file))
            .cloned()
            .collect(),
    };
    write_content_directory(root, &changed)?;
    for (path, _) in &old.files {
        if !new.files.iter().any(|(kept, _)| kept == path) {
            ignore_missing(std::fs::remove_file(host_path(root, path)?))?;
        }
    }
    for package in &old.packages {
        if !new.packages.contains(package) {
            remove_empty_directories(&host_path(root, package)?)?;
        }
    }
    Ok(())
}

fn read_settings(directory: &Path) -> io::Result<BTreeMap<u32, Vec<u8>>> {
    let mut settings = BTreeMap::new();
    let entries = match std::fs::read_dir(directory) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(settings),
        other => other?,
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let id = name
            .strip_suffix(".bin")
            .and_then(|id| u32::from_str_radix(id, 16).ok());
        if let Some(id) = id
            && entry.file_type()?.is_file()
        {
            settings.insert(id, std::fs::read(entry.path())?);
        }
    }
    Ok(settings)
}

/// Writes the settings that differ from `old`; titles cannot remove one.
fn write_settings(
    directory: &Path,
    old: &BTreeMap<u32, Vec<u8>>,
    new: &BTreeMap<u32, Vec<u8>>,
) -> io::Result<()> {
    std::fs::create_dir_all(directory)?;
    for (id, value) in new {
        if old.get(id) != Some(value) {
            let target = directory.join(format!("{id:08x}.bin"));
            let temporary = target.with_extension("tmp");
            std::fs::write(&temporary, value)?;
            std::fs::rename(&temporary, &target)?;
        }
    }
    Ok(())
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Removes a directory whose files are gone; one that still holds something stays.
fn remove_empty_directories(directory: &Path) -> io::Result<()> {
    let entries = match std::fs::read_dir(directory) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            remove_empty_directories(&entry.path())?;
        }
    }
    if std::fs::read_dir(directory)?.next().is_none() {
        std::fs::remove_dir(directory)?;
    }
    Ok(())
}

/// Where a guest content path lives below `root`; refuses anything that would leave it.
fn host_path(root: &Path, guest: &str) -> io::Result<PathBuf> {
    let tail = guest
        .strip_prefix("hdd:\\content\\")
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "path outside the content root"))?;
    let mut path = root.to_path_buf();
    for part in tail.split('\\') {
        if part.is_empty() || part == ".." || part == "." {
            return Err(io::Error::new(ErrorKind::InvalidInput, "bad content path"));
        }
        path.push(part);
    }
    Ok(path)
}

/// Reads a content directory written by [`write_content_directory`]:
/// `<scope>/<title>/<type>/<package>/...`. Symlinks are not followed.
fn read_content_directory(root: &Path) -> Result<ContentSnapshot, Box<dyn std::error::Error>> {
    let mut snapshot = ContentSnapshot::default();
    if !root.exists() {
        return Ok(snapshot);
    }
    fn walk(
        directory: &Path,
        guest_prefix: &str,
        depth: usize,
        snapshot: &mut ContentSnapshot,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut entries: Vec<_> = std::fs::read_dir(directory)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let kind = entry.file_type()?;
            let guest = format!("{guest_prefix}{name}");
            if kind.is_dir() {
                // A package, or a directory a title made in one.
                if depth >= 3 {
                    snapshot.packages.push(guest.clone());
                }
                walk(&entry.path(), &format!("{guest}\\"), depth + 1, snapshot)?;
            } else if kind.is_file() && depth >= 4 {
                snapshot.files.push((guest, std::fs::read(entry.path())?));
            }
        }
        Ok(())
    }
    walk(root, "hdd:\\content\\", 0, &mut snapshot)?;
    Ok(snapshot)
}

/// Writes the guest content below `root`, one host directory per package.
fn write_content_directory(
    root: &Path,
    snapshot: &ContentSnapshot,
) -> Result<(), Box<dyn std::error::Error>> {
    for package in &snapshot.packages {
        std::fs::create_dir_all(host_path(root, package)?)?;
    }
    for (path, bytes) in &snapshot.files {
        let target = host_path(root, path)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temporary = target.with_extension("xenia-tmp");
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, &target)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_directories_round_trip_through_the_host() {
        let root = std::env::temp_dir().join(format!("xenia-content-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let package = "hdd:\\content\\0000000000000000\\5853444b\\00000001\\slot1";
        let snapshot = ContentSnapshot {
            packages: vec![
                package.to_owned(),
                format!("{package}\\sub"),
                format!("{package}2"),
            ],
            files: vec![(format!("{package}\\sub\\a.dat"), b"payload".to_vec())],
        };
        write_content_directory(&root, &snapshot).unwrap();
        assert!(
            root.join("0000000000000000/5853444b/00000001/slot12")
                .is_dir()
        );
        assert_eq!(
            std::fs::read(root.join("0000000000000000/5853444b/00000001/slot1/sub/a.dat")).unwrap(),
            b"payload"
        );
        let loaded = read_content_directory(&root).unwrap();
        assert_eq!(loaded.packages, snapshot.packages);
        assert_eq!(loaded.files, snapshot.files);
        // A path that tries to leave the content root is refused.
        let escaping = ContentSnapshot {
            packages: vec!["hdd:\\content\\..\\escape".to_owned()],
            files: Vec::new(),
        };
        assert!(write_content_directory(&root, &escaping).is_err());
        assert!(!root.join("../escape").exists());
        let _ = std::fs::remove_dir_all(&root);
        assert!(read_content_directory(&root).unwrap().packages.is_empty());
    }

    #[test]
    fn profile_settings_survive_and_are_not_taken_for_saves() {
        let root = std::env::temp_dir().join(format!("xenia-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let directory = root.join("profile-settings/584107e5");
        assert!(read_settings(&directory).unwrap().is_empty());
        let mut settings =
            BTreeMap::from([(0x63E8_3FFF, vec![1, 2, 3]), (0x1004_0018, vec![0; 8])]);
        write_settings(&directory, &BTreeMap::new(), &settings).unwrap();
        let old = settings.clone();
        settings.insert(0x63E8_3FFF, vec![9]);
        write_settings(&directory, &old, &settings).unwrap();
        assert_eq!(read_settings(&directory).unwrap(), settings);
        let content = read_content_directory(&root).unwrap();
        assert!(content.packages.is_empty() && content.files.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn deleted_saves_disappear_and_foreign_files_stay() {
        let root = std::env::temp_dir().join(format!("xenia-content-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let save = |name: &str| format!("hdd:\\content\\0\\title\\1\\{name}");
        let old = ContentSnapshot {
            packages: vec![save("a"), save("b")],
            files: vec![
                (format!("{}\\sub\\x", save("a")), b"1".to_vec()),
                (format!("{}\\y", save("b")), b"2".to_vec()),
            ],
        };
        update_content_directory(&root, &ContentSnapshot::default(), &old).unwrap();
        std::fs::write(root.join("0/title/1/note"), b"mine").unwrap();
        let new = ContentSnapshot {
            packages: vec![save("b")],
            files: vec![(format!("{}\\y", save("b")), b"3".to_vec())],
        };
        update_content_directory(&root, &old, &new).unwrap();
        assert!(!root.join("0/title/1/a").exists());
        assert_eq!(std::fs::read(root.join("0/title/1/b/y")).unwrap(), b"3");
        assert_eq!(std::fs::read(root.join("0/title/1/note")).unwrap(), b"mine");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
