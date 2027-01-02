//! Tests of resolver choice, error handling, folder depth, several-file downloads and refusal of paths leaving the
//! task folder.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_testkit::FixtureServer;
use rmlx_types::{
    Accept, Destination, DirectFile, DownloadJob, Downloaded, Downloader, EngineHint, FileEntry, FileKind, FileSet,
    NoFiles, OptionValue, Origin, Progress, Provider, Resolution, Resolved, Resolver, Role, Secret, Settings, Source,
    TaskCtx, TaskError, TaskId, TaskOptions, TaskSpec, UserId,
};
use tokio_util::sync::CancellationToken;

use super::{Fetch, Releases, direct, resolve};
use crate::registry::Registry;
use crate::runtime::events::Events;
use crate::runtime::prompts::Prompts;

type Gives = Box<dyn Fn(&Source) -> Result<Resolution, TaskError> + Send + Sync>;

struct Fake {
    id: &'static str,
    gives: Gives,
}

impl Provider for Fake {
    fn id(&self) -> &str {
        self.id
    }
}

#[async_trait]
impl Resolver for Fake {
    fn accepts(&self, _: &Source) -> Accept {
        Accept::Yes(1)
    }
    async fn resolve(&self, source: &Source, _: &TaskCtx) -> Result<Resolution, TaskError> {
        (self.gives)(source)
    }
}

fn resolvers(
    id: &'static str,
    gives: impl Fn(&Source) -> Result<Resolution, TaskError> + Send + Sync + 'static,
) -> Registry<dyn Resolver> {
    let mut registry = Registry::<dyn Resolver>::new([]);
    registry.register(Arc::new(Fake { id, gives: Box::new(gives) }));
    registry
}

struct NoSettings;

impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

fn ctx(folder: &Path) -> TaskCtx {
    TaskCtx {
        id: TaskId(1),
        progress: Arc::new(Progress::default()),
        cancel: CancellationToken::new(),
        folder: folder.to_owned(),
        settings: Arc::new(NoSettings),
        asker: Arc::new(Prompts::new(Arc::new(Events::new(1)), Duration::from_secs(1))),
        files: Arc::new(NoFiles),
        leech: None,
        media: None,
        prober: None,
        sessions: None,
    }
}

fn spec(source: Source) -> TaskSpec {
    TaskSpec {
        owner: UserId(1),
        origin: Origin::Api { token: 1 },
        source,
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    }
}

fn url(link: &str) -> Source {
    Source::Url(Secret::new(link))
}

fn file(link: &str, path: Option<&str>) -> DirectFile {
    DirectFile { url: Secret::new(link), headers: vec![], name: None, size: Some(1), path: path.map(Into::into) }
}

async fn run(resolvers: &Registry<dyn Resolver>, spec: &TaskSpec) -> Result<Fetch, TaskError> {
    let dir = tempfile::tempdir().unwrap();
    resolve(resolvers, spec, Role::Owner, &ctx(dir.path()), &mut Releases::default()).await
}

fn key(error: TaskError) -> (String, Vec<(String, String)>) {
    match error {
        TaskError::Failed { key, args, .. } => (key, args),
        TaskError::Cancelled => ("cancelled".into(), vec![]),
    }
}

#[tokio::test]
async fn an_html_page_is_resolved_and_a_video_url_isnt() {
    let server = FixtureServer::start().await.unwrap();
    let target = server.url("/bytes/10");
    let link = target.clone();
    let generator = resolvers("generator", move |_| {
        let headers = vec![("Referer".to_owned(), Secret::new("x"))];
        let file = DirectFile { headers, name: Some("a.bin".into()), ..file(&link, None) };
        Ok(Resolved::Direct(vec![file]).into())
    });
    let page = run(&generator, &spec(url(&server.url("/get.html")))).await.unwrap();
    assert_eq!(page.spec.source, url(&target));
    assert_eq!(page.spec.opts.name.as_deref(), Some("a.bin"));
    assert_eq!(page.spec.opts.headers.len(), 1);
    let video = run(&generator, &spec(url(&server.url("/bytes/20")))).await.unwrap();
    assert_eq!(video.spec.source, url(&server.url("/bytes/20")));
    let forced = TaskSpec { engine: EngineHint::Named("ytdlp".into()), ..spec(url(&server.url("/get.html"))) };
    assert_eq!(run(&generator, &forced).await.unwrap().spec, forced, "a page is yt-dlp's input");
}

