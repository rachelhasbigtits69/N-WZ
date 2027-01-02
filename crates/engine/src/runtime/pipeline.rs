//! The pipeline runner, local executor and advisor hook. `Host`: the core's side of a running task (slots, states,
//! gates, the owner's Telegram id); `Pipeline`: runs wanted steps in `StepId` order; `guarded`: turns cancel and panic
//! into task errors; `LocalExecutor`: `download`, `fetch` (what a page leads to is checked against the switches again),
//! `copy` for `/clone`, `stream` for torrents larger than the disk, kept after each round so a restart takes only the
//! rest, `part`: one round's upload, whose files may all be unfit unless every round's are, `stages`: merge, safety
//! check, seeding, steps, rename, upload. The merge step stays unguarded so a cancel can't leave files half-moved.

use std::any::Any;
use std::fmt;
use std::panic::AssertUnwindSafe;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::FutureExt;
use futures_util::future::{Either, select};
use rmlx_types::{
    Advisor, CHANGED, CORRUPTED, CloneJob, Cloner, Destination, DirectFile, DownloadJob, Downloaded, Downloader,
    EngineHint, Executor, FileSet, HAND_OVER, More, NO_FILES, Resolver, Role, Room, SeedLimits, Sent, Source, Start,
    State, Step, StepId, TaskCtx, TaskError, TaskId, TaskOptions, TaskSpec, TaskView, TorrentStats, UploadJob,
    Uploaded, Uploader,
};
use tracing::{Instrument, Span, info, info_span, warn};

use crate::access::borrowed;
use crate::access::gates::switches;
use crate::registry::{Registry, RegistryError};
use crate::runtime::hosts;
use crate::runtime::resolve::{self, Fetch, Releases, direct};

mod duplicate;
mod names;
mod safe;
mod seed;

use seed::{Seeding, seed_copy};

#[derive(Debug)]
pub struct NoAdvisor;

impl Advisor for NoAdvisor {}

pub(crate) fn span(task: TaskId, provider: &str, step: impl fmt::Display) -> Span {
    info_span!("task", task = %task, provider = %provider, step = %step)
}

#[async_trait]
pub trait Host: Send + Sync {
    fn ctx(&self, id: TaskId) -> Option<TaskCtx>;
    fn role(&self, id: TaskId) -> Role;
    fn telegram(&self, _id: TaskId) -> Option<i64> {
        None
    }
    fn dest(&self, _id: TaskId) -> Option<Destination> {
        None
    }
    async fn enter(&self, id: TaskId, state: State);
    async fn upload_slot(&self, id: TaskId) -> Result<(), TaskError>;
    async fn download_slot(&self, id: TaskId) -> Result<(), TaskError>;
    fn resolved(&self, _id: TaskId, _source: &Source) {}
    async fn downloaded(&self, id: TaskId, files: &FileSet) -> Result<(), TaskError>;
    async fn merged(&self, _ctx: &TaskCtx, _spec: &TaskSpec, files: FileSet) -> Result<FileSet, TaskError> {
        Ok(files)
    }
    fn room(self: Arc<Self>, _id: TaskId, _copies: bool) -> Option<Arc<dyn Room>> {
        None
    }
    async fn next_round(&self, _id: TaskId) -> Result<(), TaskError> {
        Ok(())
    }
    fn sent(&self, _id: TaskId) -> Option<Sent> {
        None
    }
    async fn keep(&self, _id: TaskId, _sent: Option<Sent>) {}
    async fn uploaded(&self, id: TaskId, sent: &Sent);
    async fn seeding_stopped(&self, id: TaskId, stats: TorrentStats);
}

pub struct Pipeline {
    steps: Vec<Arc<dyn Step>>,
    advisor: Arc<dyn Advisor>,
}

impl fmt::Debug for Pipeline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<_> = self.steps.iter().map(|s| s.id()).collect();
        f.debug_struct("Pipeline").field("steps", &ids).finish_non_exhaustive()
    }
}

impl Pipeline {
    #[must_use]
    pub fn new(mut steps: Vec<Arc<dyn Step>>, advisor: Arc<dyn Advisor>) -> Self {
        steps.sort_by_key(|s| s.id());
        Self { steps, advisor }
    }

    fn wants_any(&self, view: TaskView<'_>) -> bool {
        self.steps.iter().any(|s| s.wanted(view))
    }

