//! The `ytdlp` download provider for `/ytdl` and `/ytdlleech`, running the `yt-dlp` program. `YtDlp`: implements
//! `Downloader`, only for those commands; `probe`, `meta`, `fetch`: the steps; `Stored`: copied cookies and netrc,
//! deleted after the run; `within_limit`: `PLAYLIST_LIMIT`; `collect`, `ours`: gather the download, skipping helper
//! files.

mod info;
mod naming;
mod options;
mod progress;
mod quality;
mod run;

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rmlx_net::Url;
use rmlx_tools::{Host, files};
use rmlx_types::py_literal::PyValue;
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, FileEntry, FileKind, FileScope, FileSet, OptionValue,
    Provider, Role, Settings, Source, StoredFile, TaskCtx, TaskError,
};

use serde_json::Value;

use crate::naming::THUMBS;
use crate::options::Dict;
use crate::progress::{MARK, Tally};
use crate::run::{Tool, failed};

const ID: &str = "ytdlp";
const ENGINE: &str = "yt-dlp";
const STORED: &str = ".stored";
const PROGRESS: &str = "%(progress.{status,downloaded_bytes,total_bytes,total_bytes_estimate,speed})j";

#[must_use]
pub fn downloader(host: &Host) -> Arc<dyn Downloader> {
    let program = host.tools.find("yt-dlp").unwrap_or_else(|| "yt-dlp".into());
    Arc::new(YtDlp::new(program, host.tools.find("ffmpeg"), Arc::clone(&host.settings)))
}

pub struct YtDlp {
    tool: Tool,
    bot: Arc<dyn Settings>,
}

impl YtDlp {
    #[must_use]
    pub fn new(program: PathBuf, ffmpeg: Option<PathBuf>, bot: Arc<dyn Settings>) -> Self {
        Self { tool: Tool { program, ffmpeg }, bot }
    }
}

impl std::fmt::Debug for YtDlp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YtDlp").field("tool", &self.tool).finish_non_exhaustive()
    }
}

impl Provider for YtDlp {
    fn id(&self) -> &str {
        ID
    }

    fn requires(&self) -> &[&str] {
        &["yt-dlp", "ffmpeg"]
    }
}

#[async_trait]
impl Downloader for YtDlp {
    fn accepts(&self, source: &Source, hint: &EngineHint) -> Accept {
        match (source, hint) {
            (Source::Url(_), EngineHint::Named(id)) if id == ID => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let stored = Stored::default();
        let out = self.fetch(job, ctx, &stored).await;
        ctx.progress.set_speed(0);
        stored.remove().await;
        Ok(out?.into())
    }
}

#[derive(Debug, Default)]
struct Stored(Mutex<Vec<PathBuf>>);

impl Stored {
    async fn copy(&self, ctx: &TaskCtx, file: StoredFile, scope: FileScope) -> Result<Option<PathBuf>, TaskError> {
        let path = ctx.files.copy_in(file, scope).await?;
        if let (Some(path), Ok(mut kept)) = (&path, self.0.lock()) {
            kept.push(path.clone());
        }
        Ok(path)
    }

    async fn access(&self, ctx: &TaskCtx) -> Result<Vec<String>, TaskError> {
        let scope =
            if setting_on(&*ctx.settings, "USE_DEFAULT_COOKIE") { FileScope::Bot } else { FileScope::OwnThenBot };
        let inside = |path: PathBuf| path.strip_prefix(&ctx.folder).map(Path::to_path_buf).unwrap_or(path);
        let mut access = Vec::new();
        if let Some(cookies) = self.copy(ctx, StoredFile::Cookies, scope).await? {
            access.push(format!("--cookies={}", inside(cookies).display()));
        }
        if let Some(netrc) = self.copy(ctx, StoredFile::Netrc, FileScope::Bot).await? {
            access.push(format!("--netrc-location={}", inside(netrc).display()));
        }
        Ok(access)
    }

