use thiserror::Error;

pub type AppResult<T> = Result<T, AppError>;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Archive extraction error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("WebSocket error: {0}")]
    WebSocket(String),

    #[error("Process error: {0}")]
    Process(String),

    #[error("Platform error: {0}")]
    Platform(String),

    #[error("{0}")]
    Message(String),
}
