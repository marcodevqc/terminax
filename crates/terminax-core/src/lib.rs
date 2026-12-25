//! Terminax core: Sessions, PTY, settings and themes. No UI or Tauri dependency.

pub mod config;
pub mod desktop;
pub mod edit;
pub mod flow;
pub mod fsutil;
pub mod ftp;
pub mod highlight;
pub mod import;
pub mod keys;
pub mod local;
pub mod net;
pub mod profile;
pub mod rdp;
pub mod remote;
pub mod serial;
pub mod session;
pub mod sessionlog;
pub mod sftp;
pub mod snippet;
pub mod ssh;
pub mod stats;
pub mod telnet;
pub mod theme;
pub mod transfer;
pub mod vault;
pub mod vnc;
pub mod workspace;
pub mod x11;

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
    #[error("key: {0}")]
    Key(String),
    #[error("invalid Profile: {0}")]
    Profile(String),
    #[error("wrong password, or the Vault file is damaged")]
    WrongPassword,
    #[error("the Vault file is damaged: {0}")]
    VaultDamaged(String),
    #[error("this Vault was saved by a newer Terminax (format {0}); update the app to open it")]
    VaultNewer(u16),
}

pub type Result<T> = std::result::Result<T, Error>;
