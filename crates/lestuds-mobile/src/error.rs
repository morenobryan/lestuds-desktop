//! The one error type; every variant ends up as `Response::Error { message }`.

use lestuds_desktop::DesktopError;
use lestuds_store::config::ConfigError;
use lestuds_store::StoreError;
use thiserror::Error;

/// A failure while opening the core or serving one request.
#[derive(Debug, Error)]
pub enum MobileError {
    /// The shared service layer refused the action.
    #[error(transparent)]
    Desktop(#[from] DesktopError),
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The configuration could not be read or written.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// The data directory could not be prepared or a file could not be read or written.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The request was well formed JSON but names something that cannot exist.
    #[error("{0}")]
    Invalid(String),
    /// A sync request failed.
    #[error("{0}")]
    Sync(String),
}

impl MobileError {
    /// An [`MobileError::Invalid`] from any text.
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }
}
