//! The `mega` provider for MEGA links and `-up mega`, over `mega-rs`; without the SDK built in every MEGA task fails.
//! `account`, `cloner`, `downloader`, `uploader`: build each service; `downloader` also notes the SDK's version, which
//! only an open session could tell, so `/stats` has it before the first MEGA task.

mod account;
mod clone;
mod download;
mod session;
mod upload;

use std::sync::Arc;

use rmlx_tools::Host;
use rmlx_types::{Account, Cloner, Downloader, Uploader};

pub const BUILT: bool = mega_rs::BUILT;
const SDK: &str = "10.24.0";

#[must_use]
pub fn account(host: &Host) -> Arc<dyn Account> {
    account::account(host)
}

#[must_use]
pub fn cloner(host: &Host) -> Arc<dyn Cloner> {
    clone::cloner(host)
}

#[must_use]
pub fn downloader(host: &Host) -> Arc<dyn Downloader> {
    if BUILT {
        rmlx_tools::versions::note(rmlx_tools::versions::MEGA, SDK);
    }
    download::downloader(host)
}

#[must_use]
pub fn uploader(host: &Host) -> Arc<dyn Uploader> {
    upload::uploader(host)
}
