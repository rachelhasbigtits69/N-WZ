//! Uploads a mirror to Drive with its links; `mtp:` never takes bot credentials. `DriveUpload`: `target`, `preflight`
//! token check, `upload`, `existing` duplicates; `links`: Cloud, Index and View; `index`: the folder's index, never the
//! bot's for the user's own folder; `delete`: cancelled folder; chunks are small enough to finish within the timeout.

pub(crate) mod duplicate;
pub(crate) mod folder;
mod permission;
pub(crate) mod resumable;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rmlx_net::{Client, Method, Request};
use rmlx_tools::Host;
use rmlx_types::{
    Accept, Authority, BotReads, Content, Destination, FileScope, Link, LinkKind, OptionValue, Provider, Settings,
    StoredFile, StoredLookup, TaskCtx, TaskError, TgReaders, UploadJob, Uploaded, Uploader, UserId,
};

use crate::api::{API, Drive, DriveError};
use crate::auth::{self, Auth, Route};
use crate::upload::folder::{Run, Sent};

const ENGINE: &str = "Google-API";
const CHUNK: u64 = 8 << 20;
const CLEANUP: Duration = Duration::from_secs(1);
const QUOTE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~').remove(b'/');
const BORROW: Authority = Authority {
    owner_cloud: true,
    telegram: TgReaders { bot: BotReads::Public, bot_session: false, own_session: false },
};

pub(crate) fn file_link(id: &str) -> String {
    format!("https://drive.google.com/uc?id={id}&export=download")
}

pub(crate) fn folder_link(id: &str) -> String {
    format!("https://drive.google.com/drive/folders/{id}")
}

pub(crate) fn uploader(host: &Host) -> Arc<dyn Uploader> {
    let allow_private = host.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    Arc::new(DriveUpload::new(Arc::clone(&host.settings), allow_private))
}

pub struct DriveUpload {
    bot: Arc<dyn Settings>,
    allow_private_urls: bool,
    api: String,
    chunk: u64,
}

impl fmt::Debug for DriveUpload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DriveUpload").field("api", &self.api).field("chunk", &self.chunk).finish_non_exhaustive()
    }
}

impl DriveUpload {
    #[must_use]
    pub fn new(bot: Arc<dyn Settings>, allow_private_urls: bool) -> Self {
        Self { bot, allow_private_urls, api: API.to_owned(), chunk: CHUNK }
    }

    #[must_use]
    pub fn api(self, origin: &str) -> Self {
        Self { api: origin.to_owned(), ..self }
    }

    #[must_use]
    pub fn chunk(self, bytes: u64) -> Self {
        Self { chunk: bytes.max(1), ..self }
    }

    fn target(&self, job: &UploadJob) -> Result<(Route, String, Option<String>), TaskError> {
        let none = || TaskError::failed("ul_gdrive.no_destination", "no Drive folder to upload to");
        let Destination::GDrive { id, index } = &job.dest else { return Err(none()) };
        let id = id.clone().filter(|id| !id.trim().is_empty()).or_else(|| text(&*self.bot, "GDRIVE_ID"));
        let (route, bare) = auth::route(id.as_deref().ok_or_else(none)?);
        Ok((route, bare.to_owned(), index.clone().filter(|i| !i.is_empty())))
    }

    async fn drive(&self, job: &UploadJob, ctx: &TaskCtx, route: Route) -> Result<Drive, TaskError> {
        let auth = Auth::load(route, ctx, BORROW, job.owner).await.map_err(|e| no_token(e, route, job.owner))?;
        let http = Client::guarded(job.role, self.allow_private_urls)
            .map_err(|e| TaskError::failed("core.unavailable", e.to_string()))?;
        Ok(Drive::new(http, &self.api, auth))
    }
}

pub(crate) fn text(settings: &dyn Settings, key: &str) -> Option<String> {
    match settings.get(key) {
        Some(OptionValue::Str(value)) if !value.trim().is_empty() => Some(value.trim().to_owned()),
        _ => None,
    }
}

pub(crate) fn index(user: &dyn Settings, bot: &dyn Settings, dest: &str) -> Option<String> {
    let own = |key| match user.own_value(key) {
        Some(OptionValue::Str(value)) if !value.trim().is_empty() => Some(value.trim().to_owned()),
        _ => None,
    };
    if own("GDRIVE_ID").is_some_and(|id| auth::route(&id).1 == dest) {
        return own("INDEX_URL");
    }
    text(user, "INDEX_URL").or_else(|| text(bot, "INDEX_URL"))
}

fn no_token(error: TaskError, route: Route, owner: UserId) -> TaskError {
    let path = match &error {
        TaskError::Failed { key, .. } if key == "dl_gdrive.no_accounts" => "accounts".to_owned(),
        TaskError::Failed { key, .. } if key == "dl_gdrive.no_credentials" && route == Route::Own => {
            format!("tokens/{}.pickle", owner.0)
        }
        TaskError::Failed { key, .. } if key == "dl_gdrive.no_credentials" => "token.pickle".to_owned(),
        _ => return error,
    };
    TaskError::with_args("ul_gdrive.no_token", &[("path", &path)], format!("{path} not found"))
}

fn failure(error: &DriveError) -> TaskError {
    let text = error.to_string().replace(['<', '>'], "");
    TaskError::with_args("ul_gdrive.failed", &[("error", &text)], text.clone())
}

