//! The `rclone` downloader for `remote:path` into the task folder. `download`, `fetch`: stat then copy; `collect`: the
//! files left, without the stored config copies.

mod copy;
mod list;

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::{Host, files};
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, FileEntry, FileKind, FileSet, Provider, Source, TaskCtx,
    TaskError,
};

use crate::config::{Config, Target};

const ID: &str = "rclone";
const ENGINE: &str = "RClone";
const STORED: &str = ".stored";

pub(crate) fn downloader(host: &Host) -> Arc<dyn Downloader> {
    Arc::new(Rclone::new(host.tools.find("rclone").unwrap_or_else(|| "rclone".into())))
}

#[derive(Debug, Clone)]
pub struct Rclone {
    program: PathBuf,
}

impl Rclone {
    #[must_use]
    pub fn new(program: PathBuf) -> Self {
        Self { program }
    }
}

impl Provider for Rclone {
    fn id(&self) -> &str {
        ID
    }

    fn requires(&self) -> &[&str] {
        &["rclone"]
    }
}

#[async_trait]
impl Downloader for Rclone {
    fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
        match source {
            Source::RclonePath(_) => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let out = self.fetch(job, ctx).await;
        ctx.progress.set_speed(0);
        Ok(out?.into())
    }
}

impl Rclone {
    async fn fetch(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let link = match &job.source {
            Source::RclonePath(link) => link.as_str(),
            _ => "",
        };
        let target = Target::parse(link)
            .ok_or_else(|| TaskError::with_args("dl_rclone.bad_path", &[("path", link)], "no remote:path"))?;
        ctx.progress.update_detail(|d| d.engine = format!("{ENGINE} v{}", rmlx_tools::versions::get("rclone")));
        let config = Config::load(ctx, &target, job.authority.owner_cloud, job.owner, job.role).await?;
        let path = target.path.trim_matches('/');
        let source = format!("{}:{path}", target.remote);
        let found = list::stat(&self.program, ctx, &config, &source).await?;

        let last = path.rsplit('/').next().filter(|last| !last.is_empty());
        let name = match (found.is_dir, job.opts.name.as_deref().filter(|n| !n.is_empty())) {
            (true, Some(name)) => name,
            (_, _) => last.unwrap_or(&target.remote),
        };
        let name = files::name(name);
        ctx.progress.update_detail(|d| d.name.clone_from(&name));
        ctx.progress.set_total(found.size);
        let dest = if found.is_dir { ctx.folder.join(&name) } else { ctx.folder.clone() };

        copy::copy(&self.program, job, ctx, &config, &target, path, &dest).await?;
        drop(config);
        let files = collect(&ctx.folder).map_err(|e| crate::progress::failed(&e.to_string()))?;
        let total = files.total_size().max(ctx.progress.snapshot().done);
        ctx.progress.set_total(total);
        ctx.progress.set_done(total);
        Ok(files)
    }
}

fn collect(folder: &Path) -> std::io::Result<FileSet> {
    let mut entries = Vec::new();
    for path in files::walk(folder)? {
        let Ok(relative) = path.strip_prefix(folder) else { continue };
        if matches!(relative.components().next(), Some(Component::Normal(n)) if n == STORED) {
            continue;
        }
        entries.push(FileEntry::new(relative, std::fs::metadata(&path)?.len(), FileKind::Other));
    }
    Ok(FileSet::from(entries))
}