    fn copies(&self, view: TaskView<'_>) -> bool {
        use StepId::{Convert, FfmpegCustom, Metadata, SampleVideo};
        let copying = |s: &&Arc<dyn Step>| matches!(s.id(), FfmpegCustom | Metadata | Convert | SampleVideo);
        self.steps.iter().filter(copying).any(|s| s.wanted(view))
    }

    pub async fn run(
        &self,
        spec: &TaskSpec,
        ctx: &TaskCtx,
        mut files: FileSet,
        host: &dyn Host,
    ) -> Result<FileSet, TaskError> {
        let view = TaskView { spec, settings: &*ctx.settings };
        for step in &self.steps {
            if !step.wanted(view) {
                continue;
            }
            if ctx.cancel.is_cancelled() {
                return Err(TaskError::Cancelled);
            }
            let run = async {
                host.enter(ctx.id, State::Processing(step.id())).await;
                ctx.progress.restart(&format!("{:?}", step.id()));
                guarded(ctx, step.run(view, ctx, files)).await
            };
            let span = span(ctx.id, step.provider(), format_args!("{:?}", step.id()));
            files = run.instrument(span).await?;
            safe::regular(ctx, &files).await?;
            if let Some(name) = files.title() {
                ctx.progress.update_detail(|d| d.name = name);
            }
            self.advisor.after_step(view, step.id(), &files).await;
        }
        Ok(files)
    }
}

async fn guarded<T>(ctx: &TaskCtx, work: impl Future<Output = Result<T, TaskError>> + Send) -> Result<T, TaskError> {
    if ctx.cancel.is_cancelled() {
        return Err(TaskError::Cancelled);
    }
    match ctx.cancel.run_until_cancelled(AssertUnwindSafe(work).catch_unwind()).await {
        None => Err(TaskError::Cancelled),
        Some(Err(panic)) => Err(TaskError::failed("pipeline.panicked", message(&*panic))),
        Some(Ok(result)) => result,
    }
}

fn message(panic: &(dyn Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

pub struct LocalExecutor {
    pub pipeline: Pipeline,
    pub resolvers: Arc<Registry<dyn Resolver>>,
    pub downloaders: Arc<Registry<dyn Downloader>>,
    pub uploaders: Arc<Registry<dyn Uploader>>,
    pub cloners: Arc<Registry<dyn Cloner>>,
    pub host: Arc<dyn Host>,
}

impl fmt::Debug for LocalExecutor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalExecutor").field("pipeline", &self.pipeline).finish_non_exhaustive()
    }
}

async fn empty(ctx: &TaskCtx) -> Result<(), TaskError> {
    let failed = |e: std::io::Error| TaskError::failed("core.unavailable", format!("{}: {e}", ctx.folder.display()));
    match tokio::fs::remove_dir_all(&ctx.folder).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(failed(e)),
        _ => tokio::fs::create_dir_all(&ctx.folder).await.map_err(failed),
    }
}

fn restart_upload(ctx: &TaskCtx, streamed: bool) {
    let before = ctx.progress.snapshot().detail;
    ctx.progress.restart("Uploading");
    if streamed {
        ctx.progress.update_detail(|d| (d.sub_name, d.count) = (before.sub_name, before.count));
    }
}

async fn part(
    uploader: &dyn Uploader,
    job: &UploadJob,
    ctx: &TaskCtx,
    unfit: &mut Option<TaskError>,
) -> Result<Uploaded, TaskError> {
    match guarded(ctx, uploader.upload(job, ctx)).await {
        Err(error) if matches!(&error, TaskError::Failed { key, .. } if [NO_FILES, CORRUPTED].contains(&&**key)) => {
            warn!(task = %ctx.id, %error, "no file of this round could be sent; going on with the next");
            *unfit = Some(error);
            let files = u32::try_from(job.files.files.len()).unwrap_or(u32::MAX);
            Ok(Uploaded { file_count: files, corrupted: files, ..Uploaded::default() })
        }
        uploaded => uploaded,
    }
}

fn refused(error: RegistryError) -> TaskError {
    TaskError::failed(error.key(), error.to_string())
}

