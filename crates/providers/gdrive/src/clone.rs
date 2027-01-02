//! Server-side Drive cloning of files and folders. `DriveClone`: the `Cloner`; `route`, `token_path`: credentials from
//! destination and link; `index`: the folder's index link; `duplicate`, `attempt`: checks then copy;
//! `file_clone`, `folder_clone`: tree kept by path; `cancelled`: removes the new folder.

mod share;

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_net::{Client, Method, Url};
use rmlx_tools::Host;
use rmlx_types::names::{excluded_extensions, has_extension};
use rmlx_types::{
    Accept, CloneJob, Cloner, Content, Destination, OptionValue, Provider, Settings, Source, TaskCtx, TaskError,
    Uploaded,
};
use serde_json::json;

use crate::api::{API, Drive, DriveError};
use crate::auth::{self, Auth, Route};
use crate::download::count;
use crate::download::walk::Tree;
use crate::upload::{self, duplicate, folder, resumable::with_json, text};

const ENGINE: &str = "Google-API";

pub(crate) fn cloner(host: &Host) -> Arc<dyn Cloner> {
    let allow_private = host.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    Arc::new(DriveClone::new(Arc::clone(&host.settings), allow_private))
}

pub struct DriveClone {
    bot: Arc<dyn Settings>,
    allow_private_urls: bool,
    api: String,
}

impl fmt::Debug for DriveClone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DriveClone").field("api", &self.api).finish_non_exhaustive()
    }
}

impl DriveClone {
    #[must_use]
    pub fn new(bot: Arc<dyn Settings>, allow_private_urls: bool) -> Self {
        Self { bot, allow_private_urls, api: API.to_owned() }
    }

    #[must_use]
    pub fn api(self, origin: &str) -> Self {
        Self { api: origin.to_owned(), ..self }
    }

    fn token_path(&self, id: &str) -> &'static str {
        if id.starts_with("mtp:") {
            "tokens"
        } else if id.starts_with("sa:")
            || self.bot.get("USE_SERVICE_ACCOUNTS") == Some(OptionValue::Bool(true)) && !id.starts_with("tp:")
        {
            "accounts"
        } else {
            "token.pickle"
        }
    }

    fn route(dest: &str, link: &str) -> Route {
        if dest.starts_with("mtp:") || link.starts_with("mtp:") {
            Route::Own
        } else if dest.starts_with("tp:") {
            Route::Token
        } else if dest.starts_with("sa:") || link.starts_with("sa:") {
            Route::Accounts
        } else {
            Route::Setting
        }
    }

    fn index(&self, job: &CloneJob, ctx: &TaskCtx, dest: &str) -> Option<String> {
        match &job.dest {
            Destination::GDrive { index: Some(index), .. } if !index.is_empty() => Some(index.clone()),
            _ => upload::index(&*ctx.settings, &*self.bot, dest),
        }
    }

    async fn duplicate(
        &self,
        drive: &mut Drive,
        job: &CloneJob,
        ctx: &TaskCtx,
        dest: &str,
        name: &str,
    ) -> Result<(), Fail> {
        let mtp = matches!(&job.dest, Destination::GDrive { id, .. } if id.as_deref().is_some_and(|id| id.starts_with("mtp:")));
        if ctx.settings.get("STOP_DUPLICATE") != Some(OptionValue::Bool(true)) || mtp || job.opts.folder.is_some() {
            return Ok(());
        }
        let index = self.index(job, ctx, dest).unwrap_or_default();
        match duplicate::search(drive, dest, name, &index).await {
            Ok(found) if !found.is_empty() => Err(Fail::Task(TaskError::Failed {
                key: "pipeline.duplicate".into(),
                args: vec![("count".into(), found.len().to_string())],
                detail: name.to_owned(),
                links: found,
            })),
            Ok(_) => Ok(()),
            Err(error) => {
                tracing::warn!(%error, "the duplicate check failed");
                Ok(())
            }
        }
    }

    async fn attempt(
        &self,
        drive: &mut Drive,
        job: &CloneJob,
        ctx: &TaskCtx,
        id: &str,
        dest: &str,
        root: &mut Option<String>,
    ) -> Result<Uploaded, Fail> {
        let (name, tree) = count::count(drive, id, None).await.map_err(Fail::Count)?;
        tracing::info!(%name, "Clone Started");
        ctx.progress.set_total(tree.size());
        ctx.progress.update_detail(|d| {
            d.name.clone_from(&name);
            d.engine = ENGINE.into();
        });
        self.duplicate(drive, job, ctx, dest, &name).await?;
        let index = self.index(job, ctx, dest);
        let index = index.as_deref();
        if tree.folders.is_empty() {
            file_clone(drive, &name, &tree, dest, index).await
        } else {
            folder_clone(drive, ctx, &name, &tree, dest, index, root).await
        }
    }
}

