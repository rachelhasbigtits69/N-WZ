//! The `aria2` download provider for links, magnets and torrents through an aria2c daemon. `downloader`: constructor;
//! `Aria2`: routed by engine setting, never wins priority races; `failed`: aria2's message as the error.

mod control;
mod daemon;
mod download;
mod follow;
mod live_options;
#[cfg(test)]
mod real;
mod rpc;
mod seed;
#[cfg(test)]
mod testing;

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{
    Accept, DaemonOptions, DownloadJob, Downloaded, Downloader, EngineHint, OptionValue, Provider, Source, TaskCtx,
    TaskError, TorrentControl,
};

use crate::control::Tasks;
use crate::daemon::Daemon;

#[must_use]
pub fn downloader(host: &Host) -> Arc<dyn Downloader> {
    let allow_private_urls = host.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    Arc::new(Aria2 { daemon: Daemon::supervised(host), tasks: Tasks::default(), allow_private_urls })
}

#[derive(Debug)]
pub(crate) struct Aria2 {
    daemon: Daemon,
    tasks: Tasks,
    allow_private_urls: bool,
}

impl Aria2 {
    #[cfg(test)]
    fn fixed(port: u16, secret: rmlx_types::Secret, period: std::time::Duration) -> Self {
        Self { daemon: Daemon::fixed(port, secret, period), tasks: Tasks::default(), allow_private_urls: true }
    }
}

pub(crate) fn failed(error: impl std::fmt::Display) -> TaskError {
    let error = error.to_string();
    TaskError::with_args("dl_aria2.failed", &[("error", &error)], error.clone())
}

impl Provider for Aria2 {
    fn id(&self) -> &str {
        "aria2"
    }

    fn requires(&self) -> &[&str] {
        &["aria2c"]
    }
}

#[async_trait]
impl Downloader for Aria2 {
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
