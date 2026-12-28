//! The library: owns the catalog and the queue, and runs one operation at a time.

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::Serialize;

use crate::catalog::{Catalog, GameEntry, Storage, Verification, now};
use crate::format::{self, CoreSupport, Format, Identity, title_id_text};
use crate::provider::{ContentProvider, FolderProvider, Listing, ManifestProvider, Problem};
use crate::queue::{ImportMode, ImportRequest, Job, JobError, JobStatus, Operation, Queue};
use crate::storage::{self, Layout};
use crate::{Error, Result};

/// A catalog entry as other programs see it.
#[derive(Clone, Debug, Serialize)]
pub struct Game {
    #[serde(flatten)]
    pub entry: GameEntry,
    /// Absolute path of the main file.
    pub path: PathBuf,
    /// Whether the main file is there now (an external drive may be unplugged).
    pub available: bool,
    pub core_support: CoreSupport,
    pub icon: Option<PathBuf>,
}

/// All the Core needs to start a game. Producing it starts nothing.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct LaunchTarget {
    pub game_id: String,
    pub title: String,
    pub title_id: Option<String>,
    pub format: Format,
    pub path: PathBuf,
    /// Arguments for the `xenia-rust` executable.
    pub arguments: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ScannedGame {
    pub path: PathBuf,
    pub title: String,
    pub title_id: Option<String>,
    pub format: Format,
    pub kind: format::ContentKind,
    pub core_support: CoreSupport,
    pub size: u64,
    /// The mode an import of this item should use.
    pub mode: ImportMode,
}

#[derive(Clone, Debug, Serialize)]
pub struct ScanResult {
    pub games: Vec<ScannedGame>,
    pub problems: Vec<Problem>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ManifestResult {
    pub jobs: Vec<Job>,
    pub problems: Vec<Problem>,
}

const RUN: u8 = 0;
const PAUSE: u8 = 1;
const CANCEL: u8 = 2;
const SHUT_DOWN: u8 = 3;

struct State {
    catalog: Catalog,
    queue: Queue,
    stopping: bool,
}

struct Shared {
    layout: Layout,
    state: Mutex<State>,
    changed: Condvar,
    /// What the running job was told to do. Set only while holding `state`.
    signal: AtomicU8,
    _lock: File,
}

pub struct ContentManager {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl ContentManager {
    /// Opens or creates a library. Queued jobs wait until [`Self::start`].
    pub fn open(root: &Path) -> Result<Self> {
        let layout = Layout::create(root)?;
        let lock_path = layout.lock();
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(|e| Error::io(&lock_path, e))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(Error::LibraryLocked),
            Err(TryLockError::Error(e)) => return Err(Error::io(&lock_path, e)),
        }
        let catalog: Catalog = storage::load_json(&layout.catalog())?.unwrap_or_default();
        let mut queue: Queue = storage::load_json(&layout.queue())?.unwrap_or_default();
        for job in &mut queue.jobs {
            if job.status == JobStatus::Running {
                job.status = JobStatus::Queued;
            }
        }
        remove_stale_staging(&layout, &queue)?;
        Ok(Self {
            shared: Arc::new(Shared {
                layout,
                state: Mutex::new(State {
                    catalog,
                    queue,
                    stopping: false,
                }),
                changed: Condvar::new(),
                signal: AtomicU8::new(RUN),
                _lock: lock,
            }),
            worker: None,
        })
    }

    /// Starts running queued jobs in the background.
    pub fn start(&mut self) {
        if self.worker.is_none() {
            let shared = Arc::clone(&self.shared);
            self.worker = Some(std::thread::spawn(move || shared.work()));
        }
    }

    pub fn root(&self) -> &Path {
        &self.shared.layout.root
    }

    // Library

    pub fn games(&self) -> Result<Vec<Game>> {
        let entries = self.shared.lock().catalog.games.clone();
        let mut games = entries
            .into_iter()
            .map(|entry| self.shared.view(entry))
            .collect::<Result<Vec<_>>>()?;
        games.sort_by_cached_key(|game| {
            (
                game.entry.title.to_lowercase(),
                game.entry.disc_number,
                game.entry.id.clone(),
            )
        });
        Ok(games)
    }

