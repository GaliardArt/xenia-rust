//! Synthetic content, built byte by byte. No game data is involved.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use xenia_content::ContentManager;
use xenia_content::manager::Game;
use xenia_content::queue::{ImportRequest, Job, JobStatus};

pub const TITLE: u32 = 0x5841_1234;
pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot really a picture";
const SECTOR: usize = 2048;

pub fn xex(title_id: u32, disc: u8, discs: u8) -> Vec<u8> {
    let mut out = vec![0; 256];
    out[..4].copy_from_slice(b"XEX2");
    out[0x14..0x18].copy_from_slice(&2_u32.to_be_bytes());
    out[24..28].copy_from_slice(&0x0001_0100_u32.to_be_bytes());
    out[32..36].copy_from_slice(&0x0004_0006_u32.to_be_bytes());
    out[36..40].copy_from_slice(&0x80_u32.to_be_bytes());
    out[0x80..0x84].copy_from_slice(&0xAABB_CCDD_u32.to_be_bytes());
    out[0x8C..0x90].copy_from_slice(&title_id.to_be_bytes());
    out[0x92] = disc;
    out[0x93] = discs;
    out
}

fn record(links: [u16; 2], sector: u32, length: u32, attributes: u8, name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(links[0].to_le_bytes());
    out.extend(links[1].to_le_bytes());
    out.extend(sector.to_le_bytes());
    out.extend(length.to_le_bytes());
    out.push(attributes);
    out.push(name.len() as u8);
    out.extend(name.as_bytes());
    out.resize(out.len().next_multiple_of(4), 0xFF);
    out
}

/// `media\a.bin` plus an executable called `main` in the root. `seed` makes contents differ.
pub fn iso_with(main: &str, executable: &[u8], seed: u8) -> Vec<u8> {
    let mut out = vec![0; 64 * SECTOR];
    let at = 32 * SECTOR;
    out[at..at + 20].copy_from_slice(b"MICROSOFT*XBOX*MEDIA");
    out[at + 0x14..at + 0x18].copy_from_slice(&34_u32.to_le_bytes());
    out[at + 0x18..at + 0x1C].copy_from_slice(&2048_u32.to_le_bytes());
    let length = executable.len() as u32;
    let next = (record([0, 0], 0, 0, 0, main).len() / 4) as u16;
    let mut root = record([0, next], 36, length, 0x20, main);
    root.extend(record([0, 0], 35, 2048, 0x10, "media"));
    out[34 * SECTOR..34 * SECTOR + root.len()].copy_from_slice(&root);
    let media = record([0, 0], 40, 24 * 2048, 0x20, "a.bin");
    out[35 * SECTOR..35 * SECTOR + media.len()].copy_from_slice(&media);
    out[36 * SECTOR..36 * SECTOR + executable.len()].copy_from_slice(executable);
    out[40 * SECTOR..].fill(seed);
    out
}

pub fn iso(seed: u8) -> Vec<u8> {
    iso_with("default.xex", &xex(TITLE, 1, 2), seed)
}

pub fn package(content_type: u32, name: &str, data_files: Option<u32>) -> Vec<u8> {
    let mut out = vec![0; 0xE000];
    let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, b"LIVE");
    put(0x340, &0x971A_u32.to_be_bytes());
    put(0x344, &content_type.to_be_bytes());
    put(0x360, &TITLE.to_be_bytes());
    put(0x379, &[0x24]);
    if let Some(count) = data_files {
        put(0x39D, &count.to_be_bytes());
        put(0x3A9, &1_u32.to_be_bytes());
    }
    let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
    put(0x411, &name);
    put(0x1712, &(PNG.len() as u32).to_be_bytes());
    put(0x171A, PNG);
    out
}

pub fn write_god(folder: &Path) -> PathBuf {
    let header = write(folder, "ABCDEF", &package(0x7000, "On Demand", Some(3)));
    let data = folder.join("ABCDEF.data");
    write(&data, "Data0000", &[1; 5000]);
    write(&data, "Data0001", &[2; 5000]);
    write(&data, "Data0002", &[3; 700]);
    header
}

pub fn write(folder: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    fs::create_dir_all(folder).unwrap();
    let path = folder.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

pub struct Setup {
    pub folder: tempfile::TempDir,
}

impl Setup {
    pub fn new() -> Self {
        Self {
            folder: tempfile::tempdir().unwrap(),
        }
    }

    pub fn library(&self) -> PathBuf {
        self.folder.path().join("library")
    }

    pub fn source(&self) -> PathBuf {
        self.folder.path().join("my games")
    }

    pub fn open(&self) -> ContentManager {
        ContentManager::open(&self.library()).unwrap()
    }

    pub fn start(&self) -> ContentManager {
        let mut manager = self.open();
        manager.start();
        manager
    }
}

pub fn wait(manager: &ContentManager, job: &Job) -> Job {
    let job = manager.wait(job.id, Duration::from_secs(60)).unwrap();
    assert_ne!(job.status, JobStatus::Running, "timed out");
    job
}

pub fn import(manager: &ContentManager, request: ImportRequest) -> Game {
    let job = wait(manager, &manager.import(request).unwrap());
    assert_eq!(job.status, JobStatus::Completed, "{:?}", job.error);
    manager.game(&job.game_id.unwrap()).unwrap()
}

pub fn failure(manager: &ContentManager, request: ImportRequest) -> String {
    let job = wait(manager, &manager.import(request).unwrap());
    assert_eq!(job.status, JobStatus::Failed);
    job.error.unwrap().code
}
