use std::collections::HashSet;
use std::sync::{Arc, Barrier};

use proptest::prelude::*;
use rusqlite::Connection;
use tempfile::tempdir;

use task_stack_core::{
    parse_quick_add, Corner, Direction, SettingsPatch, Store, StoreError, Target, TaskState,
};

#[test]
fn hostile_database_rows_never_crash_list_tasks() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("hostile.db");
    let store = Store::open(&db_path).unwrap();
    drop(store);

    // Inject hostile rows directly into SQLite as another process might.
    {
        let conn = Connection::open(&db_path).unwrap();
        let huge = "A".repeat(100_000);
        let control_title = "hello\x00world\x1b[31m\u{202E}rtl\nline2";
        let ten_k_scene = serde_json::json!({
            "kind": "aerospace.scene",
            "workspaces": (0..10_000).map(|i| format!("ws-{i}")).collect::<Vec<_>>(),
        })
        .to_string();

        conn.execute(
            "INSERT INTO tasks (id, title, state, project, target, notes, sort, created_at, updated_at)
             VALUES
               ('bad-json', 'Malformed JSON', 'active', NULL, '{not valid json', NULL, 0, 1, 1),
               ('num-json', 'Number JSON', 'active', NULL, '12345', NULL, 1, 1, 1),
               ('future',   'Future provider', 'active', NULL, '{\"kind\":\"hyprland.ws\",\"id\":7}', NULL, 2, 1, 1),
               ('huge',     ?1, 'corrupted-state', 'proj', NULL, ?1, 3, 1, 1),
               ('ctrl',     ?2, ?4, NULL, '{\"kind\":\"aerospace.workspace\",\"workspace\":\"--evil\"}', NULL, 4, 1, 1),
               ('huge-sc',  '10k scene', 'active', NULL, ?3, NULL, 5, 1, 1)",
            rusqlite::params![huge, control_title, ten_k_scene, "\0\n"],
        )
        .unwrap();
    }

    let store = Store::open(&db_path).unwrap();
    let tasks = store.list_tasks().unwrap();
    assert_eq!(tasks.len(), 6);

    let bad = tasks.iter().find(|t| t.id == "bad-json").unwrap();
    assert_eq!(bad.target, None);

    let num = tasks.iter().find(|t| t.id == "num-json").unwrap();
    assert_eq!(num.target, None);

    let future = tasks.iter().find(|t| t.id == "future").unwrap();
    assert!(matches!(
        future.target,
        Some(Target::Custom { ref provider, .. }) if provider == "hyprland"
    ));

    let huge_task = tasks.iter().find(|t| t.id == "huge").unwrap();
    assert_eq!(huge_task.state, TaskState::Active);
    assert_eq!(huge_task.title.len(), 100_000);

    let ctrl = tasks.iter().find(|t| t.id == "ctrl").unwrap();
    assert_eq!(ctrl.state, TaskState::Active);
    assert!(ctrl.title.contains('\u{202E}'));
}

#[test]
fn empty_titles_are_rejected() {
    let store = Store::open_in_memory().unwrap();
    assert!(matches!(
        store.create_task("", None, None),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(matches!(
        store.create_task("   \t\n  ", None, None),
        Err(StoreError::InvalidInput(_))
    ));

    let t = store.create_task("valid", None, None).unwrap();
    assert!(matches!(
        store.update_title(&t.id, "   ", None),
        Err(StoreError::InvalidInput(_))
    ));
}

#[test]
fn v0_migration_handles_nulls_malformed_scenes_idempotency_and_rollback() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("v0_messy.db");

    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (
                id            TEXT PRIMARY KEY,
                title         TEXT NOT NULL,
                state         TEXT NOT NULL DEFAULT 'active',
                project       TEXT,
                jump_type     TEXT,
                jump_value    TEXT,
                notes         TEXT,
                sort          INTEGER NOT NULL DEFAULT 0,
                created_at    INTEGER NOT NULL,
                updated_at    INTEGER NOT NULL,
                completed_at  INTEGER
            );
            CREATE TABLE settings (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            INSERT INTO tasks (id, title, state, project, jump_type, jump_value, notes, sort, created_at, updated_at, completed_at)
            VALUES
              ('nulls',    'All nulls',      'waiting', NULL, NULL,        NULL,          NULL, 0, 10, 10, NULL),
              ('bad-sc',   'Broken scene',   'active',  NULL, 'scene',     '[\"1\", 123', NULL, 1, 11, 11, NULL),
              ('empty-sc', 'Empty scene',    'active',  NULL, 'scene',     '[]',          NULL, 2, 12, 12, NULL),
              ('empty-ws', 'Empty ws',       'active',  NULL, 'workspace', '   ',         NULL, 3, 13, 13, NULL),
              ('cmd-only', 'Legacy command', 'active',  NULL, 'command',   'rm -rf /',    NULL, 4, 14, 14, NULL);",
        )
        .unwrap();
    }

    // Run migration once.
    let store = Store::open(&db_path).unwrap();
    assert_eq!(store.schema_version().unwrap(), 1);
    assert_eq!(store.get_task("nulls").unwrap().state, TaskState::Active);
    assert_eq!(store.get_task("nulls").unwrap().target, None);
    assert_eq!(store.get_task("bad-sc").unwrap().target, None);
    assert!(
        store
            .get_task("bad-sc")
            .unwrap()
            .notes
            .as_deref()
            .is_some_and(|notes| notes.contains("[\"1\", 123")),
        "the original scene should remain recoverable after migration"
    );
    assert_eq!(store.get_task("empty-sc").unwrap().target, None);
    assert_eq!(store.get_task("empty-ws").unwrap().target, None);
    let cmd = store.get_task("cmd-only").unwrap();
    assert_eq!(cmd.target, None);
    assert!(cmd.notes.unwrap().contains("rm -rf /"));
    drop(store);

    // Run open (migration check) a second time -> idempotent.
    let store2 = Store::open(&db_path).unwrap();
    assert_eq!(store2.list_tasks().unwrap().len(), 5);
    assert_eq!(store2.schema_version().unwrap(), 1);
}

