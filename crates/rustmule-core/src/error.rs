use std::io;

/// Errors returned by [`crate::Engine`] operations.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EngineError {
    /// The operation needs a server connection.
    #[error("not connected to a server")]
    NotConnected,

    /// The referenced item does not exist.
    #[error("{0} not found")]
    NotFound(String),

    /// The item already exists.
    #[error("{0} already exists")]
    AlreadyExists(String),

    /// The caller sent invalid input.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Protocol-level failure.
    #[error(transparent)]
    Proto(#[from] ed2k_proto::Error),

    /// File-system failure.
    #[error("i/o error")]
    Io(#[from] io::Error),
}

/// Result alias for the engine.
pub type Result<T, E = EngineError> = std::result::Result<T, E>;