enum Fail {
    Count(DriveError),
    Copy(DriveError),
    Task(TaskError),
}

async fn file_clone(
    drive: &mut Drive,
    name: &str,
    tree: &Tree,
    dest: &str,
    index: Option<&str>,
) -> Result<Uploaded, Fail> {
    let Some(item) = tree.files.first() else {
        return Err(Fail::Task(TaskError::failed("core.unavailable", "the count found no file")));
    };
    let made = copy_file(drive, &item.id, dest).await.map_err(Fail::Copy)?;
    let mime = if item.mime.is_empty() { "File".to_owned() } else { item.mime.clone() };
    Ok(Uploaded {
        links: upload::links(name, &made, Some(&mime), Some(item.size), index),
        content: Some(Content::Mime(mime)),
        file_count: 1,
        ..Uploaded::default()
    })
}

async fn folder_clone(
    drive: &mut Drive,
    ctx: &TaskCtx,
    name: &str,
    tree: &Tree,
    dest: &str,
    index: Option<&str>,
    root: &mut Option<String>,
) -> Result<Uploaded, Fail> {
    let team = ctx.settings.get("IS_TEAM_DRIVE") == Some(OptionValue::Bool(true));
    let top = folder::create(drive, name, dest, team).await.map_err(Fail::Copy)?;
    *root = Some(top.clone());
    let mut made = vec![top.clone()];
    for under in &tree.folders[1..] {
        made.push(folder::create(drive, &under.name, &made[under.parent], team).await.map_err(Fail::Copy)?);
    }
    let skip = excluded_extensions(ctx.settings.as_ref());
    let mut files = 0u32;
    for item in &tree.files {
        if has_extension(&item.name, &skip) {
            continue;
        }
        if ctx.cancel.is_cancelled() {
            return Err(Fail::Task(TaskError::Cancelled));
        }
        if let Err(error) = copy_file(drive, &item.id, &made[item.folder]).await {
            if error.reason == "cannotCopyFile" {
                tracing::error!(%error, "cannotCopyFile");
                continue;
            }
            return Err(Fail::Copy(error));
        }
        ctx.progress.advance(item.size);
        drive.auth.reset_rotation();
        files += 1;
    }
    let folders = u32::try_from(tree.folders.len() - 1).unwrap_or(u32::MAX);
    Ok(Uploaded {
        links: upload::links(name, &top, None, None, index),
        content: Some(Content::Folder),
        file_count: files,
        folder_count: folders,
        ..Uploaded::default()
    })
}

async fn copy_file(drive: &mut Drive, id: &str, parent: &str) -> Result<String, DriveError> {
    let url = drive.url(&format!("/drive/v3/files/{id}/copy"), &[("supportsAllDrives", "true")])?;
    let body = json!({"parents": [parent]}).to_string();
    let made = drive.call(|| with_json(Method::POST, url.clone(), &body)).await?;
    made["id"].as_str().map(str::to_owned).ok_or_else(|| DriveError::local(format!("no id in {made}")))
}

