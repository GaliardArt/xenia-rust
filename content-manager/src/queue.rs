//! Operations that take time. The queue is saved, so closing the program loses nothing: a job
//! that was running goes back to the queue.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::catalog::SCHEMA_VERSION;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// Copy into the library; the original is left untouched.
    #[default]
    Copy,
    /// Only catalog the file where it is.
    Reference,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportRequest {
    pub path: PathBuf,
    #[serde(default)]
    pub mode: ImportMode,
    /// Replaces the title found in the content.
    #[serde(default)]
    pub title: Option<String>,
    /// If given, the import fails unless the content matches.
    #[serde(default)]
    pub title_id: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
}

impl ImportRequest {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            mode: ImportMode::default(),
            title: None,
            title_id: None,
            sha256: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Operation {
    Import(ImportRequest),
    Verify { game_id: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct JobError {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub operation: Operation,
    pub status: JobStatus,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub created_at: u64,
    pub finished_at: Option<u64>,
    /// The game created or checked.
    pub game_id: Option<String>,
    pub error: Option<JobError>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Queue {
    pub schema_version: u32,
    pub next_id: u64,
    /// Pending jobs in execution order, and the history of finished ones.
    pub jobs: Vec<Job>,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            next_id: 1,
            jobs: Vec::new(),
        }
    }
}

impl Queue {
    pub fn get(&self, id: u64) -> Option<&Job> {
        self.jobs.iter().find(|job| job.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }
}
