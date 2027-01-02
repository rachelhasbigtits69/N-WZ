//! Self-update seam. `Updater`: `check` for a newer signed release and `install` it; `Check`, `UpdateError`: outcomes
//! with i18n keys.

use async_trait::async_trait;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    UpToDate,
    Available(String),
    Off(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum UpdateError {
    #[error("updating is off: {0}")]
    Off(&'static str),
    #[error("the release couldn't be downloaded")]
    Fetch,
    #[error("the release's signature doesn't check")]
    Signature,
    #[error("the release isn't newer than the running one")]
    Older,
    #[error("the release has no build for this system")]
    NoAsset,
    #[error("the download doesn't match its signed checksum")]
    Checksum,
    #[error("the release archive is malformed")]
    Archive,
    #[error("the new version didn't start, so the old one is back")]
    Swap,
}

impl UpdateError {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Off(key) => key,
            Self::Fetch => "update.fetch_failed",
            Self::Signature => "update.bad_signature",
            Self::Older => "update.older",
            Self::NoAsset => "update.no_asset",
            Self::Checksum => "update.bad_checksum",
            Self::Archive => "update.bad_archive",
            Self::Swap => "update.swap_failed",
        }
    }
}

#[async_trait]
pub trait Updater: Send + Sync {
    async fn check(&self) -> Result<Check, UpdateError>;
    async fn install(&self, version: &str) -> Result<(), UpdateError>;
}
