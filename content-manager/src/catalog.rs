//! The catalog: what is known about each game. It lives in its own file and never changes the
//! game files.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::format::{ContentKind, Format};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Catalog {
    pub schema_version: u32,
    pub games: Vec<GameEntry>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            games: Vec::new(),
        }
    }
}

impl Catalog {
    pub fn get(&self, id: &str) -> Option<&GameEntry> {
        self.games.iter().find(|game| game.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut GameEntry> {
        self.games.iter_mut().find(|game| game.id == id)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct GameEntry {
    /// First 16 digits of `sha256`: the same content always has the same id.
    pub id: String,
    pub title: String,
    pub title_id: Option<String>,
    pub media_id: Option<String>,
    pub disc_number: u8,
    pub disc_count: u8,
    pub format: Format,
    pub kind: ContentKind,
    pub storage: Storage,
    pub size: u64,
    pub sha256: String,
    /// Unix time in seconds, like every time in the catalog.
    pub added_at: u64,
    pub verification: Option<Verification>,
    pub last_played_at: Option<u64>,
    pub play_count: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Storage {
    /// Copied into the library; `folder` is relative to `games/`.
    Managed { folder: String },
    /// Left where the user keeps it. The Content Manager never moves or deletes it.
    Referenced { path: PathBuf },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Verification {
    pub at: u64,
    pub ok: bool,
    pub error: Option<String>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
