use thiserror::Error;

/// Unified error type across all X1T Hub Rust crates with exact Python CLI exit code parity.
#[derive(Debug, Error)]
pub enum X1tError {
    #[error("{0}")]
    Usage(String),

    #[error("{0}")]
    FileOrPatch(String),

    #[error("{0}")]
    Blocked(String),

    #[error("{0}")]
    Unavailable(String),

    #[error("{0}")]
    Parse(String),

    #[error("{0}")]
    Network(String),

    #[error("cancelled")]
    Cancelled,

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

impl X1tError {
    /// Exit code matching `engine/x1t_cli.py`, `fps_patcher/cli.py`, and `X1T Checker/src/cli.py`.
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Usage(_) => 2,
            Self::Blocked(_) => 3,
            Self::Unavailable(_) => 4,
            Self::Parse(_) => 5,
            Self::Cancelled => 130,
            Self::FileOrPatch(_) | Self::Network(_) | Self::Io(_) | Self::Json(_) => 1,
        }
    }
}

pub type Result<T> = std::result::Result<T, X1tError>;