    async fn remove(&self) {
        let paths = self.0.lock().map(|mut kept| std::mem::take(&mut *kept)).unwrap_or_default();
        for path in paths {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
}

fn setting_on(settings: &dyn Settings, key: &str) -> bool {
    settings.get(key) == Some(OptionValue::Bool(true))
}

fn set_true(dict: &[(String, PyValue)], key: &str) -> bool {
    dict.iter().any(|(k, v)| k == key && *v == PyValue::Bool(true))
}

fn no_info(error: Option<String>) -> TaskError {
    failed(&error.unwrap_or_else(|| "Info result is None".into()))
}

fn within_limit(role: Role, settings: &dyn Settings, count: u64) -> Result<(), TaskError> {
    let limit = match settings.get("PLAYLIST_LIMIT") {
        Some(OptionValue::Int(limit)) => u64::try_from(limit).unwrap_or(0),
        _ => 0,
    };
    if role < Role::Sudo && limit > 0 && count > limit {
        return Err(TaskError::with_args("dl_ytdlp.playlist_limit", &[("limit", &limit.to_string())], "playlist"));
    }
    Ok(())
}

struct Page<'a> {
    link: &'a str,
    access: Vec<String>,
}

impl YtDlp {
    async fn checked(&self, job: &DownloadJob) -> Result<Url, TaskError> {
        let Source::Url(link) = &job.source else { return Err(failed("not a link")) };
        let url = Url::parse(link.expose()).map_err(|e| TaskError::failed("dl_ytdlp.bad_link", e.to_string()))?;
        rmlx_net::check_link(&url, job.role, setting_on(&*self.bot, "ALLOW_PRIVATE_URLS")).await.map_err(
            |refused| {
                let reason = refused.to_string();
                TaskError::with_args("dl_ytdlp.refused", &[("reason", &reason)], reason.clone())
            },
        )?;
        Ok(url)
    }

    async fn probe(
        &self,
        ctx: &TaskCtx,
        page: &Page<'_>,
        task: &Dict,
        format: Option<&str>,
    ) -> Result<Value, TaskError> {
        let options: Dict = [("usenetrc".to_owned(), PyValue::Bool(true))]
            .into_iter()
            .chain(task.iter().filter(|(k, _)| !matches!(k.as_str(), "postprocessors" | "download_ranges")).cloned())
            .collect();
        let mut stdout = String::new();
        let args = [page.access.clone(), info::probe_args(format)].concat();
        let ran = self.tool.run(ctx, options::config(&options), args, page.link, |line| stdout.push_str(line)).await?;
        match (ran.error, info::probe(&stdout)) {
            (None, Some(probe)) => Ok(probe),
            (error, _) => Err(no_info(error)),
        }
    }

    async fn meta(
        &self,
        ctx: &TaskCtx,
        page: &Page<'_>,
        config: String,
        format: &str,
        playlist: bool,
    ) -> Result<(String, info::Meta), TaskError> {
        let mut meta = info::Meta::default();
        let args = [page.access.clone(), info::meta_args(format, playlist)].concat();
        let ran = self.tool.run(ctx, config, args, page.link, |line| meta.line(line)).await?;
        let Some(first) = meta.names.first().cloned() else { return Err(no_info(ran.error)) };
        match ran.error {
            Some(error) if !playlist => Err(failed(&error)),
            _ => Ok((first, meta)),
        }
    }

