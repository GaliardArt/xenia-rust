use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use serde_json::Value;
use xenia_content::api::{self, Request};
use xenia_content::manager::Game;
use xenia_content::queue::{ImportMode, ImportRequest, Job, JobStatus};
use xenia_content::{ContentManager, Error, Result};

const HELP: &str = "\
xenia-content: local game library for Xenia Rust

Usage: xenia-content [--root FOLDER] COMMAND

Library
  list                         games in the library
  info ID                      everything known about a game (JSON)
  rename ID TITLE              change the title shown
  remove ID [--delete-files]   take a game out; --delete-files confirms deleting the copy
  launch ID                    how the Core opens the game (JSON); starts nothing
Import
  scan FOLDER                  games found in a folder (JSON); imports nothing
  import FILE [--reference] [--title TITLE] [--sha256 HASH]
                               copy a game into the library, or only catalog it in place
  import-manifest FILE         import the local files described by a JSON manifest
Operations
  verify ID | verify --all     check games against the hash taken on import
  jobs                         queue and history
  run                          continue pending operations
  pause JOB | resume JOB | cancel JOB
  clear-history
  serve                        answer JSON messages on standard input (docs/API.md)

The library is $XENIA_CONTENT_DIR, or `xenia-rust/library` in the user's data folder.
";

fn main() -> ExitCode {
    let mut arguments: Vec<String> = match std::env::args_os()
        .skip(1)
        .map(std::ffi::OsString::into_string)
        .collect()
    {
        Ok(arguments) => arguments,
        Err(_) => {
            eprintln!("error: arguments must be valid UTF-8");
            return ExitCode::from(2);
        }
    };
    if arguments.is_empty() || matches!(arguments[0].as_str(), "help" | "--help" | "-h") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if matches!(arguments[0].as_str(), "--version" | "-V") {
        println!("xenia-content {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    match run(&mut arguments) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(if matches!(error, Error::InvalidRequest(_)) {
                2
            } else {
                1
            })
        }
    }
}

