use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, Row};

use crate::error::StoreError;
use crate::migrations;
use crate::model::{Target, Task, TaskState};
use crate::settings::{Corner, HotkeyAction, JumpMode, Settings, SettingsPatch};

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Default database path: `~/.task-stack/state.db`.
pub fn default_db_path() -> Result<PathBuf, StoreError> {
    let home = dirs::home_dir().ok_or(StoreError::HomeDirUnavailable)?;
    Ok(home.join(".task-stack").join("state.db"))
}

/// SQLite-backed persistence store for tasks and settings.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Open (creating parent directories if needed) a SQLite database at `path`,
    /// configure WAL + `busy_timeout`, and run pending migrations.
    ///
    /// Retries transient `SQLITE_BUSY` / `SQLITE_LOCKED` errors during the
    /// initial WAL mode switch and migration, because SQLite can immediately
    /// return `SQLITE_BUSY` when multiple processes simultaneously transition a
    /// brand-new database into WAL mode.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut conn = Connection::open(path)?;
        let jitter = u64::from(std::process::id() % 17);
        const MAX_ATTEMPTS: usize = 40;
        let mut last_err = None;
        for attempt in 0..MAX_ATTEMPTS {
            match init_connection(&mut conn, true) {
                Ok(()) => return Ok(Self { conn }),
                Err(err) if is_busy_error(&err) && attempt + 1 < MAX_ATTEMPTS => {
                    last_err = Some(err);
                    let delay_ms = (10 + (attempt as u64) * 15).min(150) + jitter;
                    std::thread::sleep(Duration::from_millis(delay_ms));
                }
                Err(err) => return Err(err),
            }
        }
        Err(last_err.expect("retry loop exhausted without error"))
    }

    /// Open the default database at `~/.task-stack/state.db`.
    pub fn open_default() -> Result<Self, StoreError> {
        Self::open(default_db_path()?)
    }

    /// Open an isolated in-memory database (primarily for tests).
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let mut conn = Connection::open_in_memory()?;
        configure_connection(&mut conn, false)?;
        migrations::run(&mut conn)?;
        Ok(Self { conn })
    }

    /// Returns SQLite's `PRAGMA data_version`, which increments whenever another
    /// connection modifies the database file.
    pub fn data_version(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row("PRAGMA data_version", [], |r| r.get(0))?)
    }

    pub fn schema_version(&self) -> Result<i32, StoreError> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    pub fn list_tasks(&self) -> Result<Vec<Task>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM tasks ORDER BY sort ASC, created_at DESC")?;
        let rows = stmt.query_map([], row_to_task)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_task(&self, id: &str) -> Result<Task, StoreError> {
        self.conn
            .query_row("SELECT * FROM tasks WHERE id = ?1", [id], row_to_task)
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => StoreError::NotFound(id.to_string()),
                other => StoreError::Sqlite(other),
            })
    }

    /// Resolve a full task ID or unique literal ID prefix (useful for CLI commands).
    pub fn resolve_task_id(&self, id_or_prefix: &str) -> Result<String, StoreError> {
        if id_or_prefix.is_empty() {
            return Err(StoreError::NotFound(String::new()));
        }
        if self.get_task(id_or_prefix).is_ok() {
            return Ok(id_or_prefix.to_string());
        }
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM tasks WHERE substr(id, 1, length(?1)) = ?1")?;
        let matches: Vec<String> = stmt
            .query_map([id_or_prefix], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        match matches.len() {
            0 => Err(StoreError::NotFound(id_or_prefix.to_string())),
            1 => Ok(matches.into_iter().next().unwrap()),
            n => Err(StoreError::AmbiguousId {
                prefix: id_or_prefix.to_string(),
                matches: n,
            }),
        }
    }

    pub fn create_task(
        &self,
        title: &str,
        project: Option<String>,
        target: Option<Target>,
    ) -> Result<Task, StoreError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(StoreError::InvalidInput(
                "task title cannot be empty".to_string(),
            ));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_millis();
        // New tasks sort to the top of their group (most-negative sort first).
        let sort = -now;
        let target_json = serialize_target(target.as_ref())?;
        self.conn.execute(
            "INSERT INTO tasks (id, title, state, project, target, sort, created_at, updated_at)
             VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, ?6)",
            rusqlite::params![id, title, project, target_json, sort, now],
        )?;
        self.get_task(&id)
    }

    pub fn set_state(&self, id: &str, state: TaskState) -> Result<Task, StoreError> {
        let now = now_millis();
        let completed_at = match state {
            TaskState::Done => Some(now),
            TaskState::Active => None,
        };
        let changed = self.conn.execute(
            "UPDATE tasks SET state = ?2, completed_at = ?3, updated_at = ?4 WHERE id = ?1",
            rusqlite::params![id, state.as_str(), completed_at, now],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(id.to_string()));
        }
        self.get_task(id)
    }

    pub fn update_title(
        &self,
        id: &str,
        title: &str,
        project: Option<String>,
    ) -> Result<Task, StoreError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(StoreError::InvalidInput(
                "task title cannot be empty".to_string(),
            ));
        }
        let changed = self.conn.execute(
            "UPDATE tasks SET title = ?2, project = ?3, updated_at = ?4 WHERE id = ?1",
            rusqlite::params![id, title, project, now_millis()],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(id.to_string()));
        }
        self.get_task(id)
    }

    pub fn set_notes(&self, id: &str, notes: Option<String>) -> Result<Task, StoreError> {
        let changed = self.conn.execute(
            "UPDATE tasks SET notes = ?2, updated_at = ?3 WHERE id = ?1",
            rusqlite::params![id, notes, now_millis()],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(id.to_string()));
        }
        self.get_task(id)
    }

    pub fn set_target(&self, id: &str, target: Option<Target>) -> Result<Task, StoreError> {
        let target_json = serialize_target(target.as_ref())?;
        let changed = self.conn.execute(
            "UPDATE tasks SET target = ?2, updated_at = ?3 WHERE id = ?1",
            rusqlite::params![id, target_json, now_millis()],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(id.to_string()));
        }
        self.get_task(id)
    }

    pub fn delete_task(&self, id: &str) -> Result<(), StoreError> {
        let changed = self.conn.execute("DELETE FROM tasks WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(StoreError::NotFound(id.to_string()));
        }
        Ok(())
    }

    /// Rewrite the `sort` column for an ordered list of ids (`0..n`).
    pub fn reorder(&mut self, ids: &[String]) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        for (i, id) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE tasks SET sort = ?2 WHERE id = ?1",
                rusqlite::params![id, i as i64],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Move an active task to the bottom of the active queue.
    /// Rejects completed tasks so their position in Done is never altered.
    pub fn defer_task(&mut self, id: &str) -> Result<Task, StoreError> {
        let target_task = self.get_task(id)?;
        if target_task.state != TaskState::Active {
            return Err(StoreError::InvalidInput(
                "cannot defer a completed task".to_string(),
            ));
        }
        let active_ids: Vec<String> = self
            .list_tasks()?
            .into_iter()
            .filter(|t| t.state == TaskState::Active && t.id != target_task.id)
            .map(|t| t.id)
            .chain(std::iter::once(target_task.id.clone()))
            .collect();
        self.reorder(&active_ids)?;
        self.get_task(&target_task.id)
    }

    pub fn get_settings(&self) -> Result<Settings, StoreError> {
        let mut settings = Settings::default();

        if let Some(raw) = self.get_raw_setting("corner")? {
            if let Ok(corner) = Corner::from_str(&raw) {
                settings.corner = corner;
            }
        }

        for action in HotkeyAction::ALL {
            if let Some(raw) = self.get_raw_setting(action.db_key())? {
                settings.hotkeys.insert(action, raw);
            }
        }

        if let Some(raw) = self.get_raw_setting("jump_mode")? {
            if let Ok(mode) = JumpMode::from_str(&raw) {
                settings.jump_mode = mode;
            }
        }

        if let Some(raw) = self.get_raw_setting("auto_collapse")? {
            settings.auto_collapse = raw == "true";
        }

        Ok(settings)
    }

    pub fn update_settings(&mut self, patch: SettingsPatch) -> Result<Settings, StoreError> {
        let mut next = self.get_settings()?;
        next.apply_patch(patch.clone());

        let tx = self.conn.transaction()?;
        if let Some(corner) = patch.corner {
            upsert_setting(&tx, "corner", corner.as_str())?;
        }
        if let Some(hotkeys) = patch.hotkeys {
            for (action, binding) in hotkeys {
                upsert_setting(&tx, action.db_key(), binding.trim())?;
            }
        }
        if let Some(jump_mode) = patch.jump_mode {
            upsert_setting(&tx, "jump_mode", jump_mode.as_str())?;
        }
        if let Some(auto_collapse) = patch.auto_collapse {
            upsert_setting(
                &tx,
                "auto_collapse",
                if auto_collapse { "true" } else { "false" },
            )?;
        }
        tx.commit()?;

        Ok(next)
    }

    fn get_raw_setting(&self, key: &str) -> Result<Option<String>, StoreError> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(StoreError::Sqlite(other)),
            })
    }
}

