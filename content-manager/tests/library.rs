mod common;

use std::fs;
use std::time::{Duration, Instant};

use common::*;
use xenia_content::ContentManager;
use xenia_content::catalog::Storage;
use xenia_content::format::Format;
use xenia_content::queue::{ImportMode, ImportRequest, JobStatus};

fn reference(path: &std::path::Path) -> ImportRequest {
    ImportRequest {
        mode: ImportMode::Reference,
        ..ImportRequest::new(path)
    }
}

/// Nothing half-done may be left behind.
fn assert_clean(setup: &Setup) {
    let left = fs::read_dir(setup.library().join(".staging")).unwrap();
    assert_eq!(left.count(), 0);
}

#[test]
fn copies_an_image_and_remembers_it() {
    let setup = Setup::new();
    let source = write(&setup.source(), "My_Game (World) [disc 1].iso", &iso(1));
    let manager = setup.start();
    let game = import(&manager, ImportRequest::new(&source));

    assert_eq!(game.entry.title, "My Game");
    assert_eq!(game.entry.title_id.as_deref(), Some("58411234"));
    assert!(
        game.path
            .ends_with(format!("games/58411234/my-game-{}/game.iso", game.entry.id))
    );
    assert_eq!(fs::read(&game.path).unwrap(), iso(1));
    assert_eq!(fs::read(&source).unwrap(), iso(1));
    assert_clean(&setup);

    drop(manager);
    let again = setup.open().game(&game.entry.id).unwrap();
    assert_eq!(again.entry, game.entry);
}

#[test]
fn copies_a_whole_games_on_demand_folder() {
    let setup = Setup::new();
    let header = write_god(&setup.source());
    let manager = setup.start();
    let game = import(&manager, ImportRequest::new(&header));
    let data = game.path.with_file_name("package.data");
    assert_eq!(fs::read(data.join("Data0002")).unwrap(), [3; 700]);
    assert_eq!(game.entry.title, "On Demand");
    assert_eq!(fs::read(game.icon.clone().unwrap()).unwrap(), PNG);
    let refused = manager.prepare_launch(&game.entry.id).unwrap_err();
    assert_eq!(refused.code(), "not_launchable");

    let job = wait(&manager, &manager.verify(&game.entry.id).unwrap());
    assert_eq!(job.status, JobStatus::Completed);
    fs::write(data.join("Data0002"), [4; 700]).unwrap();
    let job = wait(&manager, &manager.verify(&game.entry.id).unwrap());
    assert_eq!(job.error.unwrap().code, "integrity");
    let game = manager.game(&game.entry.id).unwrap();
    assert!(!game.entry.verification.unwrap().ok);
}

#[test]
fn the_same_content_enters_only_once() {
    let setup = Setup::new();
    let first = write(&setup.source(), "a.iso", &iso(1));
    let second = write(&setup.source(), "b.iso", &iso(1));
    let manager = setup.start();
    import(&manager, ImportRequest::new(first));
    assert_eq!(failure(&manager, ImportRequest::new(second)), "duplicate");
    assert_eq!(manager.games().unwrap().len(), 1);
    assert_clean(&setup);
}

#[test]
fn wrong_expectations_leave_nothing_behind() {
    let setup = Setup::new();
    let source = write(&setup.source(), "a.iso", &iso(1));
    let manager = setup.start();
    let mut request = ImportRequest::new(&source);
    request.sha256 = Some("0".repeat(64));
    assert_eq!(failure(&manager, request), "integrity");
    let mut request = ImportRequest::new(&source);
    request.title_id = Some("FFFFFFFF".into());
    assert_eq!(failure(&manager, request), "integrity");
    let mut request = ImportRequest::new(&source);
    request.sha256 = Some("xyz".into());
    assert_eq!(
        manager.import(request).unwrap_err().code(),
        "invalid_request"
    );
    assert!(manager.games().unwrap().is_empty());
    assert_eq!(
        fs::read_dir(setup.library().join("games")).unwrap().count(),
        0
    );
    assert_clean(&setup);
}