#[tokio::test]
async fn dash_ad_goes_to_alldebrid_first_and_fails_naming_it_when_missing() {
    let magnet = || TaskSpec {
        opts: TaskOptions { debrid: true, ..TaskOptions::default() },
        ..spec(Source::Magnet("magnet:?xt=urn:btih:abc".into()))
    };
    let missing = run(&resolvers("generator", |_| Err(TaskError::Cancelled)), &magnet()).await.unwrap_err();
    assert_eq!(key(missing), ("pipeline.needs_debrid".into(), vec![("plugin".into(), "alldebrid".into())]));
    let alldebrid = resolvers("alldebrid", |_| {
        Ok(Resolution { resolved: Resolved::Direct(vec![file("https://d/f", None)]), release: Some("7".into()) })
    });
    let dir = tempfile::tempdir().unwrap();
    let mut releases = Releases::default();
    let fetch = resolve(&alldebrid, &magnet(), Role::User, &ctx(dir.path()), &mut releases).await.unwrap();
    assert_eq!((fetch.spec.source, releases.0.len()), (url("https://d/f"), 1));
    let ytdl = TaskSpec {
        engine: EngineHint::Named("ytdlp".into()),
        opts: TaskOptions { debrid: true, ..TaskOptions::default() },
        ..spec(url("https://v/watch"))
    };
    assert_eq!(run(&alldebrid, &ytdl).await.unwrap().spec, ytdl, "a link off the direct route skips AllDebrid");
    let plain = spec(url("https://v/page"));
    assert_eq!(run(&alldebrid, &plain).await.unwrap().spec, plain, "without -ad AllDebrid is never picked");
}

#[tokio::test]
async fn real_debrid_gets_a_torrent_only_with_dash_rd() {
    let plain = spec(Source::Magnet("magnet:?xt=urn:btih:abc".into()));
    let real = resolvers("real_debrid", |_| Ok(Resolved::Direct(vec![file("https://d/f", None)]).into()));
    assert_eq!(run(&real, &plain).await.unwrap().spec, plain, "a plain magnet goes to the torrent engine");
    let torrent = spec(Source::TorrentFile(b"d4:infoe".to_vec()));
    assert_eq!(run(&real, &torrent).await.unwrap().spec, torrent);
    let flagged = TaskSpec { opts: TaskOptions { real_debrid: true, ..TaskOptions::default() }, ..plain };
    assert_eq!(run(&real, &flagged).await.unwrap().spec.source, url("https://d/f"));
    let missing = run(&resolvers("generator", |_| Err(TaskError::Cancelled)), &flagged).await.unwrap_err();
    assert_eq!(key(missing), ("pipeline.needs_debrid".into(), vec![("plugin".into(), "real_debrid".into())]));
    let uncached = resolvers("real_debrid", |_| Ok(Resolved::Magnet("magnet:?xt=urn:btih:abc".into()).into()));
    assert_eq!(run(&uncached, &flagged).await.unwrap().spec.source, flagged.source, "an uncached one comes back");
}

#[tokio::test]
async fn dash_seedr_fails_naming_seedr_when_missing() {
    let seedr = TaskSpec {
        engine: EngineHint::Named("seedr".into()),
        ..spec(Source::Magnet("magnet:?xt=urn:btih:abc".into()))
    };
    let missing = run(&resolvers("generator", |_| Err(TaskError::Cancelled)), &seedr).await.unwrap_err();
    assert_eq!(key(missing), ("pipeline.debrid".into(), vec![("id".into(), "seedr".into())]));
}

#[tokio::test]
async fn an_error_prefixed_error_is_the_tasks_message_and_another_keeps_the_link() {
    let server = FixtureServer::start().await.unwrap();
    let page = spec(url(&server.url("/get.html")));
    let prefixed = resolvers("generator", |_| Err(TaskError::failed("plugin.x", "ERROR: File not found")));
    let (got, args) = key(run(&prefixed, &page).await.unwrap_err());
    assert_eq!((got.as_str(), args[0].1.as_str()), ("pipeline.resolve_failed", "ERROR: File not found"));
    let other = resolvers("generator", |_| Err(TaskError::failed("plugin.x", "No Direct link function found")));
    assert_eq!(run(&other, &page).await.unwrap().spec, page);
}

