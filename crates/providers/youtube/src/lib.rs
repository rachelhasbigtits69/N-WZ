//! The `youtube` upload provider behind `-yt`; `uploader` builds it.

mod upload;

use std::sync::Arc;

use rmlx_tools::Host;
use rmlx_types::Uploader;

pub use crate::upload::YoutubeUpload;

#[must_use]
pub fn uploader(host: &Host) -> Arc<dyn Uploader> {
    upload::uploader(host)
}
