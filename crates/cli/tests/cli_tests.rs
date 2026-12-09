use std::process::Command;

use tempfile::tempdir;

use task_stack_core::TaskView;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_task-stack"))
}

#[test]
fn cli_full_task_lifecycle_against_temp_db() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("state.db");
    let db_str = db.to_str().unwrap();

    // Add task with inline #project and URL target
    let out = cli()
        .args([
            "--db",
            db_str,
            "add",
            "Review",
            "PR",
            "#core",
            "--url",
            "https://github.com/EternalRecursion121/task-stack",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "add failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let created: TaskView = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(created.task.title, "Review PR");
    assert_eq!(created.task.project.as_deref(), Some("core"));
    assert_eq!(
        created.badge.as_ref().and_then(|b| b.glyph.as_deref()),
        Some("↗")
    );

    // Add second task with scene target
    let out = cli()
        .args([
            "--db",
            db_str,
            "add",
            "Pair session",
            "--scene",
            "1,2,3",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let second: TaskView = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        second.badge.as_ref().and_then(|b| b.glyph.as_deref()),
        Some("⧉ 3")
    );

    // Defer top task -> moves to bottom of active list
    let short_second = &second.task.id[..8];
    let out = cli()
        .args(["--db", db_str, "defer", short_second])
        .output()
        .unwrap();
    assert!(out.status.success());

    let out = cli()
        .args(["--db", db_str, "ls", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let listed: Vec<TaskView> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].task.id, created.task.id);
    assert_eq!(listed[1].task.id, second.task.id);

    // Complete first task -> hidden from default `ls`, visible in `ls --all`
    let short_first = &created.task.id[..8];
    let out = cli()
        .args(["--db", db_str, "done", short_first])
        .output()
        .unwrap();
    assert!(out.status.success());

    let out = cli()
        .args(["--db", db_str, "ls", "--json"])
        .output()
        .unwrap();
    let active: Vec<TaskView> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].task.id, second.task.id);

    let out = cli()
        .args(["--db", db_str, "ls", "--all", "--json"])
        .output()
        .unwrap();
    let all: Vec<TaskView> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(all.len(), 2);

    // Reopen and delete
    assert!(cli()
        .args(["--db", db_str, "reopen", short_first])
        .output()
        .unwrap()
        .status
        .success());
    assert!(cli()
        .args(["--db", db_str, "rm", short_first])
        .output()
        .unwrap()
        .status
        .success());

    let out = cli()
        .args(["--db", db_str, "ls", "--all", "--json"])
        .output()
        .unwrap();
    let remaining: Vec<TaskView> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(remaining.len(), 1);
}

#[test]
fn cli_rejects_unsafe_url_scheme() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("state.db");

    let out = cli()
        .args([
            "--db",
            db.to_str().unwrap(),
            "add",
            "Bad URL",
            "--url",
            "file:///tmp/evil.command",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("http://") || stderr.contains("http and https"),
        "unexpected stderr: {stderr}"
    );
}

#[test]
fn cli_settings_and_providers_json_output() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("state.db");
    let db_str = db.to_str().unwrap();

    let out = cli()
        .args(["--db", db_str, "settings", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["corner"], "top-right");

    let out = cli()
        .args(["--db", db_str, "providers", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let providers: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(providers.is_array());
    assert_eq!(providers.as_array().unwrap().len(), 2);
}
