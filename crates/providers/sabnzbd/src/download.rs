//! The SABnzbd downloader for `/nzbmirror` and `/nzbleech`. `Sab`: the provider, chosen only when named, with daemon
//! options, and without `unrar` on Windows, where SABnzbd only runs its own; `with_ui`: builds it with its web UI.

mod api;
mod cleanup;
mod daemon;
mod fetch;
mod ini;
mod job;
mod live_options;
#[cfg(test)]
mod real;
#[cfg(test)]
mod testing;
mod watch;
mod webui;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{
    Accept, DaemonOptions, DaemonUi, DownloadJob, Downloaded, Downloader, EngineHint, OptionValue, Provider, Source,
    TaskCtx, TaskError,
};

use crate::download::daemon::Daemon;

const STEP: Duration = Duration::from_millis(250);

pub(crate) struct Sab {
    daemon: Daemon,
    allow_private_urls: bool,
    delay: Duration,
    applied: Mutex<Vec<String>>,
}

pub(crate) fn with_ui(host: &Host) -> (Arc<dyn Downloader>, Arc<dyn DaemonUi>) {
    let allow_private_urls = host.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    let sab =
        Arc::new(Sab { daemon: Daemon::supervised(host), allow_private_urls, delay: STEP, applied: Mutex::default() });
    let ui = Arc::clone(&sab);
    (sab, ui)
}

impl Provider for Sab {
    fn id(&self) -> &str {
        "sabnzbd"
    }

    fn requires(&self) -> &[&str] {
        if cfg!(windows) { &["sabnzbd"] } else { &["sabnzbd", "unrar"] }
    }
}

#[async_trait]
impl Downloader for Sab {
    fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
        match source {
            Source::Url(_) | Source::NzbFile(_) => Accept::Yes(0),
            _ => Accept::No,
        }
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        job::download(self, job, ctx).await
    }

    fn adds_stopped(&self) -> bool {
        true
    }

    fn daemon_options(&self) -> Option<&dyn DaemonOptions> {
        Some(self)
    }
}