pub(crate) async fn delete(drive: &mut Drive, id: &str) {
    tracing::info!("Deleting uploaded data from Drive...");
    let Ok(url) = drive.url(&format!("/drive/v3/files/{id}"), &[("supportsAllDrives", "true")]) else { return };
    match tokio::time::timeout(CLEANUP, drive.send(|| Request::new(Method::DELETE, url.clone()))).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!(%error, "the cancelled upload's folder stays on Drive"),
        Err(_) => tracing::warn!("the cancelled upload's folder stays on Drive: no answer in time"),
    }
}

pub(crate) fn links(name: &str, id: &str, mime: Option<&str>, size: Option<u64>, index: Option<&str>) -> Vec<Link> {
    let folder = mime.is_none();
    let link = |url, kind| Link { name: name.to_owned(), url, kind, size };
    let cloud = if folder { folder_link(id) } else { file_link(id) };
    let mut links = vec![link(cloud, LinkKind::Cloud)];
    if let Some(index) = index.filter(|_| !name.is_empty()) {
        let mut share = format!("{index}/{}", utf8_percent_encode(name.trim_matches('/'), QUOTE));
        if folder {
            share.push('/');
        }
        let media = mime.is_some_and(|m| ["image", "video", "audio"].iter().any(|k| m.starts_with(k)));
        links.push(link(share.clone(), LinkKind::Index));
        if media {
            links.push(link(format!("{share}?a=view"), LinkKind::View));
        }
    }
    links
}

fn uploaded(run: &Run<'_>, sent: Sent, index: Option<String>) -> Uploaded {
    let folder = sent.mime.is_none();
    let size = (!folder).then(|| run.job.files.total_size());
    Uploaded {
        links: links(&run.name, &sent.id, sent.mime.as_deref(), size, index.as_deref()),
        content: Some(sent.mime.map_or(Content::Folder, Content::Mime)),
        file_count: sent.files,
        folder_count: sent.folders,
        ..Uploaded::default()
    }
}

impl Provider for DriveUpload {
    fn id(&self) -> &str {
        "gdrive"
    }
}

#[async_trait]
impl Uploader for DriveUpload {
    fn accepts(&self, dest: &Destination) -> Accept {
        match dest {
            Destination::GDrive { .. } => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn preflight(&self, job: &UploadJob, stored: &dyn StoredLookup) -> Result<(), TaskError> {
        let (route, ..) = self.target(job)?;
        let accounts = route == Route::Accounts
            || (route == Route::Setting && self.bot.get("USE_SERVICE_ACCOUNTS") == Some(OptionValue::Bool(true)));
        let (file, scope, path) = match route {
            _ if accounts => (StoredFile::Accounts, FileScope::Bot, "accounts".to_owned()),
            Route::Own => (StoredFile::TokenPickle, FileScope::Own, format!("tokens/{}.pickle", job.owner.0)),
            _ => (StoredFile::TokenPickle, FileScope::Bot, "token.pickle".to_owned()),
        };
        if stored.exists(file, scope).await? {
            Ok(())
        } else {
            Err(TaskError::with_args("ul_gdrive.no_token", &[("path", &path)], format!("{path} not found")))
        }
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let (route, dest, index) = self.target(job)?;
        let mut drive = self.drive(job, ctx, route).await?;
        let flag = |key| ctx.settings.get(key) == Some(OptionValue::Bool(true));
        let run = Run {
            ctx,
            job,
            name: job.files.name().unwrap_or_else(|| job.name.clone()),
            chunk: self.chunk,
            team: flag("IS_TEAM_DRIVE"),
            description: text(&*ctx.settings, "GD_DESP").unwrap_or_default(),
        };
        ctx.progress.set_total(job.files.total_size());
        ctx.progress.update_detail(|d| {
            d.name.clone_from(&run.name);
            d.engine = ENGINE.into();
        });
        tracing::info!(name = %run.name, "Uploading");
        let mut root = None;
        let out = ctx.cancel.run_until_cancelled(folder::upload(&run, &mut drive, &dest, &mut root)).await;
        ctx.progress.set_speed(0);
        let sent = match out {
            Some(Ok(sent)) => sent,
            Some(Err(error)) => return Err(failure(&error)),
            None => {
                if let Some(id) = root {
                    delete(&mut drive, &id).await;
                }
                return Err(TaskError::Cancelled);
            }
        };
        tracing::info!(name = %run.name, "Uploaded To G-Drive");
        if let Some(email) = text(&*ctx.settings, "DRIVE_CATEGORY_SA")
            && text(&*self.bot, "GDRIVE_ID").as_deref() != Some(dest.as_str())
            && let Err(error) = permission::reader(&mut drive, &sent.id, &email).await
        {
            tracing::error!(%error, "Failed to add DRIVE_CATEGORY_SA permission");
        }
        Ok(uploaded(&run, sent, index.or_else(|| self::index(&*ctx.settings, &*self.bot, &dest))))
    }

    async fn existing(&self, name: &str, job: &UploadJob, ctx: &TaskCtx) -> Result<Vec<Link>, TaskError> {
        let (route, dest, index) = self.target(job)?;
        let mut drive = self.drive(job, ctx, route).await?;
        let index = index.or_else(|| self::index(&*ctx.settings, &*self.bot, &dest)).unwrap_or_default();
        tracing::info!(%name, "Checking File/Folder if already in Drive");
        duplicate::search(&mut drive, &dest, name, &index).await.map_err(|e| failure(&e))
    }
}