impl LocalExecutor {
    async fn download(
        &self,
        downloader: &dyn Downloader,
        spec: &TaskSpec,
        files: &[DirectFile],
        role: Role,
        ctx: &TaskCtx,
        granted: &AtomicBool,
    ) -> Result<Downloaded, TaskError> {
        let view = TaskView { spec, settings: &*ctx.settings };
        let room = switches::Task::from(spec)
            .fits_any_disk()
            .then(|| Arc::clone(&self.host).room(ctx.id, self.pipeline.copies(view)))
            .flatten();
        let left = self.host.sent(ctx.id).map(|sent| sent.left);
        if left.is_some() && downloader.id() != "torrent" {
            return Err(TaskError::failed(CHANGED, "the link no longer leads to a torrent"));
        }
        let job = DownloadJob {
            start: Start::default(),
            room,
            left,
            ..DownloadJob::new(spec, role, borrowed::authority(spec, role, self.host.telegram(ctx.id), &*ctx.settings))
        };
        let slot = async {
            if !granted.load(Relaxed) {
                self.host.download_slot(ctx.id).await?;
                granted.store(true, Relaxed);
            }
            self.host.enter(ctx.id, State::Downloading).await;
            job.start.release();
            Ok(())
        };
        if !files.is_empty() {
            slot.await?;
            guarded(ctx, direct::download(downloader, &job, files, ctx)).await
        } else if downloader.adds_stopped() {
            match select(pin!(slot), pin!(guarded(ctx, downloader.download(&job, ctx)))).await {
                Either::Left((slot, downloaded)) => {
                    let downloaded = downloaded.await;
                    slot.and(downloaded)
                }
                Either::Right((Err(error), _)) => Err(error),
                Either::Right((downloaded, slot)) => slot.await.and(downloaded),
            }
        } else {
            slot.await?;
            guarded(ctx, downloader.download(&job, ctx)).await
        }
    }

    async fn fetch(
        &self,
        spec: &TaskSpec,
        role: Role,
        ctx: &TaskCtx,
        granted: &AtomicBool,
    ) -> Result<(Downloaded, Arc<dyn Downloader>), TaskError> {
        let mut releases = Releases::default();
        let fetched =
            async {
                let plugin = self.downloaders.plugin(spec);
                let fetch = if plugin.is_some() {
                    Fetch { spec: spec.clone(), files: Vec::new() }
                } else {
                    let resolving = resolve::resolve(&self.resolvers, spec, role, ctx, &mut releases);
                    guarded(ctx, resolving.instrument(span(ctx.id, "core", "resolve"))).await?
                };
                if let Source::Magnet(_) | Source::TorrentFile(_) | Source::NzbFile(_) = fetch.spec.source {
                    switches::check(&(&fetch.spec).into(), &*ctx.settings)?;
                    self.host.resolved(ctx.id, &fetch.spec.source);
                }
                let downloader = match plugin {
                    Some(plugin) => plugin,
                    None => self.downloaders.built_in(&fetch.spec, &*ctx.settings).map_err(refused)?,
                };
                let download = self
                    .download(&*downloader, &fetch.spec, &fetch.files, role, ctx, granted)
                    .instrument(span(ctx.id, downloader.id(), "download"));
                let downloaded = {
                    let mut download = pin!(download);
                    let duplicate = duplicate::found(&self.uploaders, spec, role, ctx);
                    match select(download.as_mut(), pin!(duplicate)).await {
                        Either::Right((None, _)) => download.await?,
                        Either::Right((Some(found), _)) => {
                            ctx.cancel.cancel();
                            return Err(found);
                        }
                        Either::Left((downloaded, _)) => {
                            let downloaded = downloaded?;
                            let named = Some(ctx.progress.snapshot().detail.name).filter(|n| !n.is_empty());
                            let name = named.or_else(|| downloaded.files.name()).unwrap_or_default();
                            if let Some(found) = duplicate::check(&self.uploaders, spec, role, ctx, name).await {
                                return Err(found);
                            }
                            downloaded
                        }
                    }
                };
                safe::regular(ctx, &downloaded.files).await?;
                self.host.downloaded(ctx.id, &downloaded.files).await?;
                Ok((downloaded, downloader))
            }
            .await;
        if fetched.is_err() || spec.engine == EngineHint::Named(resolve::SEEDR.into()) {
            releases.release().await;
        }
        fetched
    }

