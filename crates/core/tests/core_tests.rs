use std::collections::BTreeMap;

use rusqlite::Connection;
use tempfile::tempdir;

use task_stack_core::{
    migrations, parse_quick_add, Corner, Direction, HotkeyAction, JumpMode, ProviderError,
    ProviderRegistry, Settings, SettingsPatch, Store, StoreError, Target, TaskState,
    DEFAULT_CAPTURE_SCENE_HOTKEY, DEFAULT_CAPTURE_WS_HOTKEY, DEFAULT_SUMMON_HOTKEY,
    LEGACY_CAPTURE_SCENE_HOTKEY, LEGACY_CAPTURE_WS_HOTKEY, LEGACY_SUMMON_HOTKEY,
};

#[test]
fn id_prefix_matching_treats_wildcards_as_literals() {
    let store = Store::open_in_memory().unwrap();
    store.create_task("only task", None, None).unwrap();
    assert!(matches!(
        store.resolve_task_id("%"),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn deferring_a_completed_task_leaves_its_order_unchanged() {
    let mut store = Store::open_in_memory().unwrap();
    let task = store.create_task("completed task", None, None).unwrap();
    let completed = store.set_state(&task.id, TaskState::Done).unwrap();
    store.create_task("active task", None, None).unwrap();

    let _ = store.defer_task(&task.id);

    assert_eq!(store.get_task(&task.id).unwrap().sort, completed.sort);
}

#[test]
fn malformed_target_type_does_not_hide_unrelated_tasks() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.db");
    let store = Store::open(&path).unwrap();
    let good = store.create_task("healthy row", None, None).unwrap();
    let bad = store.create_task("malformed row", None, None).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute("UPDATE tasks SET target = X'00' WHERE id = ?1", [&bad.id])
        .unwrap();

    let tasks = store
        .list_tasks()
        .expect("a malformed target should not block the list");
    assert!(tasks.iter().any(|task| task.id == good.id));
}

#[test]
fn fresh_db_uses_new_non_colliding_defaults() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.schema_version().unwrap(), migrations::CURRENT_VERSION);

    let settings = store.get_settings().unwrap();
    assert_eq!(settings.corner, Corner::TopRight);
    assert_eq!(settings.jump_mode, JumpMode::Workspace);
    assert!(!settings.auto_collapse);
    assert_eq!(settings.hotkey(HotkeyAction::Summon), DEFAULT_SUMMON_HOTKEY);
    assert_eq!(
        settings.hotkey(HotkeyAction::CaptureScene),
        DEFAULT_CAPTURE_SCENE_HOTKEY
    );
    assert_eq!(
        settings.hotkey(HotkeyAction::CaptureWorkspace),
        DEFAULT_CAPTURE_WS_HOTKEY
    );
}

