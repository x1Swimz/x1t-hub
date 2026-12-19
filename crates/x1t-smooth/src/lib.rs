pub mod engine;
pub mod pipeline;
pub mod probe;
pub mod settings;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum SmoothError {
    #[error("{0}")]
    Blur(#[from] x1t_blur::BlurError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("Probe error: {0}")]
    Probe(String),
    #[error("Render cancelled")]
    Cancelled,
}

impl From<SmoothError> for String {
    fn from(err: SmoothError) -> Self {
        err.to_string()
    }
}