fn init_connection(conn: &mut Connection, enable_wal: bool) -> Result<(), StoreError> {
    configure_connection(conn, enable_wal)?;
    migrations::run(conn)
}

fn is_busy_error(err: &StoreError) -> bool {
    matches!(
        err,
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(ffi, _))
            if matches!(ffi.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

fn configure_connection(conn: &mut Connection, enable_wal: bool) -> Result<(), StoreError> {
    // Set busy_timeout FIRST so concurrent openers setting journal_mode=WAL
    // wait cleanly instead of failing with SQLITE_BUSY.
    conn.pragma_update(None, "busy_timeout", 5000)?;
    if enable_wal {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

fn upsert_setting(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, value],
    )?;
    Ok(())
}

fn serialize_target(target: Option<&Target>) -> Result<Option<String>, StoreError> {
    target
        .map(serde_json::to_string)
        .transpose()
        .map_err(Into::into)
}

fn opt_text_col(row: &Row, col: &str) -> Option<String> {
    match row.get_ref(col).ok()? {
        ValueRef::Text(b) => Some(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(f.to_string()),
        ValueRef::Null | ValueRef::Blob(_) => None,
    }
}

fn opt_int_col(row: &Row, col: &str) -> Option<i64> {
    match row.get_ref(col).ok()? {
        ValueRef::Integer(i) => Some(i),
        ValueRef::Real(f) => Some(f as i64),
        ValueRef::Text(b) => std::str::from_utf8(b).ok()?.trim().parse::<i64>().ok(),
        ValueRef::Null | ValueRef::Blob(_) => None,
    }
}

fn row_to_task(row: &Row) -> rusqlite::Result<Task> {
    let raw_state = opt_text_col(row, "state").unwrap_or_else(|| "active".to_string());
    let state = TaskState::from_str(&raw_state).unwrap_or(TaskState::Active);

    let target = opt_text_col(row, "target")
        .filter(|raw| !raw.trim().is_empty())
        .and_then(|raw| Target::from_stored_json(&raw).ok());

    Ok(Task {
        id: row.get("id")?,
        title: opt_text_col(row, "title").unwrap_or_default(),
        state,
        project: opt_text_col(row, "project"),
        target,
        notes: opt_text_col(row, "notes"),
        sort: opt_int_col(row, "sort").unwrap_or(0),
        created_at: opt_int_col(row, "created_at").unwrap_or(0),
        updated_at: opt_int_col(row, "updated_at").unwrap_or(0),
        completed_at: opt_int_col(row, "completed_at"),
    })
}
