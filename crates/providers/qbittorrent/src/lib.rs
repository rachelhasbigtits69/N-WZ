//! The `qbittorrent` download provider for magnets and torrents (`/qbmirror`, `/qbleech`). `with_ui`: builds it
//! with its web UI and search; `Qbit`: the provider, chosen only when named.

mod api;
mod control;
mod daemon;
mod download;
mod live_options;
#[cfg(test)]
mod real;
mod rename;
mod search;
mod seed;
#[cfg(test)]
mod testing;
mod watch;
mod webui;

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{
    Accept, DaemonOptions, DaemonUi, DownloadJob, Downloaded, Downloader, EngineHint, OptionValue, Provider, Search,
    Source, TaskCtx, TaskError, TorrentControl,
};

use crate::control::Tasks;
use crate::daemon::Daemon;

#[must_use]
pub fn with_ui(host: &Host) -> (Arc<dyn Downloader>, Arc<dyn DaemonUi>, Arc<dyn Search>) {
    let allow_private_urls = host.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    let qbit = Arc::new(Qbit {
        daemon: Daemon::supervised(host),
        tasks: Tasks::default(),
        plugins: tokio::sync::Mutex::default(),
        allow_private_urls,
    });
    let (ui, search) = (Arc::clone(&qbit), Arc::clone(&qbit));
    (qbit, ui, search)
}

#[derive(Debug)]
pub(crate) struct Qbit {
    daemon: Daemon,
    tasks: Tasks,
    plugins: tokio::sync::Mutex<Vec<String>>,
    allow_private_urls: bool,
}

impl Qbit {
    #[cfg(test)]
    fn fixed(port: u16, period: std::time::Duration, settings: Arc<dyn rmlx_types::Settings>) -> Self {
        let daemon = Daemon::fixed(port, rmlx_types::Secret::new(testing::PASSWORD), period, settings);
        Self { daemon, tasks: Tasks::default(), plugins: tokio::sync::Mutex::default(), allow_private_urls: true }
    }
}

pub(crate) fn failed(error: impl std::fmt::Display) -> TaskError {
    let error = error.to_string();
    TaskError::with_args("dl_qbit.failed", &[("error", &error)], error.clone())
}

impl Provider for Qbit {
    fn id(&self) -> &str {
        "qbittorrent"
    }

    fn requires(&self) -> &[&str] {
        &["qbittorrent-nox"]
    }
}

#[async_trait]
impl Downloader for Qbit {
    fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
        match source {
            Source::Url(_) | Source::Magnet(_) | Source::TorrentFile(_) => Accept::Yes(0),
            _ => Accept::No,
        }
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        download::download(self, job, ctx).await
    }

    fn torrent(&self) -> Option<&dyn TorrentControl> {
        Some(self)
    }

    fn daemon_options(&self) -> Option<&dyn DaemonOptions> {
        Some(self)
    }

    fn adds_stopped(&self) -> bool {
        true
    }
}