#[test]
fn referenced_files_are_never_deleted() {
    let setup = Setup::new();
    let source = write(&setup.source(), "a.iso", &iso(1));
    let manager = setup.start();
    let game = import(&manager, reference(&source));
    let id = &game.entry.id;
    assert_eq!(game.path, source);
    assert!(manager.remove(id, true).is_err());
    manager.remove(id, false).unwrap();
    assert!(source.exists());
    assert!(manager.games().unwrap().is_empty());
}

#[test]
fn removing_a_copy_needs_confirmation() {
    let setup = Setup::new();
    let source = write(&setup.source(), "a.iso", &iso(1));
    let manager = setup.start();
    let game = import(&manager, ImportRequest::new(&source));
    assert!(manager.remove(&game.entry.id, false).is_err());
    assert!(game.path.exists());
    manager.remove(&game.entry.id, true).unwrap();
    assert!(!game.path.exists());
    assert!(source.exists());
    assert_clean(&setup);
}

#[test]
fn a_moved_reference_can_be_imported_again_keeping_its_history() {
    let setup = Setup::new();
    let source = write(&setup.source(), "a.iso", &iso(1));
    let manager = setup.start();
    let id = import(&manager, reference(&source)).entry.id;
    manager.rename(&id, "Custom").unwrap();
    manager.record_played(&id).unwrap();
    let moved = setup.source().join("moved.iso");
    fs::rename(&source, &moved).unwrap();
    assert!(!manager.game(&id).unwrap().available);
    assert_eq!(manager.prepare_launch(&id).unwrap_err().code(), "not_found");

    let game = import(&manager, reference(&moved));
    assert_eq!(game.entry.id, id);
    assert_eq!(game.path, moved);
    assert_eq!(
        (game.entry.title.as_str(), game.entry.play_count),
        ("Custom", 1)
    );
}

#[test]
fn launch_says_how_the_core_opens_each_format() {
    let setup = Setup::new();
    let manager = setup.start();
    let disc = write(&setup.source(), "a.iso", &iso(1));
    let game = import(&manager, reference(&disc));
    let launch = manager.prepare_launch(&game.entry.id).unwrap();
    assert_eq!(launch.arguments, ["run", disc.to_str().unwrap()]);

    let folder = setup.source().join("Extracted Game");
    let executable = write(&folder, "default.xex", &xex(7, 1, 1));
    assert!(manager.import(ImportRequest::new(&executable)).is_err());
    let game = import(&manager, reference(&executable));
    assert_eq!(game.entry.title, "Extracted Game");
    let launch = manager.prepare_launch(&game.entry.id).unwrap();
    assert_eq!(
        launch.arguments[2..],
        ["--game-dir", folder.to_str().unwrap()]
    );

    // A file that shrank since the import is not handed to the Core.
    fs::write(&disc, &iso(1)[..64 * 2048 - 1]).unwrap();
    let id = &manager.games().unwrap()[0].entry.id;
    assert_eq!(manager.prepare_launch(id).unwrap_err().code(), "malformed");
}

#[test]
fn an_interrupted_copy_continues_and_repairs_a_bad_tail() {
    let setup = Setup::new();
    // Bigger than one copy block, so that part of it can be kept.
    let mut content = iso(1);
    content.resize(5 * 1024 * 1024 + 17, 9);
    let source = write(&setup.source(), "a.iso", &content);
    let manager = setup.open();
    let job = manager.import(ImportRequest::new(&source)).unwrap();
    drop(manager);

    // As a crash would leave it: marked as running, with a copy whose end was never flushed.
    let queue = setup.library().join("queue.json");
    let text = fs::read_to_string(&queue).unwrap();
    fs::write(&queue, text.replace("\"queued\"", "\"running\"")).unwrap();
    let mut partial = content[..3 * 1024 * 1024 + 100].to_vec();
    partial[2 * 1024 * 1024 + 5..].fill(0);
    let staging = setup.library().join(".staging").join(job.id.to_string());
    write(&staging, "game.iso", &partial);

    let manager = setup.start();
    let job = wait(&manager, &job);
    assert_eq!(job.status, JobStatus::Completed, "{:?}", job.error);
    let game = manager.game(&job.game_id.unwrap()).unwrap();
    assert_eq!(fs::read(&game.path).unwrap(), content);
    assert_clean(&setup);
}