    async fn copy(&self, spec: &TaskSpec, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let role = self.host.role(ctx.id);
        let cloner = self.cloners.pick(None, |c| c.accepts(&spec.source, &spec.dest)).map_err(refused)?;
        self.host.download_slot(ctx.id).await?;
        self.host.enter(ctx.id, State::Downloading).await;
        let job =
            CloneJob::new(spec, role, borrowed::authority(spec, role, self.host.telegram(ctx.id), &*ctx.settings));
        let uploaded = guarded(ctx, cloner.copy(&job, ctx)).instrument(span(ctx.id, cloner.id(), "clone")).await?;
        self.host.downloaded(ctx.id, &FileSet::default()).await?;
        let name =
            Some(ctx.progress.snapshot().detail.name).filter(|n| !n.is_empty()).or_else(|| spec.opts.name.clone());
        let sent = Sent::new(name.unwrap_or_default(), 0, uploaded);
        self.host.uploaded(ctx.id, &sent).await;
        Ok(sent.uploaded)
    }

    async fn fetch_whole_or_streamed(
        &self,
        spec: &TaskSpec,
        role: Role,
        ctx: &TaskCtx,
    ) -> Result<(Downloaded, Arc<dyn Downloader>), TaskError> {
        let granted = AtomicBool::new(false);
        let most = match spec.opts.stream.filter(|_| switches::Task::from(spec).fits_any_disk()) {
            Some(most) => most,
            None if self.host.sent(ctx.id).is_some() => u32::MAX,
            None => match self.fetch(spec, role, ctx, &granted).await {
                Err(TaskError::Failed { key, .. })
                    if key == HAND_OVER && self.downloaders.enabled().any(|d| d.id() == "torrent") =>
                {
                    info!(task = %ctx.id, "the torrent doesn't fit: streaming it with the built-in engine");
                    empty(ctx).await?;
                    ctx.progress.restart("");
                    u32::MAX
                }
                fetched => return fetched,
            },
        };
        let source = match &spec.source {
            Source::Url(link) if spec.engine != EngineHint::Auto || link.expose().ends_with(".torrent") => {
                Source::TorrentFile(guarded(ctx, resolve::torrent_file(link.expose(), role, ctx)).await?)
            }
            source => source.clone(),
        };
        let opts = TaskOptions { stream: Some(most), ..spec.opts.clone() };
        let streamed = TaskSpec { source, engine: EngineHint::Auto, opts, ..spec.clone() };
        match self.fetch(&streamed, role, ctx, &granted).await {
            Err(TaskError::Failed { key, detail, .. }) if key == CHANGED => {
                info!(task = %ctx.id, detail, "starting again from the first file");
                self.host.keep(ctx.id, None).await;
                self.fetch(&streamed, role, ctx, &granted).await
            }
            fetched => fetched,
        }
    }

    async fn stream(
        &self,
        mut more: Box<dyn More>,
        job: &UploadJob,
        (sent, unfit): (&mut Sent, &mut Option<TaskError>),
        uploader: &dyn Uploader,
        view: TaskView<'_>,
        ctx: &TaskCtx,
    ) -> Result<(), TaskError> {
        loop {
            sent.left = more.left();
            self.host.keep(ctx.id, Some(sent.clone())).await;
            empty(ctx).await?;
            self.host.enter(ctx.id, State::QueuedDownload).await;
            self.host.next_round(ctx.id).await?;
            self.host.enter(ctx.id, State::Downloading).await;
            ctx.progress.restart("");
            let round = guarded(ctx, more.next(ctx)).await?;
            safe::regular(ctx, &round.files).await?;
            self.host.downloaded(ctx.id, &round.files).await?;
            let next = round.more;
            let files = self.pipeline.run(view.spec, ctx, round.files, &*self.host).await?;
            let files = names::rename(&*self.pipeline.advisor, view, ctx, files).await;
            self.host.enter(ctx.id, State::QueuedUpload).await;
            self.host.upload_slot(ctx.id).await?;
            self.host.enter(ctx.id, State::Uploading).await;
            restart_upload(ctx, true);
            let round = UploadJob { files, ..job.clone() };
            sent.add(round.files.total_size(), part(uploader, &round, ctx, unfit).await?);
            match next {
                Some(next) => more = next,
                None => return Ok(()),
            }
        }
    }