    pub fn game(&self, id: &str) -> Result<Game> {
        let entry = self.shared.entry(id)?;
        self.shared.view(entry)
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<Game> {
        let title = title.trim();
        if title.is_empty() {
            return Err(Error::InvalidRequest("the title is empty".into()));
        }
        self.shared
            .edit_game(id, |game| game.title = title.to_owned())?;
        self.game(id)
    }

    /// Records that a game was started; the Dashboard's "recent" list comes from this.
    pub fn record_played(&self, id: &str) -> Result<Game> {
        self.shared.edit_game(id, |game| {
            game.last_played_at = Some(now());
            game.play_count = game.play_count.saturating_add(1);
        })?;
        self.game(id)
    }

    /// Takes a game out of the library. For one copied into it, the copy goes too, which
    /// `delete_files` must confirm. A referenced file is never deleted.
    pub fn remove(&self, id: &str, delete_files: bool) -> Result<()> {
        let mut state = self.shared.lock();
        let entry = state
            .catalog
            .get(id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("game {id}")))?;
        let running = state.queue.jobs.iter().any(|job| {
            job.status == JobStatus::Running
                && matches!(&job.operation, Operation::Verify { game_id } if game_id == id)
        });
        if running {
            return Err(Error::Conflict("the game is being verified".into()));
        }
        let trash = self
            .shared
            .layout
            .staging_root()
            .join(format!("removed-{id}"));
        let mut moved = None;
        match (&entry.storage, delete_files) {
            (Storage::Managed { .. }, false) => {
                return Err(Error::InvalidRequest(
                    "this deletes the library's copy; confirm with delete_files".into(),
                ));
            }
            (Storage::Referenced { .. }, true) => {
                return Err(Error::InvalidRequest(
                    "the file is outside the library and is never deleted".into(),
                ));
            }
            (Storage::Managed { folder }, true) => {
                let folder = self.shared.layout.managed(folder)?;
                if folder.exists() {
                    storage::remove_dir(&trash)?;
                    fs::rename(&folder, &trash).map_err(|e| Error::io(&folder, e))?;
                    moved = Some(folder);
                }
            }
            (Storage::Referenced { .. }, false) => {}
        }
        let saved = self
            .shared
            .edit_catalog(&mut state, |catalog| catalog.games.retain(|g| g.id != id));
        if let Err(error) = saved {
            if let Some(folder) = moved {
                let _ = fs::rename(&trash, folder);
            }
            return Err(error);
        }
        drop(state);
        let _ = fs::remove_file(self.shared.layout.icon(id));
        if let Some(parent) = moved.as_deref().and_then(Path::parent) {
            let _ = fs::remove_dir(parent); // Only if no other game of the title is left.
        }
        storage::remove_dir(&trash)
    }

    /// Checks that a game can be started and says how.
    pub fn prepare_launch(&self, id: &str) -> Result<LaunchTarget> {
        let game = self.game(id)?;
        let title = &game.entry.title;
        match game.core_support {
            CoreSupport::Supported => {}
            CoreSupport::UnsupportedFormat => {
                return Err(Error::NotLaunchable(format!(
                    "{title}: the Core does not read Games on Demand folders yet"
                )));
            }
            CoreSupport::NotATitle => {
                return Err(Error::NotLaunchable(format!("{title} is not a game")));
            }
        }
        let identity = format::identify(&game.path)?;
        if identity.size != game.entry.size || identity.format != game.entry.format {
            return Err(Error::Integrity(format!(
                "{title} changed since it was imported"
            )));
        }
        let mut arguments = vec!["run".to_owned(), utf8(&game.path)?];
        if game.entry.format == Format::Xex
            && let Some(folder) = game.path.parent()
        {
            arguments.extend(["--game-dir".to_owned(), utf8(folder)?]);
        }
        Ok(LaunchTarget {
            game_id: game.entry.id,
            title: game.entry.title,
            title_id: game.entry.title_id,
            format: game.entry.format,
            path: game.path,
            arguments,
        })
    }

    // Import

    /// Lists the games under a folder without importing them.
    pub fn scan(&self, folder: &Path) -> Result<ScanResult> {
        let provider = FolderProvider::new(folder)?.excluding(self.root());
        let Listing {
            candidates,
            problems,
        } = provider.list()?;
        let games = candidates
            .into_iter()
            .map(|candidate| ScannedGame {
                title: title_for(&candidate.identity, &candidate.request),
                title_id: title_id_text(candidate.identity.execution.title_id),
                format: candidate.identity.format,
                kind: candidate.identity.kind,
                core_support: candidate.identity.core_support(),
                size: candidate.identity.size,
                mode: candidate.request.mode,
                path: candidate.request.path,
            })
            .collect();
        Ok(ScanResult { games, problems })
    }