#[test]
fn crud_reorder_and_defer_flow() {
    let mut store = Store::open_in_memory().unwrap();

    let t1 = store
        .create_task(
            "first",
            Some("alpha".into()),
            Some(Target::AerospaceWorkspace {
                workspace: "1".into(),
            }),
        )
        .unwrap();
    let t2 = store
        .create_task(
            "second",
            None,
            Some(Target::AerospaceScene {
                workspaces: vec!["1".into(), "2".into()],
            }),
        )
        .unwrap();
    let t3 = store.create_task("third", None, None).unwrap();

    // Explicit order: t1, t2, t3
    store
        .reorder(&[t1.id.clone(), t2.id.clone(), t3.id.clone()])
        .unwrap();
    let listed = store.list_tasks().unwrap();
    let ids: Vec<&str> = listed.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, vec![t1.id.as_str(), t2.id.as_str(), t3.id.as_str()]);

    // Defer t1 -> drops to bottom of active queue
    store.defer_task(&t1.id).unwrap();
    let listed = store.list_tasks().unwrap();
    let ids: Vec<&str> = listed.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, vec![t2.id.as_str(), t3.id.as_str(), t1.id.as_str()]);

    // Complete and reopen
    let done = store.set_state(&t2.id, TaskState::Done).unwrap();
    assert_eq!(done.state, TaskState::Done);
    assert!(done.completed_at.is_some());

    let reopened = store.set_state(&t2.id, TaskState::Active).unwrap();
    assert_eq!(reopened.state, TaskState::Active);
    assert!(reopened.completed_at.is_none());

    // Update title, notes, target
    let renamed = store
        .update_title(&t3.id, "renamed", Some("beta".into()))
        .unwrap();
    assert_eq!(renamed.title, "renamed");
    assert_eq!(renamed.project.as_deref(), Some("beta"));

    let noted = store
        .set_notes(&t3.id, Some("some context".into()))
        .unwrap();
    assert_eq!(noted.notes.as_deref(), Some("some context"));

    let targeted = store
        .set_target(
            &t3.id,
            Some(Target::Url {
                url: "https://example.com".into(),
            }),
        )
        .unwrap();
    assert_eq!(
        targeted.target,
        Some(Target::Url {
            url: "https://example.com".into()
        })
    );

    // Prefix resolution works
    let prefix = &t3.id[..8];
    assert_eq!(store.resolve_task_id(prefix).unwrap(), t3.id);

    // Delete + not-found error
    store.delete_task(&t3.id).unwrap();
    assert!(matches!(
        store.get_task(&t3.id),
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        store.delete_task(&t3.id),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn settings_patch_merges_hotkeys_without_clobbering_others() {
    let mut store = Store::open_in_memory().unwrap();

    let mut hk = BTreeMap::new();
    hk.insert(HotkeyAction::Summon, "CmdOrCtrl+Shift+K".to_string());
    let updated = store
        .update_settings(SettingsPatch {
            corner: Some(Corner::BottomLeft),
            hotkeys: Some(hk),
            jump_mode: Some(JumpMode::Summon),
            auto_collapse: Some(true),
        })
        .unwrap();

    assert_eq!(updated.corner, Corner::BottomLeft);
    assert_eq!(updated.jump_mode, JumpMode::Summon);
    assert!(updated.auto_collapse);
    assert_eq!(updated.hotkey(HotkeyAction::Summon), "CmdOrCtrl+Shift+K");
    // Unpatched hotkeys remain intact.
    assert_eq!(
        updated.hotkey(HotkeyAction::CaptureScene),
        DEFAULT_CAPTURE_SCENE_HOTKEY
    );
    assert_eq!(
        updated.hotkey(HotkeyAction::CaptureWorkspace),
        DEFAULT_CAPTURE_WS_HOTKEY
    );

    // Reload from SQLite and verify persistence.
    assert_eq!(store.get_settings().unwrap(), updated);
}

#[test]
fn corner_stepping_matches_cardinal_edges() {
    assert_eq!(Corner::TopRight.step(Direction::Left), Corner::TopLeft);
    assert_eq!(Corner::TopRight.step(Direction::Right), Corner::TopRight);
    assert_eq!(Corner::TopRight.step(Direction::Down), Corner::BottomRight);
    assert_eq!(Corner::TopRight.step(Direction::Up), Corner::TopRight);

    assert_eq!(Corner::BottomLeft.step(Direction::Up), Corner::TopLeft);
    assert_eq!(
        Corner::BottomLeft.step(Direction::Right),
        Corner::BottomRight
    );
    assert_eq!(Corner::BottomLeft.step(Direction::Left), Corner::BottomLeft);
    assert_eq!(Corner::BottomLeft.step(Direction::Down), Corner::BottomLeft);
}

#[test]
fn parse_quick_add_extracts_first_hashtag_project() {
    assert_eq!(parse_quick_add("   "), None);
    assert_eq!(
        parse_quick_add("ship refactor #core"),
        Some(("ship refactor".into(), Some("core".into())))
    );
    assert_eq!(
        parse_quick_add("#solo"),
        Some(("#solo".into(), Some("solo".into())))
    );
    assert_eq!(
        parse_quick_add("plain task"),
        Some(("plain task".into(), None))
    );
}

#[test]
fn target_json_wire_format_and_unknown_future_fallback() {
    let scene = Target::AerospaceScene {
        workspaces: vec!["1".into(), "2".into()],
    };
    let json = serde_json::to_string(&scene).unwrap();
    assert_eq!(json, r#"{"kind":"aerospace.scene","workspaces":["1","2"]}"#);
    assert_eq!(Target::from_stored_json(&json).unwrap(), scene);

    // Unknown future target kind deserializes gracefully to Custom instead of failing.
    let future = r#"{"kind":"yabai.space","space_id":4}"#;
    let parsed = Target::from_stored_json(future).unwrap();
    match parsed {
        Target::Custom { provider, data } => {
            assert_eq!(provider, "yabai");
            assert_eq!(data["space_id"], 4);
        }
        other => panic!("expected Custom target, got {other:?}"),
    }
}

#[test]
fn migrate_v0_database_preserves_tasks_hotkeys_and_neutralizes_commands() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("state.db");

    // Seed a realistic v0 database (user_version == 0).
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
            INSERT INTO settings (key, value) VALUES ('corner', 'bottom-right');
            INSERT INTO settings (key, value) VALUES ('capture_hotkey', 'CmdOrCtrl+Shift+C');

            INSERT INTO tasks (id, title, state, project, jump_type, jump_value, notes, sort, created_at, updated_at)
            VALUES
              ('t-ws',  'Workspace task', 'waiting', 'app', 'workspace', 'dev', NULL, 0, 100, 100),
              ('t-sc',  'Scene task',     'active',  NULL,  'scene', '[\"1\",\"2\"]', NULL, 1, 101, 101),
              ('t-win', 'Window task',    'active',  NULL,  'window', '42', NULL, 2, 102, 102),
              ('t-url', 'URL task',       'done',    NULL,  'url', 'https://example.com', NULL, 3, 103, 103),
              ('t-cmd', 'Cmd task',       'active',  NULL,  'command', 'echo hi', 'existing note', 4, 104, 104);",
        )
        .unwrap();
    }

    // Opening via Store triggers v0 -> v1 migration.
    let store = Store::open(&db_path).unwrap();
    assert_eq!(store.schema_version().unwrap(), 1);

    // Waiting state folded to active; workspace converted to typed Target.
    let ws = store.get_task("t-ws").unwrap();
    assert_eq!(ws.state, TaskState::Active);
    assert_eq!(
        ws.target,
        Some(Target::AerospaceWorkspace {
            workspace: "dev".into()
        })
    );

    let sc = store.get_task("t-sc").unwrap();
    assert_eq!(
        sc.target,
        Some(Target::AerospaceScene {
            workspaces: vec!["1".into(), "2".into()]
        })
    );

    let win = store.get_task("t-win").unwrap();
    assert_eq!(
        win.target,
        Some(Target::AerospaceWindow {
            window_id: "42".into()
        })
    );

    let url = store.get_task("t-url").unwrap();
    assert_eq!(url.state, TaskState::Done);
    assert_eq!(
        url.target,
        Some(Target::Url {
            url: "https://example.com".into()
        })
    );

    // Dangerous `command` target was cleared and preserved safely in `notes`.
    let cmd = store.get_task("t-cmd").unwrap();
    assert_eq!(cmd.target, None);
    let notes = cmd.notes.unwrap();
    assert!(notes.contains("existing note"));
    assert!(notes.contains("echo hi"));

    // Unset hotkeys were explicitly preserved with legacy v0 defaults, while
    // already-customized hotkeys were left untouched.
    let settings = store.get_settings().unwrap();
    assert_eq!(settings.corner, Corner::BottomRight);
    assert_eq!(settings.hotkey(HotkeyAction::Summon), LEGACY_SUMMON_HOTKEY);
    assert_eq!(
        settings.hotkey(HotkeyAction::CaptureScene),
        "CmdOrCtrl+Shift+C"
    );
    assert_eq!(
        settings.hotkey(HotkeyAction::CaptureWorkspace),
        LEGACY_CAPTURE_WS_HOTKEY
    );
    // Double-check the legacy const for capture scene is distinct from custom value.
    assert_eq!(LEGACY_CAPTURE_SCENE_HOTKEY, "CmdOrCtrl+Shift+Space");

    // Re-opening is idempotent.
    drop(store);
    let store2 = Store::open(&db_path).unwrap();
    assert_eq!(store2.list_tasks().unwrap().len(), 5);
}