    async fn fetch(&self, job: &DownloadJob, ctx: &TaskCtx, stored: &Stored) -> Result<FileSet, TaskError> {
        let url = self.checked(job).await?;
        let task = options::chosen(job, &*ctx.settings, &*self.bot)?;
        ctx.progress.update_detail(|d| d.engine = format!("{ENGINE} v{}", rmlx_tools::versions::get(ENGINE)));
        let page = Page { link: url.as_str(), access: stored.access(ctx).await? };

        let format = options::text(&task, "format").filter(|f| !job.opts.select && !f.is_empty());
        let probe = self.probe(ctx, &page, &task, format).await?;
        let qual = match format {
            Some(format) => format.to_owned(),
            None => quality::ask(ctx, &probe).await?,
        };
        let playlist = info::is_playlist(&probe);

        let layout = job.opts.thumbnail_layout.as_deref().is_some_and(|l| !l.is_empty())
            || matches!(ctx.settings.get("THUMBNAIL_LAYOUT"), Some(OptionValue::Str(l)) if !l.is_empty());
        let merged = options::merge(options::base(playlist, ctx.leech.is_some() && !layout), &task);
        let (keep_thumb, thumbnail) = (set_true(&task, "writethumbnail"), set_true(&merged, "writethumbnail"));
        let audio = options::audio(&qual);
        let format = audio.map_or(qual.as_str(), |(format, ..)| format);
        let config = options::config(&merged);

        let (first, meta) = self.meta(ctx, &page, config.clone(), format, playlist).await?;
        if playlist {
            within_limit(job.role, &*ctx.settings, meta.count)?;
        }
        let audio_ext = audio.map(|(_, codec, _)| options::audio_ext(codec));
        let (mut name, ext) = naming::name(job.opts.name.as_deref(), &first, playlist, audio_ext.as_deref());
        let keys: Vec<&str> = task.iter().map(|(k, _)| k.as_str()).collect();
        let [default, thumb] = naming::outtmpl(&name, playlist, keep_thumb, &keys);
        if qual.starts_with("ba/b") {
            name = format!("{}{ext}", naming::split_ext(&name).0);
        }
        ctx.progress.update_detail(|d| d.name.clone_from(&name));
        if meta.size > 0 {
            ctx.progress.set_total(meta.size);
        }

        let Page { link, access: mut args } = page;
        args.extend([format!("--format={format}"), format!("--output={default}"), format!("--output={thumb}")]);
        args.extend(options::postprocessors(&qual, &ext, thumbnail));
        args.extend(["--newline".to_owned(), format!("--progress-template=download:{MARK}{PROGRESS}")]);
        let (mut tally, progress, size) = (Tally::default(), &ctx.progress, meta.size);
        let ran = self
            .tool
            .run(ctx, config, args, link, |line| {
                if tally.line(line) {
                    progress.set_done(tally.done);
                    progress.set_total(size.max(tally.seen));
                    progress.set_speed(tally.speed);
                }
            })
            .await?;
        let files = collect(&ctx.folder).map_err(|e| failed(&e.to_string()))?;
        match ran.error {
            Some(error) if !playlist => return Err(failed(&error)),
            error if files.files.is_empty() => {
                let key = if playlist { "dl_ytdlp.empty_playlist" } else { "dl_ytdlp.failed" };
                return Err(TaskError::with_args(key, &[("error", "no file")], error.unwrap_or_default()));
            }
            _ => {}
        }
        let total = files.total_size().max(ctx.progress.snapshot().done);
        ctx.progress.set_total(total);
        ctx.progress.set_done(total);
        Ok(files)
    }
}

fn ours(name: &OsStr) -> bool {
    name == STORED || name == THUMBS || name.as_encoded_bytes().starts_with(b"_MEI")
}

fn collect(folder: &Path) -> std::io::Result<FileSet> {
    let mut entries = Vec::new();
    for path in files::walk(folder)? {
        let Ok(relative) = path.strip_prefix(folder) else { continue };
        if matches!(relative.components().next(), Some(Component::Normal(n)) if ours(n)) {
            continue;
        }
        entries.push(FileEntry::new(relative, std::fs::metadata(&path)?.len(), FileKind::Other));
    }
    Ok(FileSet::from(entries))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use rmlx_types::{OptionValue, Role, Settings};

    use super::{collect, within_limit};

    struct Ten;

    impl Settings for Ten {
        fn get(&self, key: &str) -> Option<OptionValue> {
            (key == "PLAYLIST_LIMIT").then_some(OptionValue::Int(10))
        }
    }

    #[test]
    fn a_playlist_may_be_as_long_as_the_limit() {
        assert!(within_limit(Role::User, &Ten, 10).is_ok());
        assert!(within_limit(Role::User, &Ten, 11).is_err());
        assert!(within_limit(Role::Sudo, &Ten, 11).is_ok());
    }

    #[tokio::test]
    async fn only_the_download_is_collected() {
        let env = rmlx_testkit::Env::start().await.unwrap();
        for file in ["clip.mp4", "_MEI123/python.dll", ".stored/cookies.txt", "yt-dlp-thumb/clip.jpg"] {
            let path = env.folder().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        let found = collect(&env.folder()).unwrap();
        let paths: Vec<&Path> = found.files.iter().map(|file| file.path.as_path()).collect();
        assert_eq!(paths, [Path::new("clip.mp4")]);
    }
}
