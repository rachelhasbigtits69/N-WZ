//! Upload side of the `youtube` provider, one video or a folder as a playlist, using only the user's own
//! `tokens/<owner>.pickle`, never the bot's. `YoutubeUpload`: implements `Uploader`; `preflight`: token exists;
//! `About`: metadata from settings; `Sending::video`, `single`, `folder`: upload, skipping failed files; `failure`:
//! error text.

mod api;
mod auth;
mod fit;
mod meter;
mod playlist;
mod video;

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_net::Client;
use rmlx_tools::Host;
use rmlx_types::{
    Accept, Content, Destination, FileEntry, FileScope, Link, LinkKind, OptionValue, Provider, Settings, StoredFile,
    StoredLookup, TaskCtx, TaskError, UploadJob, Uploaded, Uploader,
};

use self::api::{Api, YtError};
use self::auth::Auth;
use self::meter::Meter;
use self::video::{Meta, with_retries};

const ENGINE: &str = "Youtube-Api";
const API: &str = "https://www.googleapis.com";
const RETRY_WAIT: Duration = Duration::from_secs(3);

pub(crate) fn uploader(host: &Host) -> Arc<dyn Uploader> {
    let allow_private = host.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    Arc::new(YoutubeUpload::new(allow_private))
}

pub struct YoutubeUpload {
    allow_private: bool,
    api: String,
    retry_wait: Duration,
}

impl fmt::Debug for YoutubeUpload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("YoutubeUpload").field("api", &self.api).finish_non_exhaustive()
    }
}

impl YoutubeUpload {
    #[must_use]
    pub fn new(allow_private: bool) -> Self {
        Self { allow_private, api: API.to_owned(), retry_wait: RETRY_WAIT }
    }

    #[must_use]
    pub fn api(self, origin: &str) -> Self {
        Self { api: origin.to_owned(), ..self }
    }

    #[must_use]
    pub fn retry_wait(self, wait: Duration) -> Self {
        Self { retry_wait: wait, ..self }
    }
}

impl Provider for YoutubeUpload {
    fn id(&self) -> &str {
        "youtube"
    }
}

fn text(settings: &dyn Settings, key: &str) -> Option<String> {
    match settings.get(key) {
        Some(OptionValue::Str(value)) if !value.trim().is_empty() => Some(value.trim().to_owned()),
        _ => None,
    }
}