/// Returns whether every operation it waited for succeeded.
fn run(arguments: &mut Vec<String>) -> Result<bool> {
    let root = match take_value(arguments, "--root")? {
        Some(root) => PathBuf::from(root),
        None => default_root()?,
    };
    if arguments.is_empty() {
        return Err(usage("missing command"));
    }
    let command = arguments.remove(0);
    let command = command.as_str();

    // Read the whole command line before touching the library.
    let request = match command {
        "import" => {
            let title = take_value(arguments, "--title")?;
            let sha256 = take_value(arguments, "--sha256")?;
            let reference = take_flag(arguments, "--reference");
            let mut request = ImportRequest::new(take(arguments, "FILE")?);
            request.title = title;
            request.sha256 = sha256;
            if reference {
                request.mode = ImportMode::Reference;
            }
            Some(Request::Import(request))
        }
        "remove" => {
            let delete_files = take_flag(arguments, "--delete-files");
            let id = take(arguments, "ID")?;
            Some(Request::RemoveGame { id, delete_files })
        }
        "verify" if !take_flag(arguments, "--all") => Some(Request::VerifyGame {
            id: take(arguments, "ID")?,
        }),
        "info" => Some(Request::GetGame {
            id: take(arguments, "ID")?,
        }),
        "rename" => Some(Request::RenameGame {
            id: take(arguments, "ID")?,
            title: take(arguments, "TITLE")?,
        }),
        "launch" => Some(Request::PrepareLaunch {
            id: take(arguments, "ID")?,
        }),
        "scan" => Some(Request::Scan {
            path: take(arguments, "FOLDER")?.into(),
        }),
        "import-manifest" => Some(Request::ImportManifest {
            path: take(arguments, "FILE")?.into(),
        }),
        "pause" => Some(Request::PauseJob {
            id: take_job(arguments)?,
        }),
        "resume" => Some(Request::ResumeJob {
            id: take_job(arguments)?,
        }),
        "cancel" => Some(Request::CancelJob {
            id: take_job(arguments)?,
        }),
        "clear-history" => Some(Request::ClearHistory),
        "list" | "verify" | "jobs" | "run" | "serve" => None,
        other => return Err(usage(&format!("unknown command {other}"))),
    };
    if let Some(extra) = arguments.first() {
        return Err(usage(&format!("unexpected argument {extra}")));
    }

    let mut manager = ContentManager::open(&root)?;
    match command {
        "list" => print_games(&manager.games()?),
        "jobs" => manager.jobs().iter().for_each(print_job),
        "serve" => {
            manager.start();
            let stdin = std::io::stdin().lock();
            api::serve(&manager, stdin, std::io::stdout().lock())
                .map_err(|e| Error::io("standard input/output", e))?;
        }
        "run" => return Ok(follow(&mut manager)),
        "verify" => {
            if let Some(request) = request {
                api::handle(&manager, request)?;
            } else {
                for game in manager.games()? {
                    match manager.verify(&game.entry.id) {
                        Ok(_) | Err(Error::Conflict(_)) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
            return Ok(follow(&mut manager));
        }
        _ => {
            let Some(request) = request else {
                return Ok(true);
            };
            let result = api::handle(&manager, request)?;
            match command {
                "import" | "resume" => return Ok(follow(&mut manager)),
                "import-manifest" => {
                    let problems = result["problems"].as_array().map_or(&[][..], Vec::as_slice);
                    for problem in problems {
                        eprintln!("skipped {}: {}", problem["path"], problem["message"]);
                    }
                    return Ok(follow(&mut manager) && problems.is_empty());
                }
                "info" | "launch" | "scan" => print_json(&result),
                _ => println!("ok"),
            }
        }
    }
    Ok(true)
}

/// Runs the pending jobs, showing progress, and reports how each one ended.
fn follow(manager: &mut ContentManager) -> bool {
    let pending: Vec<u64> = manager
        .jobs()
        .iter()
        .filter(|job| job.status == JobStatus::Queued)
        .map(|job| job.id)
        .collect();
    let terminal = std::io::stderr().is_terminal();
    manager.start();
    let mut success = true;
    for id in pending {
        while let Ok(job) = manager.wait(id, Duration::from_millis(250)) {
            if terminal {
                eprint!("\r\x1b[Kjob {id}: {}%", percent(&job));
                let _ = std::io::stderr().flush();
            }
            if !matches!(job.status, JobStatus::Queued | JobStatus::Running) {
                if terminal {
                    eprint!("\r\x1b[K");
                }
                print_job(&job);
                success &= job.status == JobStatus::Completed;
                break;
            }
        }
    }
    success
}

fn percent(job: &Job) -> u64 {
    (job.done_bytes * 100)
        .checked_div(job.total_bytes)
        .unwrap_or(0)
        .min(100)
}

fn print_job(job: &Job) {
    use xenia_content::queue::Operation;
    let what = match &job.operation {
        Operation::Import(request) => format!("import {}", request.path.display()),
        Operation::Verify { game_id } => format!("verify {game_id}"),
    };
    let status = format!("{:?}", job.status).to_lowercase();
    print!("job {}  {status}  {}%  {what}", job.id, percent(job));
    match (&job.error, &job.game_id) {
        (Some(error), _) => println!("  ({})", error.message),
        (None, Some(id)) => println!("  -> {id}"),
        _ => println!(),
    }
}

fn print_games(games: &[Game]) {
    if games.is_empty() {
        println!("The library is empty.");
    }
    for game in games {
        let entry = &game.entry;
        print!(
            "{}  {}  {:?}  {:.2} GB  {}",
            entry.id,
            entry.title_id.as_deref().unwrap_or("--------"),
            entry.format,
            entry.size as f64 / 1e9,
            entry.title
        );
        if entry.disc_count > 1 {
            print!("  [disc {}/{}]", entry.disc_number, entry.disc_count);
        }
        if !game.available {
            print!("  [missing]");
        } else if entry.verification.as_ref().is_some_and(|v| !v.ok) {
            print!("  [damaged]");
        }
        println!();
    }
}

fn print_json(value: &Value) {
    println!("{value:#}");
}

fn default_root() -> Result<PathBuf> {
    let variable = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    if let Some(root) = variable("XENIA_CONTENT_DIR") {
        return Ok(root.into());
    }
    let data = if cfg!(windows) {
        variable("LOCALAPPDATA").map(PathBuf::from)
    } else {
        variable("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(Path::new(&variable("HOME")?).join(".local/share")))
    };
    data.map(|data| data.join("xenia-rust").join("library"))
        .ok_or_else(|| usage("no user data folder; use --root"))
}

fn usage(message: &str) -> Error {
    Error::InvalidRequest(format!("{message} (see xenia-content --help)"))
}

fn take(arguments: &mut Vec<String>, name: &str) -> Result<String> {
    if arguments.is_empty() {
        return Err(usage(&format!("missing {name}")));
    }
    Ok(arguments.remove(0))
}

fn take_job(arguments: &mut Vec<String>) -> Result<u64> {
    take(arguments, "JOB")?
        .parse()
        .map_err(|_| usage("JOB must be a number"))
}

fn take_flag(arguments: &mut Vec<String>, name: &str) -> bool {
    let position = arguments.iter().position(|argument| argument == name);
    position.map(|at| arguments.remove(at)).is_some()
}

fn take_value(arguments: &mut Vec<String>, name: &str) -> Result<Option<String>> {
    let Some(at) = arguments.iter().position(|argument| argument == name) else {
        return Ok(None);
    };
    if at + 1 >= arguments.len() {
        return Err(usage(&format!("{name} needs a value")));
    }
    arguments.remove(at);
    Ok(Some(arguments.remove(at)))
}
