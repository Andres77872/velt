//! Provider and session logic shared by the desktop host and headless checks.

pub mod attachments;
pub mod audio;
pub mod commands;
pub mod config;
pub(crate) mod http;
pub mod locale;
pub mod provider;
pub mod search;
pub mod session;
pub mod skills;
pub mod update;
pub(crate) mod util;

use locale::Message;

#[derive(Debug, serde::Serialize, thiserror::Error)]
#[error("{0}")]
#[serde(transparent)]
pub struct Error(pub Message);

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn message(key: &'static str) -> Self {
        Self(Message::new(key))
    }

    pub fn with(self, name: &'static str, value: impl ToString) -> Self {
        Self(self.0.with(name, value))
    }
}
