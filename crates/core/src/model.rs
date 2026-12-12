use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// User-controlled task lifecycle state.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    #[default]
    Active,
    Done,
}

impl TaskState {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Active => "active",
            TaskState::Done => "done",
        }
    }
}

impl FromStr for TaskState {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "active" => Ok(TaskState::Active),
            "done" => Ok(TaskState::Done),
            other => Err(format!("invalid task state: {other}")),
        }
    }
}

/// Typed jump target bound to a task.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind")]
pub enum Target {
    #[serde(rename = "aerospace.workspace")]
    AerospaceWorkspace { workspace: String },

    #[serde(rename = "aerospace.scene")]
    AerospaceScene { workspaces: Vec<String> },

    #[serde(rename = "aerospace.window")]
    AerospaceWindow { window_id: String },

    #[serde(rename = "url")]
    Url { url: String },

    /// Forward-compatible target for custom or future providers.
    #[serde(rename = "custom")]
    Custom {
        provider: String,
        #[serde(default)]
        data: serde_json::Value,
    },
}

impl Target {
    /// Returns the provider identifier responsible for handling this target.
    pub fn provider_id(&self) -> &str {
        match self {
            Target::AerospaceWorkspace { .. }
            | Target::AerospaceScene { .. }
            | Target::AerospaceWindow { .. } => "aerospace",
            Target::Url { .. } => "url",
            Target::Custom { provider, .. } => provider.as_str(),
        }
    }

    /// Deserialize a target from stored JSON, falling back to `Target::Custom`
    /// if the JSON uses an unknown future `kind` so older binaries never fail
    /// to load a database.
    pub fn from_stored_json(raw: &str) -> Result<Self, serde_json::Error> {
        match serde_json::from_str::<Target>(raw) {
            Ok(target) => Ok(target),
            Err(primary_err) => {
                let value: serde_json::Value = serde_json::from_str(raw)?;
                if let Some(obj) = value.as_object() {
                    if let Some(kind) = obj.get("kind").and_then(|v| v.as_str()) {
                        let provider = obj
                            .get("provider")
                            .and_then(|v| v.as_str())
                            .or_else(|| kind.split('.').next())
                            .unwrap_or("unknown")
                            .to_string();
                        return Ok(Target::Custom {
                            provider,
                            data: value,
                        });
                    }
                }
                Err(primary_err)
            }
        }
    }
}

/// Provider-rendered display metadata for a task's jump target.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TargetBadge {
    /// Short glyph shown in a pill, e.g. `"⧉ 3"`, `"▭"`, `"↗"`.
    pub glyph: Option<String>,
    /// Human-readable summary shown next to the pill, e.g. `"1 · 2 · 3"`.
    pub label: String,
    /// Optional tooltip explaining the binding.
    pub tooltip: Option<String>,
}

/// Persisted task record.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub state: TaskState,
    pub project: Option<String>,
    pub target: Option<Target>,
    pub notes: Option<String>,
    pub sort: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
}

/// Task paired with its provider-rendered badge for UI shells.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TaskView {
    #[serde(flatten)]
    pub task: Task,
    pub badge: Option<TargetBadge>,
}

/// Parse quick-add input like `"fix auth #infra"` into `(title, project)`.
/// Returns `None` if the input is empty or whitespace-only.
pub fn parse_quick_add(raw: &str) -> Option<(String, Option<String>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut project = None;
    let mut parts = Vec::new();
    for token in trimmed.split_whitespace() {
        if project.is_none() && token.starts_with('#') && token.len() > 1 {
            project = Some(token[1..].to_string());
        } else {
            parts.push(token);
        }
    }

    let title = if parts.is_empty() {
        trimmed.to_string()
    } else {
        parts.join(" ")
    };

    Some((title, project))
}