    /// Queues an import. The file is recognized first, so an obvious mistake fails right away.
    pub fn import(&self, mut request: ImportRequest) -> Result<Job> {
        request.path = storage::absolute(&request.path)?;
        let identity = format::identify(&request.path)?;
        self.queue_import(request, &identity)
    }

    /// Queues every usable game of a manifest and reports the others.
    pub fn import_manifest(&self, path: &Path) -> Result<ManifestResult> {
        self.import_from(&ManifestProvider::load(path)?)
    }

    /// Queues everything a provider lists.
    pub fn import_from(&self, provider: &dyn ContentProvider) -> Result<ManifestResult> {
        let listing = provider.list()?;
        let mut result = ManifestResult {
            jobs: Vec::new(),
            problems: listing.problems,
        };
        for candidate in listing.candidates {
            let path = candidate.request.path.clone();
            match self.queue_import(candidate.request, &candidate.identity) {
                Ok(job) => result.jobs.push(job),
                Err(error) => result.problems.push(Problem {
                    path,
                    code: error.code(),
                    message: error.to_string(),
                }),
            }
        }
        Ok(result)
    }

    fn queue_import(&self, mut request: ImportRequest, identity: &Identity) -> Result<Job> {
        utf8(&request.path)?;
        if request.path.starts_with(self.root()) {
            return Err(Error::InvalidRequest(
                "the file is inside the library".into(),
            ));
        }
        if identity.format == Format::Xex && request.mode == ImportMode::Copy {
            return Err(Error::InvalidRequest(
                "an extracted game depends on its folder; import it by reference".into(),
            ));
        }
        if let Some(hash) = &mut request.sha256 {
            hash.make_ascii_lowercase();
            check_hex(hash, 64, "sha256")?;
        }
        if let Some(id) = &mut request.title_id {
            id.make_ascii_uppercase();
            check_hex(id, 8, "title_id")?;
        }
        self.enqueue(Operation::Import(request), identity.size)
    }

    // Queue

    pub fn verify(&self, id: &str) -> Result<Job> {
        let entry = self.shared.entry(id)?;
        self.enqueue(
            Operation::Verify {
                game_id: id.to_owned(),
            },
            entry.size,
        )
    }

    fn enqueue(&self, operation: Operation, total_bytes: u64) -> Result<Job> {
        let mut state = self.shared.lock();
        let same = |other: &Operation| match (&operation, other) {
            (Operation::Import(a), Operation::Import(b)) => a.path == b.path,
            (a, b) => a == b,
        };
        if let Some(job) = state
            .queue
            .jobs
            .iter()
            .find(|job| !job.status.is_finished() && same(&job.operation))
        {
            return Err(Error::Conflict(format!("job {} already does this", job.id)));
        }
        let job = self.shared.edit_queue(&mut state, |queue| {
            let job = Job {
                id: queue.next_id,
                operation,
                status: JobStatus::Queued,
                done_bytes: 0,
                total_bytes,
                created_at: now(),
                finished_at: None,
                game_id: None,
                error: None,
            };
            queue.next_id += 1;
            queue.jobs.push(job.clone());
            Ok(job)
        })?;
        self.shared.changed.notify_all();
        Ok(job)
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.shared.lock().queue.jobs.clone()
    }

    pub fn job(&self, id: u64) -> Result<Job> {
        self.shared
            .lock()
            .queue
            .get(id)
            .cloned()
            .ok_or_else(|| no_job(id))
    }

    /// Pauses a job. A running one stops within a moment; a copy later continues where it was.
    pub fn pause(&self, id: u64) -> Result<Job> {
        self.control(id, PAUSE)
    }

    pub fn resume(&self, id: u64) -> Result<Job> {
        self.control(id, RUN)
    }

    /// Cancels a job and discards its partial copy.
    pub fn cancel(&self, id: u64) -> Result<Job> {
        self.control(id, CANCEL)
    }

