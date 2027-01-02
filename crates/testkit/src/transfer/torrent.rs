//! Contract suite for `TorrentControl`. `torrent_contract!`: pause, resume, cancel while paused, stats and file
//! selection; `Picker`: selects first and last file; `FakeTorrent`: writes three files, one pause flag for the whole
//! engine.

use std::future::{Future, poll_fn};
use std::io::Write;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{
    Accept, Answer, AskError, Asker, DownloadJob, Downloaded, Downloader, EngineHint, FileEntry, FileKind, FileSet,
    Prompt, PromptFile, Provider, Source, TaskCtx, TaskError, TaskId, TaskOptions, TorrentControl, TorrentStats,
};

use crate::fake::Flaw;
use crate::{Check, Env, rules};

#[macro_export]
macro_rules! torrent_contract {
    ($new:expr, $source:expr) => {
        $crate::__contract!(torrent_contract, transfer::torrent, $new, $source;
            exposes_torrent_control, pause_holds_progress, a_paused_download_still_cancels, stats_answer_while_running,
            select_skips_unwanted_files);
    };
}

fn control(d: &dyn Downloader) -> Result<&dyn TorrentControl, String> {
    d.torrent().ok_or_else(|| format!("{} has no TorrentControl", d.id()))
}

async fn poll_once<F: Future>(call: Pin<&mut F>) -> Poll<F::Output> {
    let mut call = call;
    poll_fn(|cx| Poll::Ready(call.as_mut().poll(cx))).await
}

pub async fn exposes_torrent_control(d: &dyn Downloader, _: &Env, _: &Source) -> Check {
    control(d).map(drop)
}

pub async fn pause_holds_progress(d: &dyn Downloader, env: &Env, source: &Source) -> Check {
    let control = control(d)?;
    let (ctx, job) = (env.ctx(), DownloadJob::owner(source.clone()));
    let mut download = pin!(d.download(&job, &ctx));
    if poll_once(download.as_mut()).await.is_ready() {
        return Err("finished before it could be paused; use a longer source".into());
    }
    control.pause(&ctx).await.map_err(|e| e.to_string())?;
    let finished = || Err::<(), _>("finished while paused".to_owned());
    if tokio::time::timeout(Duration::from_millis(200), download.as_mut()).await.is_ok() {
        return finished();
    }
    let held = ctx.progress.snapshot().done;
    if tokio::time::timeout(Duration::from_millis(300), download.as_mut()).await.is_ok() {
        return finished();
    }
    let now = ctx.progress.snapshot().done;
    if now != held {
        return Err(format!("progress grew from {held} to {now} while paused"));
    }
    control.resume(&ctx).await.map_err(|e| e.to_string())?;
    match tokio::time::timeout(Duration::from_secs(10), download).await {
        Ok(out) => out.map(drop).map_err(|e| e.to_string()),
        Err(_) => Err("did not finish within 10 s of resume".into()),
    }
}

pub async fn a_paused_download_still_cancels(d: &dyn Downloader, env: &Env, source: &Source) -> Check {
    let control = control(d)?;
    let (ctx, job) = (env.ctx(), DownloadJob::owner(source.clone()));
    let mut download = pin!(d.download(&job, &ctx));
    if poll_once(download.as_mut()).await.is_ready() {
        return Err("finished before it could be paused; use a longer source".into());
    }
    control.pause(&ctx).await.map_err(|e| e.to_string())?;
    rules::stops_on_cancel(&ctx, download).await
}

pub async fn stats_answer_while_running(d: &dyn Downloader, env: &Env, source: &Source) -> Check {
    let control = control(d)?;
    let (ctx, job) = (env.ctx(), DownloadJob::owner(source.clone()));
    let mut download = pin!(d.download(&job, &ctx));
    if poll_once(download.as_mut()).await.is_ready() {
        return Err("finished before stats could be asked; use a longer source".into());
    }
    control.stats(&ctx).await.map(drop).map_err(|e| e.to_string())
}

#[derive(Default)]
struct Picker(Mutex<Vec<PromptFile>>);

#[async_trait]
impl Asker for Picker {
    async fn ask(&self, _: TaskId, prompt: Prompt) -> Result<Answer, AskError> {
        let Prompt::SelectFiles(files) = prompt else { return Err(AskError::Timeout) };
        let picked = if files.len() > 1 { vec![0, files.len() - 1] } else { vec![0] };
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = files;
        Ok(Answer::Selected(picked))
    }
}

pub async fn select_skips_unwanted_files(d: &dyn Downloader, env: &Env, source: &Source) -> Check {
    let picker = Arc::new(Picker::default());
    let ctx = env.ctx_asking(Arc::clone(&picker) as Arc<dyn Asker>);
    let opts = TaskOptions { select: true, ..TaskOptions::default() };
    let job = DownloadJob { opts, ..DownloadJob::owner(source.clone()) };
    let done = d.download(&job, &ctx).await.map_err(|e| e.to_string())?;
    let offered = picker.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let picked: Vec<_> = match &offered[..] {
        [] => return Err("never asked SelectFiles".into()),
        [only] => vec![only],
        [first, .., last] => vec![first, last],
    };
    let mut want: Vec<_> = picked.iter().map(|f| f.path.clone()).collect();
    let mut got: Vec<_> = done.files.files.iter().map(|f| f.path.clone()).collect();
    want.sort();
    got.sort();
    if want != got {
        return Err(format!("picked {want:?}, ended with {got:?}"));
    }
    let (size, total) = (picked.iter().map(|f| f.size).sum::<u64>(), ctx.progress.snapshot().total);
    if total != size {
        return Err(format!("the total is {total}, the picked files hold {size}"));
    }
    Ok(())
}