#[tokio::test]
async fn a_folder_resolves_each_link_and_a_loop_stops_at_depth_3() {
    let server = FixtureServer::start().await.unwrap();
    let page = spec(url(&server.url("/get.html")));
    let looping = resolvers("generator", |_| Ok(Resolved::Folder(vec![Secret::new("https://f/again")]).into()));
    assert_eq!(key(run(&looping, &page).await.unwrap_err()).0, "pipeline.resolve_depth");
    let nested = resolvers("generator", |source| {
        Ok(match source {
            Source::Url(link) if link.expose() == "https://f/sub" => {
                Resolved::Direct(vec![file("https://f/1", Some("sub")), file("https://f/2", Some("sub"))])
            }
            _ => Resolved::Folder(vec![Secret::new("https://f/sub")]),
        }
        .into())
    });
    let fetch = run(&nested, &page).await.unwrap();
    assert_eq!((fetch.spec.source, fetch.files.len()), (url("https://f/1"), 2));
}

struct Writes;

impl Provider for Writes {
    fn id(&self) -> &str {
        "http"
    }
}

#[async_trait]
impl Downloader for Writes {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let Source::Url(link) = &job.source else { return Err(TaskError::Cancelled) };
        let name = link.expose().rsplit('/').next().unwrap().to_owned();
        if name == "2" && job.opts.name.as_deref() == Some("cancel") {
            ctx.cancel.cancel();
            return Err(TaskError::Cancelled);
        }
        tokio::fs::write(ctx.folder.join(&name), b"x").await.unwrap();
        Ok(FileSet::from(vec![FileEntry::new(name, 1, FileKind::Other)]).into())
    }
}

fn job() -> DownloadJob {
    DownloadJob::new(&spec(url("https://f/0")), Role::User, Default::default())
}

#[tokio::test]
async fn several_files_land_under_their_paths_and_a_cancel_starts_no_further_one() {
    let dir = tempfile::tempdir().unwrap();
    let files = [file("https://f/1", Some("a")), file("https://f/2", Some("a/b")), file("https://f/3", Some("a/c"))];
    let task = ctx(dir.path());
    let got = direct::download(&Writes, &job(), &files, &task).await.unwrap();
    let paths: Vec<_> = got.files.files.iter().map(|f| f.path.clone()).collect();
    assert_eq!(paths, [Path::new("a/1"), Path::new("a/b/2"), Path::new("a/c/3")]);
    assert!(dir.path().join("a/b/2").is_file() && dir.path().join("a/c/3").is_file());
    assert_eq!((task.progress.snapshot().total, task.progress.snapshot().detail.name.as_str()), (3, "a"));

    let dir = tempfile::tempdir().unwrap();
    let cancelling = DirectFile { name: Some("cancel".into()), ..file("https://f/2", None) };
    let files = [file("https://f/1", None), cancelling, file("https://f/3", None)];
    assert_eq!(direct::download(&Writes, &job(), &files, &ctx(dir.path())).await.unwrap_err(), TaskError::Cancelled);
    assert!(dir.path().join("_/1").is_file() && !dir.path().join("_/3").exists());
}

#[tokio::test]
async fn several_loose_files_get_one_folder() {
    for (given, want) in [(None, "Title"), (Some("Mine"), "Mine")] {
        let dir = tempfile::tempdir().unwrap();
        let task = ctx(dir.path());
        task.progress.update_detail(|d| d.name = "Title".into());
        let mut job = job();
        job.opts.name = given.map(Into::into);
        let files = [file("https://f/1", None), file("https://f/3", Some("Star Wars: Extras"))];
        let got = direct::download(&Writes, &job, &files, &task).await.unwrap().files.files;
        assert!(got.len() == 2 && got.iter().all(|f| f.path.starts_with(want) && dir.path().join(&f.path).is_file()));
    }
}

#[tokio::test]
async fn a_path_or_name_leaving_the_task_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    for (path, name) in [(Some("../x"), None), (Some("a/../b"), None), (Some("C:"), None), (None, Some("a/b"))] {
        let bad = DirectFile { name: name.map(Into::into), ..file("https://f/1", path) };
        let refused = direct::download(&Writes, &job(), &[bad], &ctx(dir.path())).await.unwrap_err();
        assert_eq!(key(refused).0, "pipeline.bad_path", "{path:?} {name:?}");
    }
    assert!(direct::folder(Some("a/b")).is_ok());
}