    fn control(&self, id: u64, signal: u8) -> Result<Job> {
        let mut state = self.shared.lock();
        let status = state.queue.get(id).ok_or_else(|| no_job(id))?.status;
        let next = match (signal, status) {
            (PAUSE | CANCEL, JobStatus::Running) => {
                // A cancel is not undone by a pause that comes after it.
                self.shared.signal.fetch_max(signal, Ordering::SeqCst);
                None
            }
            (PAUSE, JobStatus::Queued) => Some(JobStatus::Paused),
            (RUN, JobStatus::Paused) => Some(JobStatus::Queued),
            (CANCEL, JobStatus::Queued | JobStatus::Paused) => Some(JobStatus::Cancelled),
            (PAUSE, JobStatus::Paused) | (RUN, JobStatus::Queued) => None,
            _ => {
                return Err(Error::Conflict(format!(
                    "job {id} is {}",
                    format!("{status:?}").to_lowercase()
                )));
            }
        };
        if let Some(next) = next {
            self.shared.edit_queue(&mut state, |queue| {
                if let Some(job) = queue.get_mut(id) {
                    job.status = next;
                    job.finished_at = next.is_finished().then(now);
                }
                Ok(())
            })?;
            if next == JobStatus::Cancelled {
                storage::remove_dir(&self.shared.layout.staging(id))?;
            }
            self.shared.changed.notify_all();
        }
        state.queue.get(id).cloned().ok_or_else(|| no_job(id))
    }

    /// Forgets finished jobs. Games are not affected.
    pub fn clear_history(&self) -> Result<()> {
        let mut state = self.shared.lock();
        self.shared.edit_queue(&mut state, |queue| {
            queue.jobs.retain(|job| !job.status.is_finished());
            Ok(())
        })
    }

    /// Waits for a job to stop running, at most `timeout`. Returns its latest state.
    pub fn wait(&self, id: u64, timeout: Duration) -> Result<Job> {
        let state = self.shared.lock();
        let (state, _) =
            self.shared
                .changed
                .wait_timeout_while(state, timeout, |state| {
                    state.queue.get(id).is_some_and(|job| {
                        matches!(job.status, JobStatus::Queued | JobStatus::Running)
                    })
                })
                .unwrap_or_else(PoisonError::into_inner);
        state.queue.get(id).cloned().ok_or_else(|| no_job(id))
    }
}

impl Drop for ContentManager {
    fn drop(&mut self) {
        {
            let mut state = self.shared.lock();
            state.stopping = true;
            self.shared.signal.fetch_max(SHUT_DOWN, Ordering::SeqCst);
        }
        self.shared.changed.notify_all();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // State is replaced only after it was saved, so it is whole even after a panic.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies a change in memory only once it is on disk.
    fn edit_catalog(&self, state: &mut State, edit: impl FnOnce(&mut Catalog)) -> Result<()> {
        let mut next = state.catalog.clone();
        edit(&mut next);
        storage::save_json(&self.layout.catalog(), &next)?;
        state.catalog = next;
        Ok(())
    }

    fn edit_queue<T>(
        &self,
        state: &mut State,
        edit: impl FnOnce(&mut Queue) -> Result<T>,
    ) -> Result<T> {
        let mut next = state.queue.clone();
        let value = edit(&mut next)?;
        storage::save_json(&self.layout.queue(), &next)?;
        state.queue = next;
        Ok(value)
    }

    fn entry(&self, id: &str) -> Result<GameEntry> {
        self.lock()
            .catalog
            .get(id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("game {id}")))
    }

    fn edit_game(&self, id: &str, edit: impl FnOnce(&mut GameEntry)) -> Result<()> {
        let mut state = self.lock();
        if state.catalog.get(id).is_none() {
            return Err(Error::NotFound(format!("game {id}")));
        }
        self.edit_catalog(&mut state, |catalog| {
            if let Some(game) = catalog.get_mut(id) {
                edit(game);
            }
        })
    }

    fn main_path(&self, entry: &GameEntry) -> Result<PathBuf> {
        Ok(match &entry.storage {
            Storage::Managed { folder } => self
                .layout
                .managed(folder)?
                .join(storage::main_file(entry.format)),
            Storage::Referenced { path } => path.clone(),
        })
    }

    fn view(&self, entry: GameEntry) -> Result<Game> {
        let path = self.main_path(&entry)?;
        let icon = self.layout.icon(&entry.id);
        Ok(Game {
            available: path.is_file(),
            core_support: format::core_support(entry.kind, entry.format),
            icon: icon.is_file().then_some(icon),
            path,
            entry,
        })
    }

    fn work(&self) {
        while let Some(job) = self.next_job() {
            let result = match &job.operation {
                Operation::Import(request) => self.run_import(job.id, request),
                Operation::Verify { game_id } => self.run_verify(job.id, game_id),
            };
            self.finish(job.id, result);
        }
    }

