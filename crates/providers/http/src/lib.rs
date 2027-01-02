//! The `http` download provider, the built-in direct engine for http(s) links. `downloader`, `search`: constructors;
//! `Http`: `retries`, `fetch`, `download`, which deletes the partial file on cancel or failure; `measure`: speed.

mod auth;
mod fetch;
mod name;
mod ranges;
mod search;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::future::try_join_all;
use rmlx_net::header::{ACCEPT_RANGES, CONTENT_DISPOSITION};
use rmlx_net::{Client, Url};
use rmlx_tools::Host;
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, FileEntry, FileKind, FileSet, OptionValue, Progress,
    Provider, Search, Source, TaskCtx, TaskError,
};

use crate::fetch::{Fetch, disk};
use crate::ranges::{Segment, split};

const ENGINE: &str = "RMLX-HTTP";
const MIN_SPLIT: u64 = 10 << 20;

#[must_use]
pub fn downloader(host: &Host) -> Arc<dyn Downloader> {
    let allow_private = host.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    Arc::new(Http::new(allow_private))
}

#[must_use]
pub fn search(host: &Host) -> Arc<dyn Search> {
    search::search(host)
}

#[derive(Debug, Clone)]
pub struct Http {
    allow_private_urls: bool,
    tries: u32,
    retry_wait: Duration,
    min_split: u64,
}

impl Http {
    #[must_use]
    pub fn new(allow_private_urls: bool) -> Self {
        Self { allow_private_urls, tries: 20, retry_wait: Duration::from_secs(5), min_split: MIN_SPLIT }
    }

    #[must_use]
    pub fn retries(self, tries: u32, retry_wait: Duration) -> Self {
        Self { tries: tries.max(1), retry_wait, ..self }
    }

    async fn fetch(&self, job: &DownloadJob, ctx: &TaskCtx, partial: &OnceLock<PathBuf>) -> Result<FileSet, TaskError> {
        let Source::Url(link) = &job.source else {
            return Err(TaskError::failed("dl_http.bad_link", "not a link"));
        };
        let mut url = Url::parse(link.expose()).map_err(|e| TaskError::failed("dl_http.bad_link", e.to_string()))?;
        let headers = auth::headers(job, &mut url, ctx).await?;
        let client = Client::guarded(job.role, self.allow_private_urls)
            .map_err(|e| TaskError::failed("core.unavailable", e.to_string()))?;
        let fetch = Fetch { client, url, headers, tries: self.tries, retry_wait: self.retry_wait };

        let first = fetch.get(None).await?;
        let total = first.content_length();
        let ranged = total.is_some()
            && first.headers().get_all(ACCEPT_RANGES).iter().any(|v| v.to_str().is_ok_and(|v| v.contains("bytes")));
        let name = name::pick(job.opts.name.as_deref(), first.headers().get(CONTENT_DISPOSITION), first.url());
        ctx.progress.update_detail(|d| {
            d.name.clone_from(&name);
            d.engine = ENGINE.into();
        });
        if let Some(total) = total {
            ctx.progress.set_total(total);
        }

        let path = ctx.folder.join(&name);
        let file = tokio::fs::File::create(&path).await.map_err(|e| disk(&e))?;
        let _ = partial.set(path.clone());
        let parts = match total {
            Some(total) if ranged => split(total, self.min_split),
            _ => Vec::new(),
        };
        if parts.len() > 1
            && let Some(total) = total
        {
            file.set_len(total).await.map_err(|e| disk(&e))?;
        }
        drop(file);

        let segment = |start, end| Segment { fetch: &fetch, path: &path, progress: &ctx.progress, start, end, ranged };
        let size = if parts.len() > 1 {
            let mut first = Some(first);
            let runs = parts.iter().map(|&(start, end)| segment(start, Some(end)).run(first.take()));
            try_join_all(runs).await?.iter().sum()
        } else {
            segment(0, total).run(Some(first)).await?
        };
        ctx.progress.set_total(size);
        Ok(FileSet::from(vec![FileEntry::new(name, size, FileKind::Other)]))
    }
}

impl Provider for Http {
    fn id(&self) -> &str {
        "http"
    }
}

#[async_trait]
impl Downloader for Http {
    fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
        match source {
            Source::Url(link) if Url::parse(link.expose()).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) => {
                Accept::Yes(1)
            }
            _ => Accept::No,
        }
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let partial = OnceLock::new();
        let work = async {
            tokio::select! {
                out = self.fetch(job, ctx, &partial) => out,
                never = measure(&ctx.progress) => match never {},
            }
        };
        let out = ctx.cancel.run_until_cancelled(work).await.unwrap_or(Err(TaskError::Cancelled));
        ctx.progress.set_speed(0);
        if out.is_err()
            && let Some(path) = partial.get()
        {
            let _ = tokio::fs::remove_file(path).await;
        }
        Ok(out?.into())
    }
}

async fn measure(progress: &Progress) -> std::convert::Infallible {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.tick().await;
    let mut last = progress.snapshot().done;
    loop {
        tick.tick().await;
        let done = progress.snapshot().done;
        progress.set_speed(done.saturating_sub(last));
        last = done;
    }
}
