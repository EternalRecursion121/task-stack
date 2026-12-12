use rusqlite::types::ValueRef;
use rusqlite::{Connection, Row, TransactionBehavior};

use crate::error::StoreError;
use crate::model::Target;
use crate::settings::HotkeyAction;
use crate::store::now_millis;

pub const CURRENT_VERSION: i32 = 1;

/// Run any pending schema migrations inside `IMMEDIATE` transactions using
/// `PRAGMA user_version`, avoiding TOCTOU races when multiple processes open a
/// fresh database simultaneously.
pub fn run(conn: &mut Connection) -> Result<(), StoreError> {
    // Fast read-only check before taking a write lock on already-migrated DBs.
    let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > CURRENT_VERSION {
        return Err(StoreError::UnsupportedSchemaVersion {
            found: version,
            max: CURRENT_VERSION,
        });
    }
    if version < 1 {
        migrate_to_v1(conn)?;
    }
    Ok(())
}

fn table_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |r| r.get(0),
    )?;
    Ok(count > 0)
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Convert legacy v0 `(jump_type, jump_value)` into a typed `Target`.
/// Returns `(target_json, migrated_command_note)`.
fn convert_legacy_jump(
    jump_type: Option<&str>,
    jump_value: Option<&str>,
) -> Result<(Option<String>, Option<String>), StoreError> {
    let (Some(jtype), Some(jval)) = (jump_type, jump_value) else {
        return Ok((None, None));
    };
    let val = jval.trim();
    if val.is_empty() {
        return Ok((None, None));
    }

    match jtype {
        "workspace" => {
            let t = Target::AerospaceWorkspace {
                workspace: val.to_string(),
            };
            Ok((Some(serde_json::to_string(&t)?), None))
        }
        "scene" => {
            let workspaces: Vec<String> = match serde_json::from_str(val) {
                Ok(list) => list,
                Err(_) if val.starts_with('[') => {
                    return Ok((
                        None,
                        Some(format!("[migrated malformed scene target]: {val}")),
                    ));
                }
                Err(_) => vec![val.to_string()],
            };
            if workspaces.is_empty() {
                return Ok((None, None));
            }
            let t = Target::AerospaceScene { workspaces };
            Ok((Some(serde_json::to_string(&t)?), None))
        }
        "window" => {
            let t = Target::AerospaceWindow {
                window_id: val.to_string(),
            };
            Ok((Some(serde_json::to_string(&t)?), None))
        }
        "url" => {
            let t = Target::Url {
                url: val.to_string(),
            };
            Ok((Some(serde_json::to_string(&t)?), None))
        }
        // Dropping arbitrary shell execution (`sh -c`). Preserve the old command
        // in notes so nothing is silently lost.
        "command" => Ok((
            None,
            Some(format!("[migrated command target disabled]: {val}")),
        )),
        other => {
            let t = Target::Custom {
                provider: other.to_string(),
                data: serde_json::json!({ "value": val }),
            };
            Ok((Some(serde_json::to_string(&t)?), None))
        }
    }
}