    fn next_job(&self) -> Option<Job> {
        let mut state = self.lock();
        loop {
            if state.stopping {
                return None;
            }
            let queued = state
                .queue
                .jobs
                .iter_mut()
                .find(|job| job.status == JobStatus::Queued);
            if let Some(job) = queued {
                job.status = JobStatus::Running;
                job.done_bytes = 0;
                let job = job.clone();
                self.signal.store(RUN, Ordering::SeqCst);
                self.save_queue(&state);
                return Some(job);
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn finish(&self, id: u64, result: Result<String>) {
        let mut state = self.lock();
        let signal = self.signal.load(Ordering::SeqCst);
        let status = match &result {
            Ok(_) => JobStatus::Completed,
            Err(Error::Interrupted) => match signal {
                PAUSE => JobStatus::Paused,
                CANCEL => JobStatus::Cancelled,
                _ => JobStatus::Queued,
            },
            Err(_) => JobStatus::Failed,
        };
        if status.is_finished()
            && let Err(error) = storage::remove_dir(&self.layout.staging(id))
        {
            eprintln!("xenia-content: {error}");
        }
        if let Some(job) = state.queue.get_mut(id) {
            job.status = status;
            job.finished_at = status.is_finished().then(now);
            match result {
                Ok(game_id) => {
                    job.done_bytes = job.total_bytes;
                    job.game_id = Some(game_id);
                }
                Err(Error::Interrupted) => {}
                Err(error) => {
                    job.error = Some(JobError {
                        code: error.code().to_owned(),
                        message: error.to_string(),
                    });
                }
            }
        }
        self.save_queue(&state);
        drop(state);
        self.changed.notify_all();
    }

    /// The worker has nobody to return an error to. Losing this write is harmless: the job
    /// would run again and find its work already done.
    fn save_queue(&self, state: &State) {
        if let Err(error) = storage::save_json(&self.layout.queue(), &state.queue) {
            eprintln!("xenia-content: {error}");
        }
    }

    fn progress(&self, id: u64) -> impl FnMut(u64) -> Result<()> + '_ {
        move |bytes| {
            if let Some(job) = self.lock().queue.get_mut(id) {
                job.done_bytes += bytes;
            }
            if self.signal.load(Ordering::SeqCst) == RUN {
                Ok(())
            } else {
                Err(Error::Interrupted)
            }
        }
    }

    fn run_import(&self, job: u64, request: &ImportRequest) -> Result<String> {
        let identity = format::identify(&request.path)?;
        let title_id = title_id_text(identity.execution.title_id);
        if request.title_id.is_some() && request.title_id != title_id {
            return Err(Error::Integrity(format!(
                "expected title {}, found {}",
                request.title_id.as_deref().unwrap_or_default(),
                title_id.as_deref().unwrap_or("none")
            )));
        }
        if let Some(job) = self.lock().queue.get_mut(job) {
            job.total_bytes = identity.size;
        }

        let staging = self.layout.staging(job);
        let sha256 = match request.mode {
            ImportMode::Copy => {
                self.check_space(&identity, &staging)?;
                storage::copy_to_staging(&identity, &staging, &mut self.progress(job))?
            }
            ImportMode::Reference => {
                let before = storage::fingerprint(&identity.files)?;
                let hash = storage::hash_files(&identity.files, &mut self.progress(job))?;
                if storage::fingerprint(&identity.files)? != before {
                    return Err(Error::Conflict("the file changed while it was read".into()));
                }
                hash
            }
        };
        if let Some(expected) = &request.sha256
            && *expected != sha256
        {
            return Err(Error::Integrity(format!(
                "expected sha256 {expected}, found {sha256}"
            )));
        }

        let id = sha256[..16].to_owned();
        let existing = self.entry(&id).ok();
        if let Some(entry) = &existing
            && self.main_path(entry)?.is_file()
        {
            return Err(Error::Duplicate(format!("{} ({id})", entry.title)));
        }
        let title = title_for(&identity, request);
        let storage = match request.mode {
            ImportMode::Copy => {
                let folder = storage::managed_name(title_id.as_deref(), &title, &id);
                let target = self.layout.managed(&folder)?;
                storage::publish(&staging, &target, &identity, &sha256)?;
                Storage::Managed { folder }
            }
            ImportMode::Reference => Storage::Referenced {
                path: request.path.clone(),
            },
        };
        if let Some(icon) = &identity.icon {
            storage::write_atomic(&self.layout.icon(&id), icon)?;
        }
        let execution = identity.execution;
        let fresh = GameEntry {
            id: id.clone(),
            title,
            title_id,
            media_id: title_id_text(execution.media_id),
            disc_number: execution.disc_number,
            disc_count: execution.disc_count,
            format: identity.format,
            kind: identity.kind,
            storage,
            size: identity.size,
            sha256,
            added_at: now(),
            verification: None,
            last_played_at: None,
            play_count: 0,
        };
        self.edit_catalog(&mut self.lock(), |catalog| {
            match catalog.get_mut(&id) {
                // The files had gone missing: point to the new ones and keep the history.
                Some(entry) => {
                    entry.storage = fresh.storage;
                    entry.verification = None;
                }
                None => catalog.games.push(fresh),
            }
        })?;
        Ok(id)
    }

    /// Checks before copying, counting what an earlier attempt already wrote.
    fn check_space(&self, identity: &Identity, staging: &Path) -> Result<()> {
        let main = staging.join(storage::main_file(identity.format));
        let copied = |path: &Path| fs::metadata(path).map_or(0, |metadata| metadata.len());
        let mut written = copied(&main);
        let data = format::package::data_directory(&main);
        for file in fs::read_dir(data).into_iter().flatten().flatten() {
            written += copied(&file.path());
        }
        let needed = identity.size.saturating_sub(written);
        match storage::available_space(&self.layout.root) {
            Some(available) if available < needed => Err(Error::DiskSpace { needed, available }),
            _ => Ok(()),
        }
    }

    fn run_verify(&self, job: u64, id: &str) -> Result<String> {
        let entry = self.entry(id)?;
        let path = self.main_path(&entry)?;
        let result = format::identify(&path)
            .and_then(|identity| storage::hash_files(&identity.files, &mut self.progress(job)))
            .and_then(|found| {
                if found == entry.sha256 {
                    Ok(id.to_owned())
                } else {
                    Err(Error::Integrity(format!(
                        "expected sha256 {}, found {found}",
                        entry.sha256
                    )))
                }
            });
        if !matches!(result, Err(Error::Interrupted)) {
            self.edit_game(id, |game| {
                game.verification = Some(Verification {
                    at: now(),
                    ok: result.is_ok(),
                    error: result.as_ref().err().map(ToString::to_string),
                });
            })?;
        }
        result
    }
}

fn no_job(id: u64) -> Error {
    Error::NotFound(format!("job {id}"))
}

/// The catalog and the API are JSON, which cannot hold a path that is not Unicode.
fn utf8(path: &Path) -> Result<String> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        Error::InvalidRequest(format!("{} is not a valid UTF-8 path", path.display()))
    })
}