#[test]
fn a_copy_published_right_before_a_crash_is_adopted() {
    let setup = Setup::new();
    let source = write(&setup.source(), "a.iso", &iso(1));
    let manager = setup.start();
    let game = import(&manager, ImportRequest::new(&source));
    drop(manager);
    fs::remove_file(setup.library().join("catalog.json")).unwrap();

    let manager = setup.start();
    assert_eq!(
        import(&manager, ImportRequest::new(&source)).path,
        game.path
    );
    drop(manager);

    // With other content in its place, it is a conflict and the file stays as it was.
    fs::remove_file(setup.library().join("catalog.json")).unwrap();
    fs::write(&game.path, iso(2)).unwrap();
    let manager = setup.start();
    assert_eq!(failure(&manager, ImportRequest::new(&source)), "conflict");
    assert_eq!(fs::read(&game.path).unwrap(), iso(2));
}

#[test]
fn running_jobs_pause_resume_and_cancel() {
    let setup = Setup::new();
    let source = write(&setup.source(), "a.iso", &iso(1));
    let size = 600 * 1024 * 1024;
    let file = fs::File::options().write(true).open(&source).unwrap();
    file.set_len(size).unwrap();
    drop(file);
    let manager = setup.start();
    let running = |id| {
        let start = Instant::now();
        while manager.job(id).unwrap().done_bytes == 0 {
            assert!(start.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(1));
        }
    };

    let job = manager.import(ImportRequest::new(&source)).unwrap();
    assert_eq!(
        manager
            .import(ImportRequest::new(&source))
            .unwrap_err()
            .code(),
        "conflict"
    );
    running(job.id);
    manager.pause(job.id).unwrap();
    let paused = wait(&manager, &job);
    assert_eq!(paused.status, JobStatus::Paused);
    assert!(paused.done_bytes < size);
    let staging = setup.library().join(".staging").join(job.id.to_string());
    assert!(staging.join("game.iso").exists());

    manager.resume(job.id).unwrap();
    running(job.id);
    manager.cancel(job.id).unwrap();
    assert_eq!(wait(&manager, &job).status, JobStatus::Cancelled);
    assert!(manager.resume(job.id).is_err());
    assert_clean(&setup);
    manager.clear_history().unwrap();
    assert!(manager.jobs().is_empty());
}

#[test]
fn closing_puts_the_running_job_back_in_the_queue() {
    let setup = Setup::new();
    let source = write(&setup.source(), "a.iso", &iso(1));
    let file = fs::File::options().write(true).open(&source).unwrap();
    file.set_len(300 * 1024 * 1024).unwrap();
    drop(file);
    let manager = setup.start();
    let job = manager.import(ImportRequest::new(&source)).unwrap();
    while manager.job(job.id).unwrap().done_bytes == 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(manager);

    let manager = setup.open();
    assert_eq!(manager.job(job.id).unwrap().status, JobStatus::Queued);
    // Pausing is remembered too.
    manager.pause(job.id).unwrap();
    drop(manager);
    let manager = setup.start();
    assert_eq!(manager.job(job.id).unwrap().status, JobStatus::Paused);
    manager.resume(job.id).unwrap();
    assert_eq!(wait(&manager, &job).status, JobStatus::Completed);
}

#[test]
fn one_process_at_a_time() {
    let setup = Setup::new();
    let manager = setup.open();
    let second = ContentManager::open(&setup.library()).err().unwrap();
    assert_eq!(second.code(), "library_locked");
    drop(manager);
    setup.open();
}

