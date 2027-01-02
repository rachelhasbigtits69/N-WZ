//! `-up mega` uploader, only ever to the user's own MEGA account. `preflight`: requires their own credentials;
//! `upload`; `item`: the task's top file or folder; `file`, `folder`, `parent`, `send`: upload with retries and export
//! a link; `Keys`: the user's own settings.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use mega_rs::{Error, MegaApi};
use rmlx_tools::{Host, files};
use rmlx_types::{
    Accept, Content, Destination, Link, LinkKind, Provider, StoredLookup, TaskCtx, TaskError, UploadJob, Uploaded,
    Uploader,
};

use crate::session::{self, Session, account, end, follow, wait, wait_as};

pub(crate) fn uploader(_host: &Host) -> Arc<dyn Uploader> {
    Arc::new(Mega)
}

#[derive(Debug)]
struct Mega;

impl Provider for Mega {
    fn id(&self) -> &str {
        "mega"
    }
}

#[async_trait]
impl Uploader for Mega {
    fn accepts(&self, dest: &Destination) -> Accept {
        if matches!(dest, Destination::Mega) { Accept::Yes(1) } else { Accept::No }
    }

    async fn preflight(&self, _: &UploadJob, stored: &dyn StoredLookup) -> Result<(), TaskError> {
        account(|key| stored.own_value(key)).map(drop).ok_or_else(no_account)
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let (email, password) = account(|key| ctx.settings.own_value(key)).ok_or_else(no_account)?;
        let item = item(job, ctx).await?;
        let total = job.files.total_size();
        ctx.progress.set_total(total);
        let session = Session::open(&ctx.folder, "upload").await?;
        crate::download::engine(&session, ctx)?;
        let sent = async {
            let api = session.api()?;
            wait_as(ctx, "tg_mega.login_failed", api.login(&email, password.expose())).await?;
            wait_as(ctx, "tg_mega.fetch_failed", api.fetch_nodes()).await?;
            let root = api.root().map_err(|e| TaskError::failed("tg_mega.no_account_root", e.to_string()))?;
            if item.folder {
                folder(api, root.handle, &item, ctx).await
            } else {
                file(api, root.handle, &item, ctx).await
            }
        }
        .await;
        end(session, true).await;
        ctx.progress.set_speed(0);
        let (url, content, file_count, folder_count) = sent?;
        ctx.progress.set_done(total);
        let link = |url| Link { name: item.name.clone(), url, kind: LinkKind::Mega, size: Some(total) };
        let links = url.map(link).into_iter().collect();
        Ok(Uploaded { links, content: Some(content), file_count, folder_count, ..Uploaded::default() })
    }
}

pub(crate) fn no_account() -> TaskError {
    TaskError::failed("tg_mega.no_account", "the user has no MEGA account of their own")
}

struct Item {
    path: PathBuf,
    name: String,
    folder: bool,
}

async fn item(job: &UploadJob, ctx: &TaskCtx) -> Result<Item, TaskError> {
    let base = &job.files.base;
    let top =
        job.files.files.first().and_then(|f| match f.path.strip_prefix(base).unwrap_or(&f.path).components().next() {
            Some(Component::Normal(top)) => Some(top.to_string_lossy().into_owned()),
            _ => None,
        });
    let top = top.ok_or_else(|| TaskError::failed("tg_mega.empty_folder", "nothing to upload"))?;
    let path = ctx.folder.join(base).join(&top);
    let folder = tokio::fs::symlink_metadata(&path).await.map_err(|e| session::internal(&e))?.is_dir();
    let name = if folder && !job.name.is_empty() { files::name(&job.name) } else { top };
    Ok(Item { path, name, folder })
}

type Sent = (Option<String>, Content, u32, u32);

async fn file(api: &MegaApi, root: u64, item: &Item, ctx: &TaskCtx) -> Result<Sent, TaskError> {
    let handle = send(api, &item.path, root, ctx, 0).await.map_err(|e| upload_failed(&e, &item.name))?;
    let export = tokio::time::timeout(Duration::from_secs(60), api.export(handle));
    let url = match ctx.cancel.run_until_cancelled(export).await.ok_or(TaskError::Cancelled)? {
        Ok(Ok(url)) => Some(url),
        Ok(Err(e)) => {
            tracing::error!(error = %e, "MegaUpload: export failed");
            None
        }
        Err(_) => {
            tracing::warn!("MegaUpload: export timed out after 60s");
            None
        }
    };
    let path = item.path.clone();
    let mime = tokio::task::spawn_blocking(move || infer::get_from_path(path).ok().flatten().map(|k| k.mime_type()))
        .await
        .ok()
        .flatten()
        .unwrap_or("application/octet-stream");
    Ok((url, Content::Mime(mime.to_owned()), 1, 0))
}