#[test]
fn newer_schema_version_refuses_without_modifying_database() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("future.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE sentinel (v TEXT NOT NULL);
             INSERT INTO sentinel VALUES ('untouched');
             PRAGMA user_version = 99;",
        )
        .unwrap();
    }

    assert!(matches!(
        Store::open(&db_path),
        Err(StoreError::UnsupportedSchemaVersion { found: 99, max: 1 })
    ));

    // Verify DB was not altered or corrupted.
    let conn = Connection::open(&db_path).unwrap();
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    let sentinel: String = conn
        .query_row("SELECT v FROM sentinel", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 99);
    assert_eq!(sentinel, "untouched");
}

#[test]
fn v0_migration_keeps_healthy_rows_accessible_with_bad_sort_value() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("legacy.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE tasks (
            id TEXT PRIMARY KEY, title TEXT NOT NULL, state TEXT NOT NULL,
            project TEXT, jump_type TEXT, jump_value TEXT, notes TEXT,
            sort INTEGER NOT NULL, created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL, completed_at INTEGER
         );
         INSERT INTO tasks VALUES
            ('good', 'Healthy task', 'active', NULL, NULL, NULL, NULL, 0, 1, 1, NULL),
            ('bad', 'Bad sort value', 'active', NULL, NULL, NULL, NULL, 'unknown', 2, 2, NULL);",
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path).expect("a bad sort value should not prevent startup");
    assert_eq!(store.get_task("good").unwrap().title, "Healthy task");
    assert_eq!(store.get_task("bad").unwrap().title, "Bad sort value");
}

#[test]
fn failed_migration_rolls_back_atomically() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("rollback.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        // Create a pre-existing `tasks_v1` table so `CREATE TABLE tasks_v1` fails
        // partway through `migrate_to_v1` inside the transaction.
        conn.execute_batch(
            "CREATE TABLE tasks (
                id TEXT PRIMARY KEY, title TEXT NOT NULL, state TEXT NOT NULL,
                project TEXT, jump_type TEXT, jump_value TEXT, notes TEXT,
                sort INTEGER NOT NULL, created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL, completed_at INTEGER
             );
             INSERT INTO tasks VALUES ('keep', 'Original', 'active', NULL, NULL, NULL, NULL, 0, 1, 1, NULL);
             CREATE TABLE tasks_v1 (x INTEGER);",
        )
        .unwrap();
    }

    assert!(Store::open(&db_path).is_err());

    // Transaction rolled back: user_version is still 0 and original row is intact.
    let conn = Connection::open(&db_path).unwrap();
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    let title: String = conn
        .query_row("SELECT title FROM tasks WHERE id = 'keep'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(version, 0);
    assert_eq!(title, "Original");
}

