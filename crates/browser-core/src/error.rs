use std::io;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("proxy verification failed: {0}")]
    ProxyCheck(String),

    #[error("invalid proxy configuration: {0}")]
    InvalidProxy(String),

    #[error("io error: {0}")]
    Io(#[from] io::Error),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("browser binary not found: {0}")]
    BinaryNotFound(String),

    #[error("profile directory error: {0}")]
    ProfileDir(String),

    #[error("windows job object error: {0}")]
    JobObject(String),

    #[error("local proxy forwarder error: {0}")]
    ProxyForwarder(String),

    #[error("database error: {0}")]
    Database(String),

    #[error("profile not found: {0}")]
    NotFound(String),

    #[error("profile is already running: {0}")]
    AlreadyRunning(String),

    #[error("invalid request: {0}")]
    BadRequest(String),
}

pub type CoreResult<T> = Result<T, CoreError>;
