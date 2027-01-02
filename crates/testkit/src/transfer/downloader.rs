//! Contract suite for `Downloader`. `downloader_contract!`: progress, cancel, confinement, dead links and no
//! connection before running; `fixture_source`, `stalled_source`: test inputs; `FakeDownloader`: fetches plain HTTP or
//! writes zeros.

use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, FileSet, Provider, Secret, Source, Start, TaskCtx,
    TaskError,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::fake::{Flaw, accept, cancelled, fail, write_bytes, write_file};
use crate::server::refused_url;
use crate::{Check, Env, rules};

#[macro_export]
macro_rules! downloader_contract {
    ($new:expr) => {
        $crate::__contract!(downloader_url_contract, transfer::downloader, $new, $crate::transfer::downloader::stalled_source;
            stops_within_2s_of_cancel, a_dead_link_is_an_error, a_refused_connection_is_an_error,
            holds_nothing_before_it_runs);
        $crate::__contract!(downloader_contract, transfer::downloader, $new, $crate::transfer::downloader::fixture_source;
            accepts_its_source, progress_never_goes_backwards, writes_only_inside_its_folder,
            an_unwritable_folder_is_an_error);
    };
    ($new:expr, $source:expr) => {
        $crate::__contract!(downloader_contract, transfer::downloader, $new, $source;
            accepts_its_source, progress_never_goes_backwards, stops_within_2s_of_cancel, writes_only_inside_its_folder,
            an_unwritable_folder_is_an_error);
    };
}

#[must_use]
pub fn fixture_source(env: &Env) -> Source {
    Source::Url(Secret::new(env.server.url("/bytes/65536")))
}

#[must_use]
pub fn stalled_source(env: &Env) -> Source {
    Source::Url(Secret::new(env.server.url("/slow/65536")))
}

pub async fn accepts_its_source(d: &dyn Downloader, _: &Env, source: &Source) -> Check {
    let named = EngineHint::Named(d.id().to_owned());
    match (d.accepts(source, &EngineHint::Auto), d.accepts(source, &named)) {
        (Accept::No, Accept::No) => Err(format!("{} refuses the source its suite runs on", d.id())),
        _ => Ok(()),
    }
}

pub async fn progress_never_goes_backwards(d: &dyn Downloader, env: &Env, source: &Source) -> Check {
    let (ctx, job) = (env.ctx(), DownloadJob::owner(source.clone()));
    let done = rules::monotonic(&ctx, d.download(&job, &ctx)).await?.map_err(|e| e.to_string())?;
    rules::ends_complete(&ctx, &done.files)
}

pub async fn stops_within_2s_of_cancel(d: &dyn Downloader, env: &Env, source: &Source) -> Check {
    let (ctx, job) = (env.ctx(), DownloadJob::owner(source.clone()));
    rules::stops_on_cancel(&ctx, d.download(&job, &ctx)).await
}

pub async fn writes_only_inside_its_folder(d: &dyn Downloader, env: &Env, source: &Source) -> Check {
    let (ctx, job) = (env.ctx(), DownloadJob::owner(source.clone()));
    let done = d.download(&job, &ctx).await.map_err(|e| e.to_string())?;
    rules::stays_in_folder(env, done.files.files.iter().map(|f| f.path.as_path()))
}

pub async fn an_unwritable_folder_is_an_error(d: &dyn Downloader, env: &Env, source: &Source) -> Check {
    let (ctx, job) = (env.ctx(), DownloadJob::owner(source.clone()));
    rules::break_folder(env)?;
    rules::fails_cleanly("downloading into an unwritable folder", d.download(&job, &ctx)).await
}

pub async fn a_dead_link_is_an_error(d: &dyn Downloader, env: &Env, _: &Source) -> Check {
    let ctx = env.ctx();
    let dead = DownloadJob::owner(Source::Url(Secret::new(env.server.url("/missing"))));
    rules::fails_cleanly("downloading a dead link", d.download(&dead, &ctx)).await
}