#[test]
fn newer_schema_version_is_rejected() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("future.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
    }
    let err = Store::open(&db_path).err().expect("expected version error");
    assert!(matches!(
        err,
        StoreError::UnsupportedSchemaVersion { found: 99, max: 1 }
    ));
}

#[test]
fn data_version_detects_external_writer() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("shared.db");

    let reader = Store::open(&db_path).unwrap();
    let v0 = reader.data_version().unwrap();

    let writer = Store::open(&db_path).unwrap();
    writer.create_task("from cli", None, None).unwrap();

    let v1 = reader.data_version().unwrap();
    assert_ne!(
        v0, v1,
        "PRAGMA data_version should advance after external write"
    );
}

#[test]
fn registry_unknown_provider_and_fallback_badge() {
    let registry = ProviderRegistry::new();
    let target = Target::Url {
        url: "https://example.com".into(),
    };
    let err = registry.jump(&target, &Default::default()).unwrap_err();
    assert!(matches!(err, ProviderError::UnknownProvider(ref id) if id == "url"));

    let badge = registry.describe(&target);
    assert_eq!(badge.glyph.as_deref(), Some("↗"));
    assert_eq!(badge.label, "https://example.com");

    // Settings JSON contract check
    let s = Settings::default();
    let val = serde_json::to_value(&s).unwrap();
    assert_eq!(val["corner"], "top-right");
    assert_eq!(val["jump_mode"], "workspace");
    assert_eq!(val["hotkeys"]["summon"], DEFAULT_SUMMON_HOTKEY);
}