    async fn stages(&self, spec: &TaskSpec, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        if spec.engine == EngineHint::Clone {
            return self.copy(spec, ctx).await;
        }
        let role = self.host.role(ctx.id);
        let (Downloaded { files, seed, mut more }, downloader) =
            Box::pin(self.fetch_whole_or_streamed(spec, role, ctx)).await?;
        let mut files = self.host.merged(ctx, spec, files).await?;
        safe::regular(ctx, &files).await?;
        let seeding = seed.zip(spec.opts.seed).map(|(seeder, seed)| {
            let limits = SeedLimits { ratio: seed.ratio, time: seed.minutes.map(|m| Duration::from_secs(m * 60)) };
            let (ctx, span) = (ctx.clone(), span(ctx.id, downloader.id(), "seed"));
            Seeding(tokio::spawn(async move { seeder.seed(limits, &ctx).await }.instrument(span)))
        });
        let view = TaskView { spec, settings: &*ctx.settings };
        if seeding.is_some() && self.pipeline.wants_any(view) {
            self.host.enter(ctx.id, State::Processing(StepId::SeedCopy)).await;
            files = guarded(ctx, seed_copy(ctx, files)).await?;
        }
        let mut files = self.pipeline.run(spec, ctx, files, &*self.host).await?;
        if seeding.is_none() || self.pipeline.wants_any(view) {
            files = names::rename(&*self.pipeline.advisor, view, ctx, files).await;
        }
        let name = files.title().or_else(|| spec.opts.name.clone());
        let name = name.unwrap_or_else(|| ctx.progress.snapshot().detail.name);
        let moved;
        let spec = match self.host.dest(ctx.id) {
            Some(dest) if dest != spec.dest => {
                moved = TaskSpec { dest, ..spec.clone() };
                &moved
            }
            _ => spec,
        };
        let mut job = UploadJob::new(spec, role, files, name, seeding.is_some());
        let uploader = match &spec.dest {
            Destination::Hosts(names) => Either::Left(names.as_slice()),
            _ => Either::Right(self.uploaders.uploader(spec).map_err(refused)?),
        };
        let upload = async {
            self.host.enter(ctx.id, State::QueuedUpload).await;
            self.host.upload_slot(ctx.id).await?;
            self.host.enter(ctx.id, State::Uploading).await;
            restart_upload(ctx, more.is_some());
            let (before, mut unfit) = (self.host.sent(ctx.id), None);
            let uploaded = match &uploader {
                Either::Left(names) => guarded(ctx, hosts::upload(&self.uploaders, &job, names, ctx)).await?,
                Either::Right(uploader) if more.is_some() || before.is_some() => {
                    part(&**uploader, &job, ctx, &mut unfit).await?
                }
                Either::Right(uploader) => guarded(ctx, uploader.upload(&job, ctx)).await?,
            };
            let (name, size) = (job.name.clone(), job.files.total_size());
            let mut sent = match before {
                Some(mut before) => {
                    before.add(size, uploaded);
                    before
                }
                None => Sent::new(name, size, uploaded),
            };
            if let (Some(more), Either::Right(uploader)) = (more.take(), &uploader) {
                job.files = FileSet::default();
                Box::pin(self.stream(more, &job, (&mut sent, &mut unfit), &**uploader, view, ctx)).await?;
            }
            if let Some(error) = unfit.filter(|_| sent.uploaded.file_count <= sent.uploaded.corrupted) {
                return Err(error);
            }
            self.host.uploaded(ctx.id, &sent).await;
            Ok::<_, TaskError>(sent.uploaded)
        };
        let provider = match &uploader {
            Either::Left(_) => "uphoster",
            Either::Right(uploader) => uploader.id(),
        };
        let uploaded = upload.instrument(span(ctx.id, provider, "upload")).await?;
        if let Some(seeding) = seeding {
            self.host.enter(ctx.id, State::Seeding).await;
            seeding.wait().await;
            let stats = match downloader.torrent() {
                Some(control) => control.stats(ctx).await.unwrap_or_default(),
                None => TorrentStats::default(),
            };
            self.host.seeding_stopped(ctx.id, stats).await;
        }
        Ok(uploaded)
    }
}

#[async_trait]
impl Executor for LocalExecutor {
    async fn execute(&self, id: TaskId, spec: TaskSpec) -> Result<Uploaded, TaskError> {
        let ctx = self.host.ctx(id).ok_or_else(|| TaskError::failed("pipeline.unknown_task", id.to_string()))?;
        let result = self.stages(&spec, &ctx).await;
        if let Err(error) = &result
            && *error != TaskError::Cancelled
        {
            self.pipeline.advisor.on_failure(TaskView { spec: &spec, settings: &*ctx.settings }, error).await;
        }
        result
    }
}

#[cfg(test)]
mod tests;