pub async fn a_refused_connection_is_an_error(d: &dyn Downloader, env: &Env, _: &Source) -> Check {
    let ctx = env.ctx();
    let refused = DownloadJob::owner(Source::Url(Secret::new(refused_url().map_err(|e| e.to_string())?)));
    rules::fails_cleanly("downloading from a closed port", d.download(&refused, &ctx)).await
}

pub async fn holds_nothing_before_it_runs(d: &dyn Downloader, env: &Env, source: &Source) -> Check {
    if d.adds_stopped() {
        let ctx = env.ctx();
        let job = DownloadJob { start: Start::default(), ..DownloadJob::owner(source.clone()) };
        if tokio::time::timeout(Duration::from_millis(200), d.download(&job, &ctx)).await.is_ok() {
            return Err("ended before its start opened".into());
        }
        return match ctx.progress.snapshot().done {
            0 => Ok(()),
            n => Err(format!("moved {n} bytes before its start opened")),
        };
    }
    d.accepts(source, &EngineHint::Auto);
    tokio::time::sleep(Duration::from_millis(50)).await;
    match env.server.connections() {
        0 => Ok(()),
        n => Err(format!("opened {n} connections before it was asked to download")),
    }
}

#[derive(Debug, Default)]
pub struct FakeDownloader {
    flaw: Flaw,
}

impl Provider for FakeDownloader {
    fn id(&self) -> &str {
        "fake-downloader"
    }
}

#[async_trait]
impl Downloader for FakeDownloader {
    fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
        if self.flaw == Flaw::ConnectsEarly
            && let Source::Url(url) = source
        {
            let host = url.expose().trim_start_matches("http://").split('/').next().unwrap_or_default();
            drop(std::net::TcpStream::connect(host));
        }
        accept(self.flaw)
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let body = match &job.source {
            Source::Url(url) => match self.cancellable(ctx, get(url.expose())).await? {
                Ok(body) => Some(body),
                Err(error) if self.flaw != Flaw::SwallowsErrors => return Err(fail(self.flaw, error)),
                Err(_) => None,
            },
            _ => None,
        };
        let file = match body {
            Some(body) => write_bytes(ctx, "download.bin", self.flaw, &body).await?,
            None => write_file(ctx, "download.bin", self.flaw).await?,
        };
        Ok(FileSet::from(vec![file]).into())
    }
}

impl FakeDownloader {
    async fn cancellable<T>(&self, ctx: &TaskCtx, work: impl Future<Output = T>) -> Result<T, TaskError> {
        if self.flaw == Flaw::IgnoresCancel {
            return Ok(work.await);
        }
        ctx.cancel.run_until_cancelled(work).await.ok_or_else(|| cancelled(ctx, self.flaw))
    }
}

async fn get(url: &str) -> Result<Vec<u8>, TaskError> {
    let failed = |detail: String| TaskError::failed("download.failed", detail);
    let rest = url.strip_prefix("http://").ok_or_else(|| failed("not an http:// link".into()))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let mut stream = TcpStream::connect(host).await.map_err(|e| failed(e.to_string()))?;
    let request = format!(
        "GET /{path} HTTP/1.1
Host: {host}
Connection: close

"
    );
    stream.write_all(request.as_bytes()).await.map_err(|e| failed(e.to_string()))?;
    let mut response = BufReader::new(stream);
    let mut line = String::new();
    response.read_line(&mut line).await.map_err(|e| failed(e.to_string()))?;
    if line.split(' ').nth(1) != Some("200") {
        return Err(failed(line.trim().to_owned()));
    }
    while !line.trim_end().is_empty() {
        line.clear();
        response.read_line(&mut line).await.map_err(|e| failed(e.to_string()))?;
    }
    let mut body = Vec::new();
    response.read_to_end(&mut body).await.map_err(|e| failed(e.to_string()))?;
    Ok(body)
}

#[cfg(test)]
mod tests;
