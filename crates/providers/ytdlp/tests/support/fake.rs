//! Test helper putting the provider on the fake `yt-dlp`: `ytdlp` builds it, and `OnFake` presets a format so the
//! quality menu never asks.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_provider_ytdlp::YtDlp;
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, OptionValue, Provider, Settings, Source, TaskCtx,
    TaskError,
};

struct NoSettings;

impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

fn ytdlp() -> YtDlp {
    YtDlp::new(PathBuf::from(env!("CARGO_BIN_EXE_fake-yt-dlp")), None, Arc::new(NoSettings))
}

#[derive(Debug)]
pub struct OnFake;

impl Provider for OnFake {
    fn id(&self) -> &str {
        "ytdlp"
    }
}

#[async_trait]
impl Downloader for OnFake {
    fn accepts(&self, source: &Source, hint: &EngineHint) -> Accept {
        ytdlp().accepts(source, hint)
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let mut job = job.clone();
        job.opts.ytdlp_options = Some("{'format': 'best'}".into());
        ytdlp().download(&job, ctx).await
    }
}