async fn cancelled(drive: &mut Drive, root: Option<String>) -> TaskError {
    tracing::info!("Deleting cloned data from Drive...");
    if let Some(id) = root {
        upload::delete(drive, &id).await;
    }
    TaskError::Cancelled
}

fn failure(error: &DriveError) -> TaskError {
    let text = error.to_string().replace(['<', '>'], "");
    if text.contains("User rate limit exceeded") {
        TaskError::failed("ul_gdrive.rate_limit", text)
    } else if text.contains("File not found") {
        TaskError::failed("dl_gdrive.not_found", text)
    } else {
        TaskError::with_args("ul_gdrive.clone_failed", &[("error", &text)], format!("Error.\n{text}"))
    }
}

impl Provider for DriveClone {
    fn id(&self) -> &str {
        "gdrive"
    }
}

#[async_trait]
impl Cloner for DriveClone {
    fn accepts(&self, source: &Source, dest: &Destination) -> Accept {
        match (source, dest) {
            (Source::GDriveId(_), Destination::GDrive { .. }) => Accept::Yes(1),
            (Source::Url(url), Destination::GDrive { .. }) if share::is_share_link(url.expose()) => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn copy(&self, job: &CloneJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let bad_link = || TaskError::failed("dl_gdrive.bad_link", "no Drive id in the link");
        let none = || TaskError::failed("ul_gdrive.no_destination", "no Drive folder to clone to");
        let Destination::GDrive { id, .. } = &job.dest else { return Err(none()) };
        let dest =
            id.clone().filter(|id| !id.trim().is_empty()).or_else(|| text(&*self.bot, "GDRIVE_ID")).ok_or_else(none)?;
        let http = Client::guarded(job.role, self.allow_private_urls)
            .map_err(|e| TaskError::failed("core.unavailable", e.to_string()))?;
        let link = match &job.source {
            Source::GDriveId(link) => {
                if self.token_path(link) != self.token_path(&dest) {
                    return Err(TaskError::failed(
                        "ul_gdrive.same_token",
                        "the link and the destination use different tokens",
                    ));
                }
                link.clone()
            }
            Source::Url(url) => {
                let resolving = ctx.cancel.run_until_cancelled(share::resolve(&http, url.expose()));
                let link = resolving.await.ok_or(TaskError::Cancelled)??;
                let host = Url::parse(&link).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
                tracing::info!(%host, "Generated link");
                link
            }
            _ => return Err(bad_link()),
        };
        let mut route = Self::route(&dest, &link);
        let id = auth::file_id(auth::route(&link).1).ok_or_else(bad_link)?;
        tracing::info!(%id, "File ID");
        let dest = auth::route(&dest).1.to_owned();
        let mut token = false;
        loop {
            let auth = Auth::load(route, ctx, job.authority, job.owner).await?;
            let mut drive = Drive::new(http.clone(), &self.api, auth);
            let mut root = None;
            let out = ctx.cancel.run_until_cancelled(self.attempt(&mut drive, job, ctx, &id, &dest, &mut root)).await;
            let result = match out {
                Some(result) => result,
                None => return Err(cancelled(&mut drive, root).await),
            };
            match result {
                Ok(done) => return Ok(done),
                Err(Fail::Task(TaskError::Cancelled)) => return Err(cancelled(&mut drive, root).await),
                Err(Fail::Task(error)) => return Err(error),
                Err(Fail::Count(error) | Fail::Copy(error))
                    if !token && error.not_found() && drive.auth.uses_accounts() && route != Route::Own =>
                {
                    token = true;
                    if let Some(id) = root.take() {
                        upload::delete(&mut drive, &id).await;
                    }
                    tracing::error!("File not found. Trying with token.pickle...");
                    route = Route::Token;
                }
                Err(Fail::Count(error)) => return Err(count::failure(&error)),
                Err(Fail::Copy(error)) => return Err(failure(&error)),
            }
        }
    }
}