const PIECE: u64 = 1024;
const PIECES: u64 = 3;
const FILES: [&str; 3] = ["a.bin", "b.bin", "c.bin"];

#[derive(Debug, Default)]
pub struct FakeTorrent {
    flaw: Flaw,
    paused: AtomicBool,
    selected: Mutex<Option<Vec<usize>>>,
}

impl Provider for FakeTorrent {
    fn id(&self) -> &str {
        "fake-torrent"
    }
}

#[async_trait]
impl Downloader for FakeTorrent {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let mut wanted: Vec<usize> = (0..FILES.len()).collect();
        if job.opts.select {
            let files = self.files(ctx).await?;
            if let Answer::Selected(picked) = ctx.ask(Prompt::SelectFiles(files)).await? {
                self.select(ctx, &picked).await?;
            }
            if self.flaw != Flaw::IgnoresSelect {
                wanted = self.selected.lock().unwrap_or_else(PoisonError::into_inner).clone().unwrap_or(wanted);
            }
        }
        ctx.progress.set_total(PIECE * PIECES * wanted.len() as u64);
        let mut entries = Vec::new();
        for name in wanted.iter().filter_map(|&i| FILES.get(i)) {
            entries.push(self.write(ctx, name).await?);
        }
        Ok(FileSet::from(entries).into())
    }

    fn torrent(&self) -> Option<&dyn TorrentControl> {
        (self.flaw != Flaw::NoControl).then_some(self)
    }
}

impl FakeTorrent {
    async fn write(&self, ctx: &TaskCtx, name: &str) -> Result<FileEntry, TaskError> {
        let io = |e: std::io::Error| TaskError::failed("task.io", e.to_string());
        let mut file = std::fs::File::create(ctx.folder.join(name)).map_err(io)?;
        for _ in 0..PIECES {
            loop {
                if ctx.cancel.is_cancelled() && self.flaw != Flaw::IgnoresCancel {
                    return Err(TaskError::Cancelled);
                }
                if !self.paused.load(Ordering::Relaxed) || self.flaw == Flaw::IgnoresPause {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            file.write_all(&[0; PIECE as usize]).map_err(io)?;
            ctx.progress.advance(PIECE);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(FileEntry::new(name, PIECE * PIECES, FileKind::Other))
    }
}

#[async_trait]
impl TorrentControl for FakeTorrent {
    async fn stats(&self, ctx: &TaskCtx) -> Result<TorrentStats, TaskError> {
        if self.flaw == Flaw::NoStats {
            return Err(TaskError::failed("torrent.stats", "no stats"));
        }
        let uploaded = ctx.progress.snapshot().done / 2;
        Ok(TorrentStats { seeders: 1, leechers: 0, uploaded, ratio_milli: 500, ..TorrentStats::default() })
    }

    async fn pause(&self, _: &TaskCtx) -> Result<(), TaskError> {
        self.paused.store(true, Ordering::Relaxed);
        Ok(())
    }

    async fn resume(&self, _: &TaskCtx) -> Result<(), TaskError> {
        self.paused.store(false, Ordering::Relaxed);
        Ok(())
    }

    async fn files(&self, _: &TaskCtx) -> Result<Vec<PromptFile>, TaskError> {
        Ok(FILES.iter().map(|name| PromptFile { path: (*name).into(), size: PIECE * PIECES }).collect())
    }

    async fn select(&self, _: &TaskCtx, wanted: &[usize]) -> Result<(), TaskError> {
        *self.selected.lock().unwrap_or_else(PoisonError::into_inner) = Some(wanted.to_vec());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn check_flawed(flaw: Flaw, rule: impl AsyncFnOnce(&dyn Downloader, &Env, &Source) -> Check) -> String {
        let env = Env::start().await.unwrap();
        let source = Source::Magnet("magnet:?xt=urn:btih:fake".into());
        rule(&FakeTorrent { flaw, ..FakeTorrent::default() }, &env, &source).await.unwrap_err()
    }

    #[tokio::test]
    async fn the_suite_catches_each_broken_torrent_engine() {
        assert!(check_flawed(Flaw::NoControl, exposes_torrent_control).await.contains("no TorrentControl"));
        assert!(check_flawed(Flaw::IgnoresPause, pause_holds_progress).await.contains("while paused"));
        assert!(check_flawed(Flaw::IgnoresCancel, a_paused_download_still_cancels).await.contains("2 s"));
        assert!(check_flawed(Flaw::NoStats, stats_answer_while_running).await.contains("no stats"));
        assert!(check_flawed(Flaw::IgnoresSelect, select_skips_unwanted_files).await.contains("picked"));
    }
}