async fn folder(api: &MegaApi, root: u64, item: &Item, ctx: &TaskCtx) -> Result<Sent, TaskError> {
    let local = item.path.clone();
    let mut paths = tokio::task::spawn_blocking(move || files::walk(&local))
        .await
        .map_err(|e| session::internal(&e))?
        .map_err(|e| session::internal(&e))?;
    paths.sort();
    if paths.is_empty() {
        return Err(TaskError::failed("tg_mega.empty_folder", "no files in the folder"));
    }
    let top = wait(ctx, api.create_folder(root, &item.name)).await.map_err(|e| match e {
        TaskError::Cancelled => e,
        _ => TaskError::failed("tg_mega.no_folder", e.to_string()),
    })?;
    let mut made = HashMap::from([(PathBuf::new(), top)]);
    let mut done = 0;
    for path in &paths {
        let relative = path.strip_prefix(&item.path).map_err(|e| session::internal(&e))?;
        let parent = parent(api, &mut made, relative.parent().unwrap_or(Path::new("")), ctx).await?;
        let name = relative.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        send(api, path, parent, ctx, done).await.map_err(|e| upload_failed(&e, &name))?;
        done += std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    let url = match wait(ctx, api.export(top)).await {
        Ok(url) => Some(url),
        Err(TaskError::Cancelled) => return Err(TaskError::Cancelled),
        Err(e) => {
            tracing::error!(error = %e, "MegaUpload: folder export failed");
            None
        }
    };
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    Ok((url, Content::Folder, count(paths.len()), count(made.len() - 1)))
}

async fn parent(api: &MegaApi, made: &mut HashMap<PathBuf, u64>, dir: &Path, ctx: &TaskCtx) -> Result<u64, TaskError> {
    let (mut at, mut handle) = (PathBuf::new(), made.get(Path::new("")).copied().unwrap_or_default());
    for part in dir.components() {
        at.push(part);
        handle = match made.get(&at) {
            Some(handle) => *handle,
            None => {
                let new = wait(ctx, api.create_folder(handle, &part.as_os_str().to_string_lossy())).await?;
                made.insert(at.clone(), new);
                new
            }
        };
    }
    Ok(handle)
}

async fn send(api: &MegaApi, path: &Path, parent: u64, ctx: &TaskCtx, offset: u64) -> Result<u64, Error> {
    let report = |seen: mega_rs::Progress| {
        ctx.progress.set_done(offset + seen.transferred);
        ctx.progress.set_speed(seen.speed);
    };
    let mut last = Error::Cancelled;
    for _ in 0..3 {
        let mut transfer = api.start_upload(path, parent, None)?;
        match follow(&mut transfer, ctx, report).await {
            Err(e @ Error::Api { code: -13, .. }) => last = e,
            out => return out,
        }
    }
    Err(last)
}

fn upload_failed(e: &Error, name: &str) -> TaskError {
    if *e == Error::Cancelled {
        return TaskError::Cancelled;
    }
    tracing::error!(error = %e, "MegaUpload error");
    TaskError::with_args("tg_mega.upload_failed", &[("name", name)], e.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use async_trait::async_trait;
    use rmlx_testkit::Env;
    use rmlx_types::{
        Destination, FileScope, FileSet, OptionValue, Settings, StoredFile, StoredLookup, TaskError, UploadJob,
        Uploader,
    };

    use super::Mega;

    struct Keys(HashMap<&'static str, &'static str>);

    impl Settings for Keys {
        fn get(&self, key: &str) -> Option<OptionValue> {
            Settings::own_value(self, key).or_else(|| key.starts_with("MEGA_").then(|| OptionValue::Str("bot".into())))
        }

        fn own_value(&self, key: &str) -> Option<OptionValue> {
            self.0.get(key).map(|v| OptionValue::Str((*v).into()))
        }
    }

    #[async_trait]
    impl StoredLookup for Keys {
        async fn exists(&self, _: StoredFile, _: FileScope) -> Result<bool, TaskError> {
            Ok(false)
        }

        fn own_value(&self, key: &str) -> Option<OptionValue> {
            Settings::own_value(self, key)
        }
    }

    #[tokio::test]
    async fn an_upload_never_uses_the_bots_mega_account() {
        let env = Env::start().await.unwrap();
        let job = UploadJob::owner(FileSet::from(vec![env.file("a.bin", 4).unwrap()]), Destination::Mega);
        let refused = |out: Result<(), TaskError>| matches!(out, Err(TaskError::Failed { key, .. }) if key == "tg_mega.no_account");

        let only_email = Keys(HashMap::from([("MEGA_EMAIL", "me@example.com")]));
        assert!(refused(Mega.preflight(&job, &only_email).await));
        let mut ctx = env.ctx();
        ctx.settings = Arc::new(only_email);
        assert!(refused(Mega.upload(&job, &ctx).await.map(drop)), "never the bot's password");

        let own = Keys(HashMap::from([("MEGA_EMAIL", "me@example.com"), ("MEGA_PASSWORD", "mine")]));
        assert_eq!(Mega.preflight(&job, &own).await, Ok(()));
    }
}
