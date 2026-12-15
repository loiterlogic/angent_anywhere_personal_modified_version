use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConnectorError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("queue byte budget exceeded: {pending_bytes} + {incoming_bytes} > {max_bytes}")]
    QueueFull {
        pending_bytes: i64,
        incoming_bytes: i64,
        max_bytes: i64,
    },
    #[error("adapter error: {0}")]
    Adapter(String),
}
