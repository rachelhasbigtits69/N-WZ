//! The `tg-transfer` provider: Telegram downloads, uploads and streaming. `downloader`, `uploader`, `streamer`: build
//! each part; `budget`: the one memory budget per process for HyperDL chunk buffers. HyperDL and HyperUL share one
//! client load table.

mod download;
mod stream;
mod upload;

use std::sync::{Arc, LazyLock, OnceLock};

use rmlx_telegram::budget::Budget;
use rmlx_telegram::lease::Loads;
use rmlx_telegram::pool::Pool;
use rmlx_tools::Host;
use rmlx_types::{Downloader, Streamer, Uploader};

static LOADS: LazyLock<Loads> = LazyLock::new(Loads::default);

static BUDGET: OnceLock<Arc<Budget>> = OnceLock::new();

pub(crate) fn budget(configured_mib: i64) -> Arc<Budget> {
    BUDGET
        .get_or_init(|| {
            let bytes = Budget::sized(configured_mib, rmlx_tools::cpu::memory_limit());
            Arc::new(Budget::new(bytes))
        })
        .clone()
}

#[must_use]
pub fn downloader(host: &Host, telegram: Option<Arc<Pool>>) -> Arc<dyn Downloader> {
    download::downloader(host, telegram, LOADS.clone())
}

#[must_use]
pub fn uploader(host: &Host, telegram: Option<Arc<Pool>>) -> Arc<dyn Uploader> {
    upload::uploader(host, telegram, LOADS.clone())
}

#[must_use]
pub fn streamer(host: &Host, telegram: Option<Arc<Pool>>) -> Arc<dyn Streamer> {
    stream::streamer(host, telegram, LOADS.clone())
}