#[test]
fn a_damaged_or_newer_catalog_is_not_overwritten() {
    let setup = Setup::new();
    drop(setup.open());
    let catalog = setup.library().join("catalog.json");
    for (text, code) in [
        ("{ broken", "malformed"),
        (
            r#"{"schema_version": 99, "games": []}"#,
            "unsupported_version",
        ),
    ] {
        fs::write(&catalog, text).unwrap();
        let error = ContentManager::open(&setup.library()).err().unwrap();
        assert_eq!(error.code(), code);
        assert_eq!(fs::read_to_string(&catalog).unwrap(), text);
    }
}

#[test]
fn an_edited_catalog_cannot_reach_outside_the_library() {
    let setup = Setup::new();
    let source = write(&setup.source(), "a.iso", &iso(1));
    let manager = setup.start();
    let game = import(&manager, ImportRequest::new(&source));
    drop(manager);
    let Storage::Managed { folder } = &game.entry.storage else {
        panic!("not a copy");
    };
    let catalog = setup.library().join("catalog.json");
    let text = fs::read_to_string(&catalog).unwrap();
    fs::write(&catalog, text.replace(folder, "../../my games")).unwrap();
    let manager = setup.open();
    assert!(manager.remove(&game.entry.id, true).is_err());
    assert!(source.exists());
}

#[test]
fn scan_lists_each_game_once_and_reports_problems() {
    let setup = Setup::new();
    let folder = setup.source();
    write(&folder, "a.iso", &iso(1));
    write(&folder, "readme.txt", b"hello");
    write(&folder, "cut.iso", &iso(3)[..70 * 1024]);
    write_god(&folder.join("god"));
    let extracted = folder.join("Extracted");
    write(&extracted, "Default.xex", &xex(7, 1, 1));
    write(&extracted, "other.xex", &xex(8, 1, 1));
    let manager = setup.start();
    import(&manager, ImportRequest::new(folder.join("a.iso")));

    // The parent folder holds the library too, which is skipped.
    let found = manager.scan(setup.folder.path()).unwrap();
    let mut formats: Vec<_> = found
        .games
        .iter()
        .map(|game| (game.format, game.mode))
        .collect();
    formats.sort_by_key(|(format, _)| format!("{format:?}"));
    assert_eq!(
        formats,
        [
            (Format::God, ImportMode::Copy),
            (Format::Iso, ImportMode::Copy),
            (Format::Xex, ImportMode::Reference),
        ]
    );
    assert_eq!(found.problems.len(), 1);
    assert!(found.problems[0].path.ends_with("cut.iso"));
}

#[test]
fn manifest_imports_local_files_only() {
    let setup = Setup::new();
    let folder = setup.source();
    write(&folder, "a.iso", &iso(1));
    let manifest = write(
        &folder,
        "games.json",
        br#"{"version": 1, "games": [
            {"path": "a.iso", "title": "Listed", "title_id": "58411234", "mode": "reference"},
            {"path": "missing.iso"}
        ]}"#,
    );
    let manager = setup.start();
    let result = manager.import_manifest(&manifest).unwrap();
    assert_eq!(result.problems.len(), 1);
    assert_eq!(result.problems[0].code, "not_found");
    assert_eq!(wait(&manager, &result.jobs[0]).status, JobStatus::Completed);
    assert_eq!(manager.games().unwrap()[0].entry.title, "Listed");

    for text in [
        r#"{"version": 1, "games": [{"path": "https://example.com/a.iso"}]}"#,
        r#"{"version": 1, "games": [{"path": "a.iso", "url": "x"}]}"#,
    ] {
        let manifest = write(&folder, "bad.json", text.as_bytes());
        let error = manager.import_manifest(&manifest).unwrap_err();
        assert_eq!(error.code(), "invalid_request");
    }
}
