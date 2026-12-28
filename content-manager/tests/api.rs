mod common;

use std::io::Write;
use std::process::{Command, Stdio};

use common::*;
use serde_json::{Value, json};
use xenia_content::api::handle_json;

#[test]
fn a_client_can_import_and_launch_using_only_json() {
    let setup = Setup::new();
    let source = write(&setup.source(), "a.iso", &iso(1));
    let manager = setup.start();
    let call = |method: &str, params: Value| {
        let request = json!({"version": 1, "id": 7, "method": method, "params": params});
        let response = handle_json(&manager, &request.to_string());
        assert_eq!(response["id"], 7);
        assert_eq!(response["error"], Value::Null, "{response}");
        response["result"].clone()
    };
    assert_eq!(call("info", json!({}))["api_version"], 1);
    assert_eq!(call("list_games", Value::Null), json!([]));
    let job = call("import", json!({"path": source, "title": "Jogo"}));
    let job = manager
        .wait(
            job["id"].as_u64().unwrap(),
            std::time::Duration::from_secs(60),
        )
        .unwrap();
    let id = job.game_id.unwrap();
    assert_eq!(
        call("get_job", json!({"id": job.id}))["status"],
        "completed"
    );
    let game = &call("list_games", json!({}))[0];
    assert_eq!(game["title"], "Jogo");
    assert_eq!(game["core_support"], "supported");
    assert_eq!(game["storage"]["type"], "managed");
    assert_eq!(game["available"], true);
    let launch = call("prepare_launch", json!({"id": id}));
    assert_eq!(launch["arguments"][1], game["path"]);
    assert_eq!(call("record_played", json!({"id": id}))["play_count"], 1);
    call("remove_game", json!({"id": id, "delete_files": true}));
    assert_eq!(call("list_games", json!({})), json!([]));
}

#[test]
fn bad_messages_get_an_error_response() {
    let setup = Setup::new();
    let manager = setup.open();
    for (message, code) in [
        ("not json", "invalid_request"),
        ("[]", "invalid_request"),
        (r#"{"id":1,"method":"info"}"#, "invalid_request"),
        (
            r#"{"version":2,"id":1,"method":"info"}"#,
            "unsupported_version",
        ),
        (r#"{"version":1,"method":"nothing"}"#, "invalid_request"),
        (r#"{"version":1,"method":"get_game"}"#, "invalid_request"),
        (
            r#"{"version":1,"method":"get_game","params":{"id":"x"}}"#,
            "not_found",
        ),
    ] {
        assert_eq!(
            handle_json(&manager, message)["error"]["code"],
            code,
            "{message}"
        );
    }
}

#[test]
fn the_program_works_from_the_command_line() {
    let setup = Setup::new();
    let source = write(&setup.source(), "Meu Jogo.iso", &iso(1));
    let program = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xenia-content"));
        command.arg("--root").arg(setup.library());
        command
    };
    let run = |arguments: &[&str]| {
        let output = program().args(arguments).output().unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
        )
    };
    let path = source.to_str().unwrap();
    let (status, text) = run(&["import", path]);
    assert_eq!(status, Some(0));
    assert!(text.contains("completed"));
    assert_eq!(run(&["import", path]).0, Some(1)); // Duplicate.
    assert!(run(&["list"]).1.contains("Meu Jogo"));
    assert_eq!(run(&["verify", "--all"]).0, Some(0));
    assert_eq!(run(&["list", "extra"]).0, Some(2));

    let mut server = program()
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    writeln!(input, r#"{{"version":1,"id":1,"method":"list_games"}}"#).unwrap();
    writeln!(input, r#"{{"version":1,"id":2,"method":"info"}}"#).unwrap();
    drop(input);
    let output = server.wait_with_output().unwrap();
    assert!(output.status.success());
    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines[0]["result"][0]["title"], "Meu Jogo");
    assert_eq!(lines[1]["id"], 2);
}
