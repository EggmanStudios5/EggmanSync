use eggman_common::{CommonError, ConflictDetails};
use thiserror::Error;

/// Errors produced by `eggman-core` sync state, transport, file watching, and engine operations.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error(transparent)]
    Common(#[from] CommonError),

    #[error("local state database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("server unreachable: {0}")]
    NetworkUnreachable(String),

    #[error("authentication failed: {0}")]
    AuthFailed(String),

    #[error("sync conflict on '{path}'", path = .0.path)]
    Conflict(Box<ConflictDetails>),

    #[error("server API error ({status} {code}): {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },

    #[error("file watcher error: {0}")]
    Watcher(String),

    #[error("file is still being modified: {path}")]
    UnstableFile { path: String },

    #[error("internal sync error: {0}")]
    Internal(String),
}

impl CoreError {
    /// Returns `true` when this error represents a transient network or server-availability
    /// outage where pending operations should remain queued for retry.
    pub fn is_network_error(&self) -> bool {
        match self {
            Self::NetworkUnreachable(_) => true,
            Self::Http(err) => err.is_connect() || err.is_timeout() || err.is_request(),
            Self::Api { status, .. } => *status >= 500 || *status == 429,
            _ => false,
        }
    }
}
