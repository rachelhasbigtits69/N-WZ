//! Drive downloads by link or id, counting first so size limits apply before any byte. `downloader`, `GDrive`: the
//! provider; `run`, `attempt`: count and fetch; `retry_with_token`: one fallback from service accounts; `measure`:
//! speed.

pub(crate) mod count;
mod fetch;
pub(crate) mod walk;

use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_net::Client;
use rmlx_tools::Host;
use rmlx_types::names::{excluded_extensions, has_extension};
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, FileSet, OptionValue, Progress, Provider, Source, TaskCtx,
    TaskError,
};

use crate::api::{API, Drive, DriveError};
use crate::auth::{self, Auth, Route};

const ENGINE: &str = "Google-API v3";

pub(crate) fn downloader(host: &Host) -> Arc<dyn Downloader> {
    let allow_private = host.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    Arc::new(GDrive::new(allow_private))
}

#[derive(Debug, Clone)]
pub struct GDrive {
    allow_private_urls: bool,
    api: String,
}

impl GDrive {
    #[must_use]
    pub fn new(allow_private_urls: bool) -> Self {
        Self { allow_private_urls, api: API.to_owned() }
    }

    #[must_use]
    pub fn api(self, origin: &str) -> Self {
        Self { api: origin.to_owned(), ..self }
    }

    async fn run(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let bad_link = || TaskError::failed("dl_gdrive.bad_link", "no Drive id in the link");
        let Source::GDriveId(link) = &job.source else { return Err(bad_link()) };
        let (mut route, rest) = auth::route(link);
        let id = auth::file_id(rest).ok_or_else(bad_link)?;
        let http = Client::guarded(job.role, self.allow_private_urls)
            .map_err(|e| TaskError::failed("core.unavailable", e.to_string()))?;
        let mut root = None;
        loop {
            let auth = Auth::load(route, ctx, job.authority, job.owner).await?;
            let mut drive = Drive::new(http.clone(), &self.api, auth);
            let error = match attempt(&mut drive, &id, job, ctx, &mut root).await {
                Ok(files) => return Ok(files),
                Err(Fail::Task(error)) => return Err(error),
                Err(Fail::Count(error) | Fail::Fetch(error)) if retry_with_token(&error, &drive, job) => error,
                Err(Fail::Count(error)) => return Err(count::failure(&error)),
                Err(Fail::Fetch(error)) => return Err(fetch::failure(&error)),
            };
            tracing::error!(%error, "File not found. Trying with token.pickle...");
            route = Route::Token;
            if let Some(root) = root.take() {
                let path = ctx.folder.join(root);
                let _ = tokio::fs::remove_dir_all(&path).await;
                let _ = tokio::fs::remove_file(&path).await;
            }
        }
    }
}

fn retry_with_token(error: &DriveError, drive: &Drive, job: &DownloadJob) -> bool {
    error.not_found() && drive.auth.uses_accounts() && job.authority.owner_cloud
}

pub(crate) enum Fail {
    Count(DriveError),
    Fetch(DriveError),
    Task(TaskError),
}

async fn attempt(
    drive: &mut Drive,
    id: &str,
    job: &DownloadJob,
    ctx: &TaskCtx,
    root: &mut Option<PathBuf>,
) -> Result<FileSet, Fail> {
    let (name, tree) = count::count(drive, id, job.opts.name.as_deref()).await.map_err(Fail::Count)?;
    let folder = !tree.folders.is_empty();
    let total = u32::try_from(tree.files.len()).unwrap_or(u32::MAX);
    ctx.progress.set_total(tree.size());
    ctx.progress.update_detail(|d| {
        d.name.clone_from(&name);
        d.engine = ENGINE.into();
        d.count = (0, total);
    });
    tracing::info!(%name, "Download from GDrive");
    let disk = |e: std::io::Error| {
        let text = e.to_string();
        Fail::Task(TaskError::with_args("dl_gdrive.write", &[("error", &text)], text.clone()))
    };
    for walk::Folder { dir, .. } in &tree.folders {
        let _ = root.get_or_insert_with(|| dir.clone());
        tokio::fs::create_dir_all(ctx.folder.join(dir)).await.map_err(disk)?;
    }
    let excluded = excluded_extensions(ctx.settings.as_ref());
    let mut files = Vec::new();
    for (done, item) in tree.files.iter().enumerate() {
        if folder {
            if ctx.folder.join(&item.dir).join(fetch::name(&item.name, false)).is_file()
                || has_extension(&item.name, &excluded)
            {
                continue;
            }
            drive.auth.reset_rotation();
        } else {
            let _ = root.get_or_insert_with(|| PathBuf::from(fetch::name(&item.name, false)));
        }
        ctx.progress.update_detail(|d| d.sub_name.clone_from(&item.name));
        files.push(fetch::file(drive, item, ctx).await?);
        ctx.progress.update_detail(|d| d.count.0 = u32::try_from(done + 1).unwrap_or(u32::MAX));
    }
    let files = FileSet::from(files);
    ctx.progress.set_total(files.total_size());
    Ok(files)
}

impl Provider for GDrive {
    fn id(&self) -> &str {
        "gdrive"
    }
}

#[async_trait]
impl Downloader for GDrive {
    fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
        match source {
            Source::GDriveId(_) => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let work = async {
            tokio::select! {
                out = self.run(job, ctx) => out,
                never = measure(&ctx.progress) => match never {},
            }
        };
        let out = ctx.cancel.run_until_cancelled(work).await.unwrap_or(Err(TaskError::Cancelled));
        ctx.progress.set_speed(0);
        Ok(out?.into())
    }
}

async fn measure(progress: &Progress) -> Infallible {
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
