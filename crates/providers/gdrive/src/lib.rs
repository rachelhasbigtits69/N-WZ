//! The `gdrive` provider's constructors: `cloner`, `downloader`, `remote`, `uploader`; `reads_token_pickle`: fuzzing
//! hook.

mod api;
mod auth;
mod clone;
mod download;
mod remote;
mod upload;

use std::sync::Arc;

use rmlx_tools::Host;
use rmlx_types::{Cloner, Downloader, Remote, Uploader};

pub use crate::clone::DriveClone;
pub use crate::download::GDrive;
pub use crate::remote::DriveRemote;
pub use crate::upload::DriveUpload;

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

#[doc(hidden)]
#[must_use]
pub fn reads_token_pickle(bytes: &[u8]) -> bool {
    rmlx_net::google::pickle::read(bytes, "token.pickle").is_ok()
}
