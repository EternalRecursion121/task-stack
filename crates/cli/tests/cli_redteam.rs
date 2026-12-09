use assert_cmd::Command;
use predicates::prelude::*;
use rusqlite::Connection;
use tempfile::tempdir;

use task_stack_core::{Store, TaskView};

fn cli() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("task-stack"))
}

#[cfg(target_os = "linux")]
#[test]
fn cli_jump_reports_failed_url_launcher() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let path = dir.path().join("state.db");
    let task = Store::open(&path)
        .unwrap()
        .create_task(
            "Website",
            None,
            Some(task_stack_core::Target::Url {
                url: "https://example.com/".into(),
            }),
        )
        .unwrap();
    let launcher = dir.path().join("xdg-open");
    std::fs::write(&launcher, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();

    cli()
        .env("PATH", dir.path())
        .args(["--db", path.to_str().unwrap(), "jump", &task.id])
        .assert()
        .failure();
}

#[test]
fn cli_rejects_bad_ids_ambiguous_prefixes_and_empty_titles() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("state.db");
    let db_str = db.to_str().unwrap();

    // Seed two tasks sharing the same 8-character prefix.
    {
        let _ = Store::open(&db).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "INSERT INTO tasks (id, title, state, sort, created_at, updated_at) VALUES
               ('deadbeef-1111-4000-8000-000000000001', 'First',  'active', 0, 1, 1),
               ('deadbeef-2222-4000-8000-000000000002', 'Second', 'active', 1, 2, 2);",
        )
        .unwrap();
    }

    // Missing ID -> non-zero exit + clear error
    cli()
        .args(["--db", db_str, "done", "ffffffff"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("task not found"));

    // Ambiguous prefix -> non-zero exit + mentions ambiguous
    cli()
        .args(["--db", db_str, "done", "deadbeef"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("ambiguous"));

    // Unique longer prefix succeeds
    cli()
        .args(["--db", db_str, "done", "deadbeef-1111"])
        .assert()
        .success();

    // Empty / whitespace title rejected
    cli()
        .args(["--db", db_str, "add", "   "])
        .assert()
        .failure()
        .stderr(predicate::str::contains("requires a title"));

    // Hostile workspace flag & oversized scene rejected
    cli()
        .args(["--db", db_str, "add", "Bad ws", "--workspace", "--help"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot start with '-'"));

    let forty = (0..40)
        .map(|i| format!("w{i}"))
        .collect::<Vec<_>>()
        .join(",");
    cli()
        .args(["--db", db_str, "add", "Huge scene", "--scene", &forty])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot exceed"));

    // URL with embedded newline rejected
    cli()
        .args([
            "--db",
            db_str,
            "add",
            "Newline url",
            "--url",
            "https://example.com\n/evil",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("control characters"));
}

#[test]
fn cli_handles_unicode_emoji_and_json_piping_roundtrip() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("unicode.db");
    let db_str = db.to_str().unwrap();

    let title = "Fix 🚀 日本語 & café #über";
    let assert = cli()
        .args(["--db", db_str, "add", title, "--json"])
        .assert()
        .success();
    let created: TaskView = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(created.task.title, "Fix 🚀 日本語 & café");
    assert_eq!(created.task.project.as_deref(), Some("über"));

    // Pipe the ID from `--json` directly into rename, done, reopen, and rm.
    cli()
        .args(["--db", db_str, "rename", &created.task.id, "Shipped 🎉"])
        .assert()
        .success();

    let ls = cli()
        .args(["--db", db_str, "ls", "--json"])
        .assert()
        .success();
    let tasks: Vec<TaskView> = serde_json::from_slice(&ls.get_output().stdout).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].task.title, "Shipped 🎉");

    cli()
        .args(["--db", db_str, "rm", &tasks[0].task.id])
        .assert()
        .success();
}

#[test]
fn concurrent_cli_processes_write_safely_to_shared_db() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("multi_proc.db");
    let db_str = db.to_str().unwrap().to_string();

    let bin = assert_cmd::cargo::cargo_bin!("task-stack").to_path_buf();
    let mut children = Vec::new();
    for i in 0..10 {
        let child = std::process::Command::new(&bin)
            .args(["--db", &db_str, "add", &format!("proc-task-{i}")])
            .spawn()
            .unwrap();
        children.push(child);
    }

    for mut c in children {
        let status = c.wait().unwrap();
        assert!(status.success(), "concurrent CLI process failed: {status}");
    }

    let ls = cli()
        .args(["--db", &db_str, "ls", "--json"])
        .assert()
        .success();
    let tasks: Vec<TaskView> = serde_json::from_slice(&ls.get_output().stdout).unwrap();
    assert_eq!(tasks.len(), 10);
}
