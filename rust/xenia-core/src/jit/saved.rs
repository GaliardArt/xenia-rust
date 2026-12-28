//! Recompiled code kept between runs of a title.
//!
//! The host code of a region depends on the guest instructions, on this very program, on the
//! processor, and on where the entry table is. The last three make up a key; files with another
//! key are started anew. The instructions are compared whenever a region is taken from a file.
//!
//! A file holds the regions one behind the other. Its index says where, and for which address.

use super::Compiled;
use crate::fast_hash::{FastMap, content_hash};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::Mutex;

/// Beyond this much nothing is added.
const FULL: u64 = 1 << 30;
const INDEX_ENTRY: usize = 32;

#[derive(Clone, Copy)]
struct Place {
    start: u64,
    length: u32,
    sum: u64,
}

struct Files {
    regions: File,
    index: File,
    end: u64,
}

pub struct Saved {
    /// Of earlier runs, by entry.
    places: FastMap<u32, Vec<Place>>,
    regions: File,
    /// `None` if another process adds to the files, or there is no more room.
    adding: Mutex<Option<Files>>,
}

impl Saved {
    /// `path` without an extension names both files. `None` if they cannot be used.
    pub fn open(path: &Path, key: u64) -> Option<Self> {
        std::fs::create_dir_all(path.parent()?).ok()?;
        let (regions_path, index_path) =
            (path.with_extension("code"), path.with_extension("index"));
        let open = |path: &Path| {
            File::options()
                .read(true)
                .append(true)
                .create(true)
                .open(path)
                .ok()
        };
        let mut index = open(&index_path)?;
        // SAFETY: a plain call on an open file; the lock goes with it.
        let alone = unsafe { libc::flock(index.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        let regions = open(&regions_path)?;
        let mut bytes = Vec::new();
        index.read_to_end(&mut bytes).ok()?;
        let known = bytes.get(..8) == Some(&key.to_le_bytes()[..]);
        if !known {
            if !alone {
                return None;
            }
            index.set_len(0).ok()?;
            regions.set_len(0).ok()?;
            index.write_all(&key.to_le_bytes()).ok()?;
            bytes.clear();
        }
        let end = regions.metadata().ok()?.len();
        let mut places = FastMap::<u32, Vec<Place>>::default();
        let entries = bytes.get(8..).unwrap_or_default().chunks_exact(INDEX_ENTRY);
        let cut_short = !entries.remainder().is_empty();
        for entry in entries {
            let word = |at: usize| u64::from_le_bytes(entry[at..at + 8].try_into().expect("eight"));
            let place = Place {
                start: word(8),
                length: word(0) as u32,
                sum: word(16),
            };
            // The last run may have ended before everything was written.
            let whole = content_hash(&entry[..24]) == word(24);
            if whole && place.start.saturating_add(place.length.into()) <= end {
                let at = (word(0) >> 32) as u32;
                places.entry(at).or_default().push(place);
            }
        }
        if cut_short && alone {
            let whole = (bytes.len() - 8) / INDEX_ENTRY * INDEX_ENTRY + 8;
            index.set_len(whole as u64).ok()?;
        }
        // Has the system read the file ahead of its use.
        if let Ok(file) = File::open(&regions_path) {
            let read = move || std::io::copy(&mut &file, &mut std::io::sink());
            let _ = std::thread::Builder::new()
                .name("jit-saved".to_owned())
                .spawn(read);
        }
        let adding = alone.then_some(Files {
            regions: regions.try_clone().ok()?,
            index,
            end,
        });
        Some(Self {
            places,
            regions,
            adding: Mutex::new(adding),
        })
    }

    /// The region of an earlier run for `entry`, if the guest's instructions are still the same.
    pub fn find(&self, entry: u32, fetch: impl Fn(u32) -> Option<u32>) -> Option<Compiled> {
        self.places.get(&entry)?.iter().rev().find_map(|place| {
            let mut bytes = vec![0; place.length as usize];
            self.regions.read_exact_at(&mut bytes, place.start).ok()?;
            if content_hash(&bytes) != place.sum {
                return None;
            }
            let compiled = decode(&bytes)?;
            compiled.is_current(&fetch).then_some(compiled)
        })
    }

    /// Keeps a region for the next run. Failing to only means compiling it again.
    pub fn add(&self, entry: u32, compiled: &Compiled) {
        let bytes = encode(compiled);
        let Ok(mut adding) = self.adding.lock() else {
            return;
        };
        let Some(files) = &mut *adding else { return };
        let mut line = Vec::with_capacity(INDEX_ENTRY);
        line.extend((u64::from(entry) << 32 | bytes.len() as u64).to_le_bytes());
        line.extend(files.end.to_le_bytes());
        line.extend(content_hash(&bytes).to_le_bytes());
        line.extend(content_hash(&line).to_le_bytes());
        let written = files.end + bytes.len() as u64 <= FULL
            && files.regions.write_all(&bytes).is_ok()
            && files.index.write_all(&line).is_ok();
        files.end += bytes.len() as u64;
        if !written {
            *adding = None;
        }
    }
}

fn encode(compiled: &Compiled) -> Vec<u8> {
    let counts = [
        compiled.own,
        compiled.code.len(),
        compiled.entries.len(),
        compiled.host_code.len(),
    ];
    let words = counts
        .into_iter()
        .map(|count| count as u32)
        .chain(compiled.code.iter().flat_map(|(pc, word)| [*pc, *word]))
        .chain(compiled.entries.iter().copied());
    let mut bytes: Vec<u8> = words.flat_map(u32::to_le_bytes).collect();
    bytes.extend_from_slice(&compiled.host_code);
    bytes
}

fn decode(bytes: &[u8]) -> Option<Compiled> {
    let (counts, rest) = bytes.split_at_checked(16)?;
    let words = |bytes: &[u8]| -> Vec<u32> {
        bytes
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes(word.try_into().expect("four bytes")))
            .collect()
    };
    let counts: Vec<usize> = words(counts)
        .into_iter()
        .map(|count| count as usize)
        .collect();
    let (code, rest) = rest.split_at_checked(counts[1] * 8)?;
    let (entries, host_code) = rest.split_at_checked(counts[2] * 4)?;
    (host_code.len() == counts[3] && counts[0] <= counts[1]).then(|| Compiled {
        host_code: host_code.to_vec(),
        code: words(code)
            .chunks_exact(2)
            .map(|pair| (pair[0], pair[1]))
            .collect(),
        own: counts[0],
        entries: words(entries),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(host: u8) -> Compiled {
        Compiled {
            host_code: vec![host; 5],
            code: vec![(0x100, 7), (0x104, 8), (0x200, 9)],
            own: 2,
            entries: vec![0x100],
        }
    }

    fn guest(pc: u32) -> Option<u32> {
        Some(match pc {
            0x100 => 7,
            0x104 => 8,
            _ => 9,
        })
    }

    #[test]
    fn regions_come_back_only_for_the_same_code_and_program() {
        let directory = std::env::temp_dir().join(format!("xenia-code-{}", std::process::id()));
        let path = directory.join("title");
        let saved = Saved::open(&path, 1).unwrap();
        assert!(saved.find(0x100, guest).is_none());
        saved.add(0x100, &region(1));
        // Nobody else may add meanwhile.
        assert!(
            Saved::open(&path, 1)
                .unwrap()
                .adding
                .lock()
                .unwrap()
                .is_none()
        );
        assert!(Saved::open(&path, 2).is_none());
        drop(saved);

        let saved = Saved::open(&path, 1).unwrap();
        let found = saved.find(0x100, guest).unwrap();
        assert_eq!(found.host_code, [1; 5]);
        assert_eq!((found.own, found.code.len()), (2, 3));
        assert_eq!(found.entries, [0x100]);
        assert!(saved.find(0x104, guest).is_none());
        assert!(saved.find(0x100, |_| Some(7)).is_none());
        drop(saved);

        // A damaged region is not used, and neither is half a line of the index.
        let file = File::options()
            .write(true)
            .open(path.with_extension("code"));
        file.unwrap().write_all_at(&[9], 20).unwrap();
        let mut index = File::options()
            .append(true)
            .open(path.with_extension("index"))
            .unwrap();
        index.write_all(&[1; 10]).unwrap();
        drop(index);
        let saved = Saved::open(&path, 1).unwrap();
        assert!(saved.find(0x100, guest).is_none());
        saved.add(0x100, &region(2));
        drop(saved);
        let saved = Saved::open(&path, 1).unwrap();
        assert_eq!(saved.find(0x100, guest).unwrap().host_code, [2; 5]);
        drop(saved);

        // Another program.
        let saved = Saved::open(&path, 2).unwrap();
        assert!(saved.find(0x100, guest).is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