fn check_hex(text: &str, length: usize, name: &str) -> Result<()> {
    if text.len() == length && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(Error::InvalidRequest(format!(
            "{name} must have {length} hexadecimal digits"
        )))
    }
}

/// The requested title, the one in the content, or one made from the file name.
fn title_for(identity: &Identity, request: &ImportRequest) -> String {
    if let Some(title) = request.title.as_deref().map(str::trim)
        && !title.is_empty()
    {
        return title.to_owned();
    }
    if let Some(title) = &identity.title {
        return title.clone();
    }
    let path = &request.path;
    let name = match identity.format {
        Format::Xex => path.parent().and_then(Path::file_name),
        _ => path.file_stem(),
    };
    let name = name.unwrap_or_default().to_string_lossy().replace('_', " ");
    // "Name (Region) [Notes]" -> "Name"
    let short = name.split(['(', '[']).next().unwrap_or_default().trim();
    let title = if short.is_empty() { name.trim() } else { short };
    if title.is_empty() { "Unknown" } else { title }.to_owned()
}

/// Drops leftovers of jobs that no longer need them.
fn remove_stale_staging(layout: &Layout, queue: &Queue) -> Result<()> {
    let root = layout.staging_root();
    for entry in fs::read_dir(&root).map_err(|e| Error::io(&root, e))? {
        let entry = entry.map_err(|e| Error::io(&root, e))?;
        let pending = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
            .and_then(|id| queue.get(id))
            .is_some_and(|job| !job.status.is_finished());
        if !pending {
            storage::remove_dir(&entry.path())?;
        }
    }
    Ok(())
}
