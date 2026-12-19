pub mod accumulator;
pub mod manifest;
pub mod pipe_io;
pub mod pipeline;
pub mod rife;
pub mod runtime_manager;
pub mod scdet;
pub mod settings;
pub mod weights;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum BlurError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("Runtime unavailable: {0}")]
    RuntimeUnavailable(String),
    #[error("Inference error: {0}")]
    Inference(String),
    #[error("Subprocess error: {0}")]
    Subprocess(String),
    #[error("Render cancelled")]
    Cancelled,
}

impl From<BlurError> for String {
    fn from(err: BlurError) -> Self {
        err.to_string()
    }
}