#[test]
fn concurrent_writers_and_reorder_race_without_sqlite_busy_or_data_loss() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("concurrent.db");

    // Seed initial tasks.
    let seed = Store::open(&db_path).unwrap();
    let mut initial_ids = Vec::new();
    for i in 0..5 {
        let t = seed.create_task(&format!("seed-{i}"), None, None).unwrap();
        initial_ids.push(t.id);
    }
    drop(seed);

    let barrier = Arc::new(Barrier::new(4));
    let mut handles = Vec::new();

    // 2 writer threads adding tasks + updating settings.
    for w in 0..2 {
        let p = db_path.clone();
        let b = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            let mut store = Store::open(&p).unwrap();
            b.wait();
            for i in 0..15 {
                store
                    .create_task(&format!("worker-{w}-task-{i}"), Some("conc".into()), None)
                    .unwrap();
                store
                    .update_settings(SettingsPatch {
                        auto_collapse: Some(i % 2 == 0),
                        ..Default::default()
                    })
                    .unwrap();
            }
        }));
    }

    // 2 threads racing reorder + defer while tasks are being added.
    for _ in 0..2 {
        let p = db_path.clone();
        let b = Arc::clone(&barrier);
        let ids = initial_ids.clone();
        handles.push(std::thread::spawn(move || {
            let mut store = Store::open(&p).unwrap();
            b.wait();
            for i in 0..15 {
                let mut rev = ids.clone();
                if i % 2 == 0 {
                    rev.reverse();
                }
                store.reorder(&rev).unwrap();
                let _ = store.defer_task(&ids[i % ids.len()]);
            }
        }));
    }

    for h in handles {
        h.join().expect("worker thread panicked");
    }

    let final_store = Store::open(&db_path).unwrap();
    let all = final_store.list_tasks().unwrap();
    assert_eq!(all.len(), 5 + 30);
    let unique: HashSet<&str> = all.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(unique.len(), 35);
}

#[test]
fn concurrent_first_open_on_fresh_db_never_fails_with_database_locked() {
    for round in 0..5 {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(format!("fresh_{round}.db"));
        let barrier = Arc::new(Barrier::new(12));
        let mut handles = Vec::new();
        for i in 0..12 {
            let p = db_path.clone();
            let b = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                b.wait();
                let store = Store::open(&p).expect("concurrent first Store::open must not fail");
                store
                    .create_task(&format!("r{round}-t{i}"), None, None)
                    .unwrap();
            }));
        }
        for h in handles {
            h.join().expect("opener thread panicked");
        }
        let store = Store::open(&db_path).unwrap();
        assert_eq!(store.list_tasks().unwrap().len(), 12);
    }
}

proptest! {
    #[test]
    fn prop_reorder_preserves_task_set_and_applies_exact_order(
        count in 2usize..12,
        rot in 0usize..20,
    ) {
        let mut store = Store::open_in_memory().unwrap();
        let mut ids = Vec::with_capacity(count);
        for i in 0..count {
            let t = store.create_task(&format!("task-{i}"), None, None).unwrap();
            ids.push(t.id);
        }
        let mut expected = ids.clone();
        let k = rot % count;
        expected.rotate_left(k);

        store.reorder(&expected).unwrap();
        let got: Vec<String> = store.list_tasks().unwrap().into_iter().map(|t| t.id).collect();
        prop_assert_eq!(&got, &expected);
        let set_got: HashSet<String> = got.into_iter().collect();
        let set_orig: HashSet<String> = ids.into_iter().collect();
        prop_assert_eq!(set_got, set_orig);
    }

    #[test]
    fn prop_target_json_roundtrips(
        ws in "[a-zA-Z0-9_]{1,20}",
        scene in prop::collection::vec("[a-zA-Z0-9_]{1,10}", 1..8),
        wid in "[0-9]{1,8}",
        host in "[a-z]{3,12}",
    ) {
        let targets = [
            Target::AerospaceWorkspace { workspace: ws },
            Target::AerospaceScene { workspaces: scene },
            Target::AerospaceWindow { window_id: wid },
            Target::Url { url: format!("https://{host}.example.com/path") },
        ];
        for t in targets {
            let json = serde_json::to_string(&t).unwrap();
            let decoded = Target::from_stored_json(&json).unwrap();
            prop_assert_eq!(decoded, t);
        }
    }

    #[test]
    fn prop_corner_step_stays_closed_and_idempotent(
        c_idx in 0usize..4,
        d_idx in 0usize..4,
    ) {
        let corners = [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight];
        let dirs = [Direction::Left, Direction::Right, Direction::Up, Direction::Down];
        let c = corners[c_idx];
        let d = dirs[d_idx];
        let once = c.step(d);
        let twice = once.step(d);
        prop_assert!(corners.contains(&once));
        prop_assert_eq!(once, twice);
    }

    #[test]
    fn prop_parse_quick_add_never_panics(input in ".*") {
        if let Some((title, project)) = parse_quick_add(&input) {
            prop_assert!(!title.is_empty());
            if let Some(p) = project {
                prop_assert!(!p.is_empty());
            }
        }
    }
}
