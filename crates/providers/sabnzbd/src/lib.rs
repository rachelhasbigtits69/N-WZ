//! The `sabnzbd` download provider. `with_ui`: builds it with its web UI.

mod download;

use std::sync::Arc;

use rmlx_tools::Host;
use rmlx_types::{DaemonUi, Downloader};

#[must_use]
pub fn with_ui(host: &Host) -> (Arc<dyn Downloader>, Arc<dyn DaemonUi>) {
    download::with_ui(host)
}