fn tag_list(settings: &dyn Settings) -> Vec<String> {
    match settings.get("YT_TAGS") {
        Some(OptionValue::List(list)) => list
            .iter()
            .filter_map(|value| match value {
                OptionValue::Str(tag) => Some(tag.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn privacy(settings: &dyn Settings) -> String {
    let status = text(settings, "YT_PRIVACY_STATUS").unwrap_or_else(|| "unlisted".into());
    if matches!(status.as_str(), "public" | "private" | "unlisted") { status } else { "unlisted".into() }
}

fn failure(error: YtError) -> TaskError {
    match error {
        YtError::Auth(error) => error,
        other => {
            let text = other.to_string().replace(['<', '>'], "");
            TaskError::with_args("ul_youtube.failed", &[("error", &text)], text.clone())
        }
    }
}

#[async_trait]
impl Uploader for YoutubeUpload {
    fn accepts(&self, dest: &Destination) -> Accept {
        match dest {
            Destination::YouTube => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn preflight(&self, job: &UploadJob, stored: &dyn StoredLookup) -> Result<(), TaskError> {
        let path = format!("tokens/{}.pickle", job.owner.0);
        if stored.exists(StoredFile::TokenPickle, FileScope::Own).await? {
            Ok(())
        } else {
            Err(TaskError::with_args("ul_youtube.no_token", &[("path", &path)], format!("{path} not found")))
        }
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        ctx.progress.update_detail(|d| d.engine = ENGINE.into());
        let mut auth = Auth::load(ctx, job.owner).await?;
        let http = Client::guarded(job.role, self.allow_private)
            .map_err(|e| TaskError::failed("core.unavailable", e.to_string()))?;
        auth.bearer(&http).await?;
        let name = job.files.name().unwrap_or_else(|| job.name.clone());
        ctx.progress.set_total(job.files.total_size());
        ctx.progress.update_detail(|d| d.name.clone_from(&name));
        tracing::info!(name = %name, "Uploading to YouTube");
        let sending = Sending {
            api: Api::new(http, &self.api, auth),
            meter: Meter::new(&ctx.progress),
            about: About::new(&*ctx.settings),
            retry_wait: self.retry_wait,
            job,
            ctx,
        };
        let sent = match &job.files.files[..] {
            [only, ..] if job.files.is_single_file() => sending.single(name, only).await,
            _ => sending.folder(name).await,
        };
        ctx.progress.set_speed(0);
        sent
    }
}

struct About {
    description: String,
    tags: Vec<String>,
    category: String,
    privacy: String,
}

impl About {
    fn new(settings: &dyn Settings) -> Self {
        Self {
            description: fit::description(&text(settings, "YT_DESP").unwrap_or_default()),
            tags: fit::tags(&tag_list(settings)),
            category: match settings.get("YT_CATEGORY_ID") {
                Some(OptionValue::Int(id)) => id.to_string(),
                _ => "22".to_owned(),
            },
            privacy: privacy(settings),
        }
    }
}

struct Sending<'a> {
    api: Api,
    meter: Meter<'a>,
    about: About,
    retry_wait: Duration,
    job: &'a UploadJob,
    ctx: &'a TaskCtx,
}

impl Sending<'_> {
    async fn video(&mut self, path: &Path, name: &str) -> Option<Result<String, YtError>> {
        let title = fit::title(name);
        let About { description, tags, category, privacy } = &self.about;
        let meta = Meta { title: &title, description, tags, category, privacy };
        let folder = &self.ctx.folder;
        let sending = with_retries(&mut self.api, path, folder, &meta, &mut self.meter, self.retry_wait);
        let sent = self.ctx.cancel.run_until_cancelled(sending).await?;
        if sent.is_ok() && !self.job.keep_files {
            let _ = tokio::fs::remove_file(folder.join(path)).await;
        }
        Some(sent)
    }

    async fn single(mut self, name: String, file: &FileEntry) -> Result<Uploaded, TaskError> {
        let id = self.video(&file.path, &name).await.ok_or(TaskError::Cancelled)?.map_err(failure)?;
        let url = format!("https://www.youtube.com/watch?v={id}");
        Ok(uploaded(name, url, Some(self.job.files.total_size()), Content::Mime("video".into()), 1))
    }

    async fn folder(mut self, name: String) -> Result<Uploaded, TaskError> {
        if self.job.files.files.is_empty() {
            let detail = format!("No video files found in {name}");
            return Err(TaskError::with_args("tg_youtube.empty_folder", &[("name", &name)], detail));
        }
        let About { description, privacy, .. } = &self.about;
        let playlist = match playlist::create(&mut self.api, &fit::title(&name), description, privacy).await {
            Ok(id) => id,
            Err(error) => {
                tracing::warn!(%error, "the playlist could not be created");
                return Err(TaskError::failed("tg_youtube.playlist_failed", "Failed to create playlist."));
            }
        };
        let mut up = 0u32;
        let mut last = None;
        for entry in &self.job.files.files {
            let stem = entry.path.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
            self.meter.next_file();
            match self.video(&entry.path, &stem).await.ok_or(TaskError::Cancelled)? {
                Ok(id) => {
                    if let Err(error) = playlist::add(&mut self.api, &playlist, &id).await {
                        tracing::warn!(video = %id, %error, "the video could not be added to the playlist");
                    }
                    up += 1;
                }
                Err(error) => {
                    tracing::warn!(name = %stem, %error, "a video of the folder failed");
                    last = Some(error);
                }
            }
        }
        if up == 0 {
            return Err(last.map_or_else(
                || TaskError::failed("tg_youtube.playlist_failed", "Failed to create playlist."),
                failure,
            ));
        }
        let url = format!("https://www.youtube.com/playlist?list={playlist}");
        Ok(uploaded(name, url, None, Content::Folder, up))
    }
}

fn uploaded(name: String, url: String, size: Option<u64>, content: Content, file_count: u32) -> Uploaded {
    tracing::info!(name = %name, "Uploaded To YouTube");
    Uploaded {
        links: vec![Link { name, url, kind: LinkKind::View, size }],
        content: Some(content),
        file_count,
        ..Uploaded::default()
    }
}
