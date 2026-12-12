use thiserror::Error;

/// Errors returned by the SQLite store and migration runner.
#[derive(Debug, Error)]
pub enum StoreError {
    #[error("could not resolve home directory")]
    HomeDirUnavailable,

    #[error("filesystem error: {0}")]
    Io(#[from] std::io::Error),

    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("task not found: {0}")]
    NotFound(String),

    #[error("ambiguous task id prefix '{prefix}' matches {matches} tasks")]
    AmbiguousId { prefix: String, matches: usize },

    #[error("database schema version {found} is newer than supported version {max}")]
    UnsupportedSchemaVersion { found: i32, max: i32 },

    #[error("invalid setting value for '{key}': {value}")]
    InvalidSetting { key: String, value: String },

    #[error("invalid input: {0}")]
    InvalidInput(String),
}

/// Errors returned by jump/capture providers.
#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("unknown provider: {0}")]
    UnknownProvider(String),

    #[error("no provider supports capture scope '{0}'")]
    NoCaptureProvider(String),

    #[error("unsupported operation: {0}")]
    Unsupported(String),

    #[error("invalid target: {0}")]
    InvalidTarget(String),

    #[error("provider unavailable: {0}")]
    Unavailable(String),

    #[error("{0}")]
    Failed(String),
}
