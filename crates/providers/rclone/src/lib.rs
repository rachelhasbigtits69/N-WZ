//! The `rclone` provider. `cloner`, `downloader`, `remote`, `uploader`: build each service.

mod clone;
mod config;
mod download;
mod flags;
mod progress;
mod remote;
pub mod serve;
mod service_accounts;
mod upload;

use std::sync::Arc;

use rmlx_tools::Host;
use rmlx_types::{Cloner, Downloader, Remote, Uploader};

pub use crate::clone::RcloneClone;
pub use crate::download::Rclone;
pub use crate::upload::RcloneUpload;

#[must_use]
pub fn cloner(host: &Host) -> Arc<dyn Cloner> {
    clone::cloner(host)
}

#[must_use]
pub fn downloader(host: &Host) -> Arc<dyn Downloader> {
    download::downloader(host)
}

#[must_use]
pub fn remote(host: &Host) -> Arc<dyn Remote> {
    remote::remote(host)
}

#[must_use]
pub fn uploader(host: &Host) -> Arc<dyn Uploader> {
    upload::uploader(host)
}
