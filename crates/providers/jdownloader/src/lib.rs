//! The `jdownloader` download provider, serving `/jdmirror` and `/jdleech` through JDownloader's local API.
//! `downloader`: builds it.

mod download;

use std::sync::Arc;

use rmlx_tools::Host;
use rmlx_types::Downloader;

#[must_use]
pub fn downloader(host: &Host) -> Arc<dyn Downloader> {
    download::downloader(host)
}
