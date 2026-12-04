use thiserror::Error;

#[derive(Debug, Error)]
pub enum BardError {
    #[error("not authenticated: run `bard-cli auth login` to import cookies from your browser")]
    NotAuthenticated,

    #[error("session expired or invalid cookies: run `bard-cli auth login` to refresh your session")]
    SessionExpired,

    #[error("browser cookie import failed: {0}")]
    BrowserImport(String),

    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("upload failed: {0}")]
    Upload(String),

    #[error("model not found: {0}")]
    ModelNotFound(String),

    #[error("gem not found: {0}")]
    GemNotFound(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("config error: {0}")]
    Config(String),
}

pub type Result<T> = std::result::Result<T, BardError>;
