//! Terminax core: Sessions, PTY, settings and themes. No UI or Tauri dependency.

pub mod config;
pub mod flow;
pub mod fsutil;
pub mod local;
pub mod session;
pub mod theme;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("pty: {0}")]
    Pty(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid settings: {0}")]
    Config(String),
    #[error("invalid theme: {0}")]
    Theme(String),
}

pub type Result<T> = std::result::Result<T, Error>;
