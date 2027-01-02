//! The `rclone` uploader: moves, or copies while seeding, the task's file or folder to a remote and links it.
//! `preflight`: requires the config at submit; `send`; `item`: the top entry, never a link or the task folder itself;
//! `mime`: sniffs the type.

pub(crate) mod command;
pub(crate) mod link;

use std::collections::BTreeSet;
use std::fmt;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::{Host, files};
use rmlx_types::{
    Accept, Content, Destination, FileScope, Link, LinkKind, Provider, Settings, StoredFile, StoredLookup, TaskCtx,
    TaskError, UploadJob, Uploaded, Uploader,
};

use crate::config::Config;
use crate::service_accounts::{self, Accounts};
use crate::{flags, progress};

const ENGINE: &str = "RClone";
const HEAD: u64 = 8192;

pub(crate) fn uploader(host: &Host) -> Arc<dyn Uploader> {
    let program = host.tools.find("rclone").unwrap_or_else(|| "rclone".into());
    Arc::new(RcloneUpload::new(program, Arc::clone(&host.settings)))
}

pub struct RcloneUpload {
    program: PathBuf,
    bot: Arc<dyn Settings>,
}

impl fmt::Debug for RcloneUpload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RcloneUpload").field("program", &self.program).finish_non_exhaustive()
    }
}

impl RcloneUpload {
    #[must_use]
    pub fn new(program: PathBuf, bot: Arc<dyn Settings>) -> Self {
        Self { program, bot }
    }
}

impl Provider for RcloneUpload {
    fn id(&self) -> &str {
        "rclone"
    }

    fn requires(&self) -> &[&str] {
        &["rclone"]
    }
}

#[async_trait]
impl Uploader for RcloneUpload {
    fn accepts(&self, dest: &Destination) -> Accept {
        match dest {
            Destination::Rclone { .. } => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn preflight(&self, job: &UploadJob, stored: &dyn StoredLookup) -> Result<(), TaskError> {
        let place = command::place(&job.dest, job.role, &*self.bot, &*self.bot)?;
        let (scope, path) = if place.target.own {
            (FileScope::Own, format!("rclone/{}.conf", job.owner.0))
        } else {
            (FileScope::Bot, "rclone.conf".to_owned())
        };
        if stored.exists(StoredFile::RcloneConf, scope).await? {
            Ok(())
        } else {
            Err(TaskError::with_args("dl_rclone.no_config", &[("path", &path)], "not stored"))
        }
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let out = self.send(job, ctx).await;
        ctx.progress.set_speed(0);
        out
    }
}

struct Item {
    source: String,
    name: String,
    content: Content,
    files: u32,
    folders: u32,
}

impl RcloneUpload {
    async fn send(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let place = command::place(&job.dest, job.role, &*ctx.settings, &*self.bot)?;
        let item = item(job, ctx)?;
        ctx.progress.update_detail(|d| d.engine = ENGINE.into());
        let total = job.files.total_size();
        ctx.progress.set_total(total);
        let config = Config::load(ctx, &place.target, place.owner_cloud, job.owner, job.role).await?;
        let (remote, root) = (place.target.remote.as_str(), place.target.path.trim_matches('/'));
        let joined = if root.is_empty() { item.name.clone() } else { format!("{root}/{}", item.name) };
        let folder = item.content == Content::Folder;
        let dir = if folder { joined.as_str() } else { root };

        let flags = flags::chosen(job.opts.rclone_flags.as_deref(), &*ctx.settings);
        let drive = config.get(remote, "type") == Some("drive");
        let method = if job.keep_files { "copy" } else { "move" };
        let mut accounts = Accounts::prepare(ctx, &config, &place.target).await?;
        let conf = accounts.as_ref().map_or_else(|| config.path.clone(), |a| a.config.clone());
        let ran = service_accounts::rotate(accounts.as_mut(), remote, |name| {
            let dest = format!("{name}:{dir}");
            let args = command::args(&*ctx.settings, method, &conf, &item.source, &dest, &flags, drive);
            let conf = conf.clone();
            async move { progress::transfer(&self.program, ctx, &conf, args).await }
        })
        .await?;
        drop(accounts);
        if !ran.ok {
            let error: String = ran.stderr.chars().take(4000).collect();
            tracing::error!(%error, "rclone upload failed");
            return Err(TaskError::with_args("ul_rclone.failed", &[("error", &error)], error.clone()));
        }
        ctx.progress.set_done(total);

        let uploaded = link::Uploaded { remote, path: &joined, name: &item.name, folder };
        let url = link::link(&self.program, ctx, &config, &uploaded).await?;
        let path = format!("{remote}:{joined}");
        tracing::info!(%path, "Upload Done");
        let name = if job.name.is_empty() { item.name.clone() } else { job.name.clone() };
        let links: Vec<Link> = url
            .map(|url| Link { name, url, kind: LinkKind::Cloud, size: Some(total) })
            .into_iter()
            .chain(crate::serve::link(&*self.bot, place.target.own, remote, &joined, folder))
            .collect();
        Ok(Uploaded {
            links: links.into_iter().collect(),
            content: Some(item.content),
            file_count: item.files,
            folder_count: item.folders,
            path: Some(path),
            ..Uploaded::default()
        })
    }
}

fn item(job: &UploadJob, ctx: &TaskCtx) -> Result<Item, TaskError> {
    let base = &job.files.base;
    let under = |path: &Path| path.strip_prefix(base).unwrap_or(path).to_owned();
    let normal = |path: &Path| -> Vec<String> {
        let parts = under(path);
        let names = parts.components().filter_map(|c| match c {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        });
        names.collect()
    };
    let no_files = || TaskError::failed("ul_rclone.no_files", "nothing to upload");
    let top = job.files.files.first().and_then(|f| normal(&f.path).into_iter().next()).ok_or_else(no_files)?;
    let relative = base.join(&top);
    let local = ctx.folder.join(&relative);
    let source = format!("./{}", relative.to_string_lossy().replace('\\', "/"));
    let failed = |e: std::io::Error| {
        let error = format!("{}: {e}", relative.display());
        TaskError::with_args("ul_rclone.failed", &[("error", &error)], error.clone())
    };
    if std::fs::symlink_metadata(&local).map_err(failed)?.is_dir() {
        let mut folders = BTreeSet::new();
        for file in &job.files.files {
            let parts = normal(&file.path);
            for depth in 2..parts.len() {
                folders.insert(parts[..depth].to_vec());
            }
        }
        let name = if job.name.is_empty() { top } else { files::name(&job.name) };
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let (files, folders) = (count(job.files.files.len()), count(folders.len()));
        return Ok(Item { source, name, content: Content::Folder, files, folders });
    }
    let mut head = Vec::new();
    files::beneath(&ctx.folder, &relative).and_then(|f| f.take(HEAD).read_to_end(&mut head)).map_err(failed)?;
    Ok(Item { source, name: top, content: Content::Mime(mime(&head)), files: 1, folders: 0 })
}

fn mime(head: &[u8]) -> String {
    if let Some(kind) = infer::get(head) {
        return kind.mime_type().to_owned();
    }
    let text = std::str::from_utf8(head).map_or_else(|e| e.error_len().is_none(), |_| true);
    if text { "text/plain" } else { "application/octet-stream" }.to_owned()
}