fn migrate_to_v1(conn: &mut Connection) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    // Re-check schema version under the IMMEDIATE write lock in case another
    // process completed the migration while we waited.
    let version: i32 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > CURRENT_VERSION {
        return Err(StoreError::UnsupportedSchemaVersion {
            found: version,
            max: CURRENT_VERSION,
        });
    }
    if version >= 1 {
        return Ok(());
    }

    let had_tasks_table = table_exists(&tx, "tasks")?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS settings (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );",
    )?;

    if !had_tasks_table {
        // Fresh database: create the v1 schema directly. Leave `settings` empty
        // so `Settings::default()` supplies the new non-colliding defaults.
        tx.execute_batch(
            "CREATE TABLE tasks (
                id           TEXT PRIMARY KEY,
                title        TEXT NOT NULL,
                state        TEXT NOT NULL DEFAULT 'active',
                project      TEXT,
                target       TEXT,
                notes        TEXT,
                sort         INTEGER NOT NULL DEFAULT 0,
                created_at   INTEGER NOT NULL,
                updated_at   INTEGER NOT NULL,
                completed_at INTEGER
            );",
        )?;
    } else {
        // Existing v0 database: migrate legacy rows into v1 schema.
        let has_legacy_jump = column_exists(&tx, "tasks", "jump_type")?;
        let has_target_col = column_exists(&tx, "tasks", "target")?;

        tx.execute_batch(
            "CREATE TABLE tasks_v1 (
                id           TEXT PRIMARY KEY,
                title        TEXT NOT NULL,
                state        TEXT NOT NULL DEFAULT 'active',
                project      TEXT,
                target       TEXT,
                notes        TEXT,
                sort         INTEGER NOT NULL DEFAULT 0,
                created_at   INTEGER NOT NULL,
                updated_at   INTEGER NOT NULL,
                completed_at INTEGER
            );",
        )?;

        struct LegacyRow {
            id: String,
            title: String,
            state: String,
            project: Option<String>,
            jump_type: Option<String>,
            jump_value: Option<String>,
            target: Option<String>,
            notes: Option<String>,
            sort: i64,
            created_at: i64,
            updated_at: i64,
            completed_at: Option<i64>,
        }

        let select_sql = match (has_legacy_jump, has_target_col) {
            (true, true) => {
                "SELECT id, title, state, project, jump_type, jump_value, target, notes, sort, created_at, updated_at, completed_at FROM tasks"
            }
            (true, false) => {
                "SELECT id, title, state, project, jump_type, jump_value, NULL AS target, notes, sort, created_at, updated_at, completed_at FROM tasks"
            }
            (false, true) => {
                "SELECT id, title, state, project, NULL AS jump_type, NULL AS jump_value, target, notes, sort, created_at, updated_at, completed_at FROM tasks"
            }
            (false, false) => {
                "SELECT id, title, state, project, NULL AS jump_type, NULL AS jump_value, NULL AS target, notes, sort, created_at, updated_at, completed_at FROM tasks"
            }
        };

        let fallback_now = now_millis();
        let legacy_rows: Vec<LegacyRow> = {
            let mut stmt = tx.prepare(select_sql)?;
            let mapped = stmt.query_map([], |r| {
                Ok(LegacyRow {
                    id: req_text(r, 0)?,
                    title: opt_text(r, 1).unwrap_or_else(|| "Untitled task".to_string()),
                    state: opt_text(r, 2).unwrap_or_else(|| "active".to_string()),
                    project: opt_text(r, 3),
                    jump_type: opt_text(r, 4),
                    jump_value: opt_text(r, 5),
                    target: opt_text(r, 6),
                    notes: opt_text(r, 7),
                    sort: int_or(r, 8, 0),
                    created_at: int_or(r, 9, fallback_now),
                    updated_at: int_or(r, 10, fallback_now),
                    completed_at: opt_int(r, 11),
                })
            })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };

        {
            let mut insert = tx.prepare(
                "INSERT INTO tasks_v1 (id, title, state, project, target, notes, sort, created_at, updated_at, completed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;

            for row in legacy_rows {
                // Fold legacy "waiting" (and any unexpected non-done state) back into "active".
                let state = if row.state == "done" {
                    "done"
                } else {
                    "active"
                };

                let (target, migrated_note) = if row.target.is_some() {
                    (row.target, None)
                } else {
                    convert_legacy_jump(row.jump_type.as_deref(), row.jump_value.as_deref())?
                };

                let notes = match (row.notes, migrated_note) {
                    (Some(existing), Some(extra)) if !existing.trim().is_empty() => {
                        Some(format!("{existing}\n{extra}"))
                    }
                    (_, Some(extra)) => Some(extra),
                    (existing, None) => existing,
                };

                insert.execute(rusqlite::params![
                    row.id,
                    row.title,
                    state,
                    row.project,
                    target,
                    notes,
                    row.sort,
                    row.created_at,
                    row.updated_at,
                    row.completed_at,
                ])?;
            }
        }

        tx.execute_batch(
            "DROP TABLE tasks;
             ALTER TABLE tasks_v1 RENAME TO tasks;",
        )?;

        // Existing install: explicitly persist legacy hotkey defaults where the
        // user never saved a custom binding, so upgrading never silently alters
        // their live shortcuts while new installs get the non-colliding defaults.
        for action in HotkeyAction::ALL {
            tx.execute(
                "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
                rusqlite::params![action.db_key(), action.legacy_default_binding()],
            )?;
        }
    }

    tx.pragma_update(None, "user_version", CURRENT_VERSION)?;
    tx.commit()?;
    Ok(())
}

fn req_text(row: &Row, idx: usize) -> rusqlite::Result<String> {
    match row.get_ref(idx)? {
        ValueRef::Text(b) => Ok(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Integer(i) => Ok(i.to_string()),
        ValueRef::Real(f) => Ok(f.to_string()),
        ValueRef::Null | ValueRef::Blob(_) => row.get(idx),
    }
}

fn opt_text(row: &Row, idx: usize) -> Option<String> {
    match row.get_ref(idx).ok()? {
        ValueRef::Text(b) => Some(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(f.to_string()),
        ValueRef::Null | ValueRef::Blob(_) => None,
    }
}

fn int_or(row: &Row, idx: usize, fallback: i64) -> i64 {
    opt_int(row, idx).unwrap_or(fallback)
}

fn opt_int(row: &Row, idx: usize) -> Option<i64> {
    match row.get_ref(idx).ok()? {
        ValueRef::Integer(i) => Some(i),
        ValueRef::Real(f) => Some(f as i64),
        ValueRef::Text(b) => std::str::from_utf8(b).ok()?.trim().parse::<i64>().ok(),
        ValueRef::Null | ValueRef::Blob(_) => None,
    }
}
