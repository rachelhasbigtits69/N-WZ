//! The thumbnailer: thumbnails, screenshots and the leech thumbnail chooser, cancellable with the task. `thumbnail`,
//! `screenshots`, `leech_thumb`: the calls; `run`: one time-limited ffmpeg run; `made`: enforces image limits; `arg`:
//! absolute paths so names never read as options; `steps`: the `-ss` step.

mod choose;
mod cover;
mod fetch;
mod frame;
mod grid;
mod limit;
mod screenshots;
mod tmdb;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use rmlx_net::Client;
use rmlx_tools::Host;
use rmlx_types::{
    FileEntry, LeechMedia, Prober, Provider, Role, Step, TaskCtx, TaskError, ThumbKind, ThumbRequest, Thumbnailer,
};

use crate::ffmpeg::{Ffmpeg, Job};

const LIMIT: Duration = Duration::from_secs(60);
const FOLDER: &str = ".thumbs";

pub(crate) fn thumbnailer(host: &Host, prober: Arc<dyn Prober>) -> Arc<dyn Thumbnailer> {
    let http = Client::guarded(Role::User, false).inspect_err(|e| tracing::warn!(%e, "no client for thumbnails")).ok();
    Arc::new(Thumbs { ffmpeg: Ffmpeg::new(host), prober, http })
}

pub(crate) fn steps(prober: &Arc<dyn Prober>, thumbnailer: &Arc<dyn Thumbnailer>) -> Vec<Arc<dyn Step>> {
    vec![Arc::new(screenshots::Screenshots { prober: Arc::clone(prober), thumbnailer: Arc::clone(thumbnailer) })]
}

pub(crate) struct Thumbs {
    ffmpeg: Ffmpeg,
    prober: Arc<dyn Prober>,
    http: Option<Client>,
}

impl Provider for Thumbs {
    fn id(&self) -> &str {
        "media"
    }

    fn requires(&self) -> &[&str] {
        &["ffmpeg", "ffprobe"]
    }
}

#[async_trait]
impl Thumbnailer for Thumbs {
    async fn thumbnail(&self, file: &Path, kind: ThumbKind, ctx: &TaskCtx) -> Result<PathBuf, TaskError> {
        let file = ctx.folder.join(file);
        let made = cancellable(ctx, async {
            match kind {
                ThumbKind::MidFrame => frame::mid_frame(self, &file, None, ctx).await,
                ThumbKind::Cover => cover::cover(self, &file, ctx).await,
                ThumbKind::Grid { cols, rows } => grid::grid(self, &file, cols, rows, ctx).await,
                ThumbKind::Image => fetch::convert(self, &file, self.fresh(ctx, "jpg").await?, ctx).await,
            }
        });
        Ok(relative(ctx, made.await?))
    }

    async fn screenshots(&self, file: &Path, count: u32, ctx: &TaskCtx) -> Result<Vec<PathBuf>, TaskError> {
        let shots = cancellable(ctx, async {
            let version = self.ffmpeg.version(&std::path::absolute(&ctx.folder).map_err(|e| failed(&e))?).await;
            ctx.progress.update_detail(|d| d.engine = version);
            screenshots::beside(self, &ctx.folder.join(file), count, ctx).await
        });
        Ok(shots.await?.into_iter().map(|shot| relative(ctx, shot)).collect())
    }

    async fn leech_thumb(
        &self,
        file: &FileEntry,
        request: &ThumbRequest,
        ctx: &TaskCtx,
    ) -> Result<LeechMedia, TaskError> {
        cancellable(ctx, Box::pin(choose::leech_thumb(self, file, request, ctx))).await
    }
}

async fn cancellable<T>(ctx: &TaskCtx, work: impl Future<Output = Result<T, TaskError>>) -> Result<T, TaskError> {
    ctx.cancel.run_until_cancelled(work).await.unwrap_or(Err(TaskError::Cancelled))
}

impl Thumbs {
    async fn fresh(&self, ctx: &TaskCtx, ext: &str) -> Result<PathBuf, TaskError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = ctx.folder.join(FOLDER);
        tokio::fs::create_dir_all(&dir).await.map_err(|e| failed(&e))?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_nanos());
        Ok(dir.join(format!("{stamp}-{}.{ext}", NEXT.fetch_add(1, Ordering::Relaxed))))
    }

    async fn run(&self, args: Vec<OsString>, ctx: &TaskCtx) -> Result<(), TaskError> {
        let dir = std::path::absolute(&ctx.folder).map_err(|e| failed(&e))?;
        self.ffmpeg.run(Job { args, dir, timeout: Some(LIMIT), meter: None }, ctx).await
    }

    async fn made(&self, out: PathBuf) -> Result<PathBuf, TaskError> {
        if !tokio::fs::try_exists(&out).await.unwrap_or(false) {
            return Err(TaskError::failed("media.ffmpeg_failed", format!("ffmpeg wrote no {}", out.display())));
        }
        if let Err(e) = limit::check(self.prober.as_ref(), &out).await {
            _ = tokio::fs::remove_file(&out).await;
            return Err(e);
        }
        Ok(out)
    }
}

fn arg(path: &Path) -> Result<OsString, TaskError> {
    std::path::absolute(path).map(PathBuf::into_os_string).map_err(|e| failed(&e))
}

fn relative(ctx: &TaskCtx, path: PathBuf) -> PathBuf {
    path.strip_prefix(&ctx.folder).map(Path::to_path_buf).unwrap_or(path)
}

fn failed(e: &dyn std::fmt::Display) -> TaskError {
    TaskError::failed("media.thumbnail_failed", e.to_string())
}
