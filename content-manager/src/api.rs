//! The contract other programs use, independent of how the manager works inside. See
//! `docs/API.md`. A Rust program calls [`handle`]; any other sends the same messages as JSON,
//! one per line, to `xenia-content serve`.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::queue::ImportRequest;
use crate::{ContentManager, Error, Result};

/// Changes only when an existing client would break; additions keep the number.
pub const API_VERSION: u64 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    Info,
    ListGames,
    GetGame { id: String },
    RenameGame { id: String, title: String },
    RemoveGame { id: String, delete_files: bool },
    PrepareLaunch { id: String },
    RecordPlayed { id: String },
    Scan { path: PathBuf },
    Import(ImportRequest),
    ImportManifest { path: PathBuf },
    VerifyGame { id: String },
    ListJobs,
    GetJob { id: u64 },
    PauseJob { id: u64 },
    ResumeJob { id: u64 },
    CancelJob { id: u64 },
    ClearHistory,
}

/// Runs a request and returns its `result`.
pub fn handle(manager: &ContentManager, request: Request) -> Result<Value> {
    match request {
        Request::Info => to_json(json!({
            "name": "xenia-content",
            "version": env!("CARGO_PKG_VERSION"),
            "api_version": API_VERSION,
            "library": manager.root(),
        })),
        Request::ListGames => to_json(manager.games()?),
        Request::GetGame { id } => to_json(manager.game(&id)?),
        Request::RenameGame { id, title } => to_json(manager.rename(&id, &title)?),
        Request::RemoveGame { id, delete_files } => to_json(manager.remove(&id, delete_files)?),
        Request::PrepareLaunch { id } => to_json(manager.prepare_launch(&id)?),
        Request::RecordPlayed { id } => to_json(manager.record_played(&id)?),
        Request::Scan { path } => to_json(manager.scan(&path)?),
        Request::Import(request) => to_json(manager.import(request)?),
        Request::ImportManifest { path } => to_json(manager.import_manifest(&path)?),
        Request::VerifyGame { id } => to_json(manager.verify(&id)?),
        Request::ListJobs => to_json(manager.jobs()),
        Request::GetJob { id } => to_json(manager.job(id)?),
        Request::PauseJob { id } => to_json(manager.pause(id)?),
        Request::ResumeJob { id } => to_json(manager.resume(id)?),
        Request::CancelJob { id } => to_json(manager.cancel(id)?),
        Request::ClearHistory => to_json(manager.clear_history()?),
    }
}

/// Answers one JSON message. Always returns a response, also for a message it cannot read.
pub fn handle_json(manager: &ContentManager, message: &str) -> Value {
    let (id, result) = match serde_json::from_str::<Value>(message) {
        Ok(message) => {
            let id = message.get("id").cloned().unwrap_or_default();
            (id, parse(message).and_then(|r| handle(manager, r)))
        }
        Err(error) => (Value::Null, Err(Error::InvalidRequest(error.to_string()))),
    };
    match result {
        Ok(result) => json!({ "version": API_VERSION, "id": id, "result": result }),
        Err(error) => json!({
            "version": API_VERSION,
            "id": id,
            "error": { "code": error.code(), "message": error.to_string() },
        }),
    }
}

/// Answers messages until the input ends.
pub fn serve(
    manager: &ContentManager,
    input: impl BufRead,
    mut output: impl Write,
) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if !line.trim().is_empty() {
            writeln!(output, "{}", handle_json(manager, &line))?;
            output.flush()?;
        }
    }
    Ok(())
}

fn parse(mut message: Value) -> Result<Request> {
    let fields = message
        .as_object_mut()
        .ok_or_else(|| Error::InvalidRequest("the message is not an object".into()))?;
    match fields.get("version").and_then(Value::as_u64) {
        Some(API_VERSION) => {}
        Some(other) => return Err(Error::UnsupportedVersion(format!("API version {other}"))),
        None => return Err(Error::InvalidRequest("version is missing".into())),
    }
    // Methods without parameters accept `params` left out, null or empty.
    let empty = |params: &Value| {
        params.is_null() || params.as_object().is_some_and(serde_json::Map::is_empty)
    };
    if fields.get("params").is_some_and(empty) {
        fields.remove("params");
    }
    serde_json::from_value(message).map_err(|e| Error::InvalidRequest(e.to_string()))
}

fn to_json(value: impl Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| Error::InvalidRequest(e.to_string()))
}
