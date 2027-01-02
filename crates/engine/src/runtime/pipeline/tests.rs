//! Tests of the pipeline and local executor: step order, cancel, panics, slots, seeding, duplicates, resolver
//! releases, clone and streamed torrents.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_testkit::FakeCloner;
use rmlx_types::{
    Accept, Advisor, CHANGED, CORRUPTED, Cloner, Destination, DirectFile, DownloadJob, Downloaded, Downloader,
    EngineHint, Executor, FileEntry, FileKind, FileSet, HAND_OVER, Left, Link, LinkKind, More, NoFiles, OptionValue,
    Origin, Progress, Provider, Resolution, Resolved, Resolver, Role, Secret, Seed, SeedLimits, Seeder, Sent, Settings,
    Source, State, Step, StepId, TaskCtx, TaskError, TaskId, TaskOptions, TaskSpec, TaskView, TorrentStats, UploadJob,
    Uploaded, Uploader, UserId,
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::{Host, LocalExecutor, Pipeline};
use crate::config::i18n::I18n;
use crate::registry::{Registry, RegistryError};
use crate::runtime::events::Events;
use crate::runtime::prompts::Prompts;

mod renames;
mod safe;

type Log = Arc<Mutex<Vec<String>>>;

fn entry(name: String, origin_step: Option<StepId>) -> FileEntry {
    FileEntry { origin_step, ..FileEntry::new(name, 1, FileKind::Other) }
}

fn written(ctx: &TaskCtx, name: &str, origin_step: Option<StepId>) -> FileEntry {
    let path = ctx.folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"x").unwrap();
    entry(name.into(), origin_step)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Does {
    Add,
    Unwanted,
    CancelItsTask,
    PanicOnTaskOne,
    Rename,
}

struct Fake {
    id: StepId,
    does: Does,
    log: Log,
}

#[async_trait]
impl Step for Fake {
    fn id(&self) -> StepId {
        self.id
    }
    fn provider(&self) -> &str {
        "fake-step"
    }
    fn wanted(&self, _: TaskView<'_>) -> bool {
        self.does != Does::Unwanted
    }
    async fn run(&self, _: TaskView<'_>, ctx: &TaskCtx, mut files: FileSet) -> Result<FileSet, TaskError> {
        self.log.lock().unwrap().push(format!("run {:?}", self.id));
        match self.does {
            Does::CancelItsTask => {
                ctx.cancel.cancel();
                std::future::pending().await
            }
            Does::PanicOnTaskOne if ctx.id == TaskId(1) => panic!("boom"),
            Does::Rename => {
                ctx.progress.advance(5);
                Ok(FileSet::from(vec![written(ctx, "a/x", Some(self.id))]))
            }
            _ => {
                files.files.push(written(ctx, &format!("{:?}", self.id), Some(self.id)));
                Ok(files)
            }
        }
    }
}

struct Recorder(Log);

#[async_trait]
impl Advisor for Recorder {
    async fn after_step(&self, _: TaskView<'_>, step: StepId, files: &FileSet) {
        self.0.lock().unwrap().push(format!("after {step:?} {}", files.files.len()));
    }
    async fn on_failure(&self, _: TaskView<'_>, error: &TaskError) {
        self.0.lock().unwrap().push(format!("failed {error}"));
    }
}

fn pipeline(steps: &[(StepId, Does)]) -> (Pipeline, Log) {
    let log = Log::default();
    let steps =
        steps.iter().map(|&(id, does)| Arc::new(Fake { id, does, log: Arc::clone(&log) }) as Arc<dyn Step>).collect();
    (Pipeline::new(steps, Arc::new(Recorder(Arc::clone(&log)))), log)
}

struct NoSettings;

impl Settings for NoSettings {
    fn get(&self, key: &str) -> Option<OptionValue> {
        match key {
            "STOP_DUPLICATE" | "DISABLE_NZB" => Some(OptionValue::Bool(true)),
            "DEFAULT_TORRENT_ENGINE" => Some(OptionValue::Str("aria2".into())),
            _ => None,
        }
    }
}

fn ctx(id: u64) -> TaskCtx {
    TaskCtx {
        id: TaskId(id),
        progress: Arc::new(Progress::default()),
        cancel: CancellationToken::new(),
        folder: format!("downloads/{id}").into(),
        settings: Arc::new(NoSettings),
        asker: Arc::new(Prompts::new(Arc::new(Events::new(1)), Duration::from_secs(1))),
        files: Arc::new(NoFiles),
        leech: None,
        media: None,
        prober: None,
        sessions: None,
    }
}

struct Recording {
    log: Log,
    download_slots: Arc<Semaphore>,
    cancel: CancellationToken,
    sent: Mutex<Option<Sent>>,
    dir: tempfile::TempDir,
}

impl Recording {
    fn new(log: Log) -> Self {
        Self::with_slots(log, Semaphore::MAX_PERMITS)
    }

    fn with_slots(log: Log, slots: usize) -> Self {
        let (download_slots, cancel) = (Arc::new(Semaphore::new(slots)), CancellationToken::new());
        Self { log, download_slots, cancel, sent: Mutex::default(), dir: tempfile::tempdir().unwrap() }
    }
}

#[async_trait]
impl Host for Recording {
    fn ctx(&self, id: TaskId) -> Option<TaskCtx> {
        let folder = self.dir.path().join(id.to_string());
        (id.0 < 9).then(|| TaskCtx { cancel: self.cancel.clone(), folder, ..ctx(id.0) })
    }
    fn role(&self, _: TaskId) -> Role {
        Role::User
    }
    async fn enter(&self, id: TaskId, state: State) {
        self.log.lock().unwrap().push(format!("{id} {state:?}"));
    }
    async fn download_slot(&self, _: TaskId) -> Result<(), TaskError> {
        let slot = self.download_slots.acquire();
        self.cancel.run_until_cancelled(slot).await.ok_or(TaskError::Cancelled)?.unwrap().forget();
        Ok(())
    }
    async fn upload_slot(&self, id: TaskId) -> Result<(), TaskError> {
        self.log.lock().unwrap().push(format!("{id} slot"));
        Ok(())
    }
    async fn downloaded(&self, _: TaskId, _: &FileSet) -> Result<(), TaskError> {
        Ok(())
    }
    fn sent(&self, _: TaskId) -> Option<Sent> {
        self.sent.lock().unwrap().clone()
    }
    async fn keep(&self, _: TaskId, sent: Option<Sent>) {
        *self.sent.lock().unwrap() = sent;
    }
    async fn uploaded(&self, id: TaskId, sent: &Sent) {
        self.log.lock().unwrap().push(format!("{id} uploaded {}", sent.name));
    }
    async fn seeding_stopped(&self, id: TaskId, _: TorrentStats) {
        self.log.lock().unwrap().push(format!("{id} seeding stopped"));
    }
}

fn spec(engine: EngineHint) -> TaskSpec {
    TaskSpec {
        owner: UserId(1),
        origin: Origin::Api { token: 1 },
        source: Source::Magnet("magnet:?xt=urn:btih:abc".into()),
        engine,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    }
}

fn names(files: &FileSet) -> Vec<String> {
    files.files.iter().map(|f| f.path.display().to_string()).collect()
}

#[tokio::test]
async fn wanted_steps_run_in_order_each_on_the_last_ones_files() {
    let steps: Vec<_> = StepId::ORDER
        .iter()
        .rev()
        .map(|&id| (id, if id == StepId::Join { Does::Unwanted } else { Does::Add }))
        .collect();
    let (pipeline, log) = pipeline(&steps);
    let host = Recording::new(Arc::clone(&log));
    let files = pipeline.run(&spec(EngineHint::Auto), &host.ctx(TaskId(1)).unwrap(), FileSet::default(), &host).await;

    let ran: Vec<_> = StepId::ORDER.into_iter().filter(|&s| s != StepId::Join).collect();
    assert_eq!(names(&files.unwrap()), ran.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>());
    let expected: Vec<_> = ran
        .iter()
        .enumerate()
        .flat_map(|(i, s)| [format!("1 Processing({s:?})"), format!("run {s:?}"), format!("after {s:?} {}", i + 1)])
        .collect();
    assert_eq!(*log.lock().unwrap(), expected);
}

#[tokio::test]
async fn each_step_renames_the_task_and_starts_its_progress_afresh() {
    let (pipeline, _) = pipeline(&[(StepId::Extract, Does::Rename), (StepId::Compress, Does::Add)]);
    let host = Recording::new(Log::default());
    let ctx = host.ctx(TaskId(1)).unwrap();
    let files = FileSet::from(vec![entry("a.mkv".into(), None)]);
    pipeline.run(&spec(EngineHint::Auto), &ctx, files, &host).await.unwrap();
    let snapshot = ctx.progress.snapshot();
    assert_eq!((snapshot.detail.name.as_str(), snapshot.detail.stage.as_str(), snapshot.done), ("a", "Compress", 0));
}

#[tokio::test]
async fn a_cancel_mid_step_stops_the_run() {
    let (pipeline, log) = pipeline(&[(StepId::Extract, Does::CancelItsTask), (StepId::Compress, Does::Add)]);
    let result =
        pipeline.run(&spec(EngineHint::Auto), &ctx(1), FileSet::default(), &Recording::new(Log::default())).await;
    assert_eq!(result, Err(TaskError::Cancelled));
    assert_eq!(*log.lock().unwrap(), ["run Extract"]);
}

#[tokio::test]
async fn a_panicking_step_fails_only_its_task() {
    let (pipeline, _) = pipeline(&[(StepId::Extract, Does::PanicOnTaskOne)]);
    let (task, host) = (spec(EngineHint::Auto), Recording::new(Log::default()));
    let failed = TaskError::failed("pipeline.panicked", "boom");
    let ctx = |id| host.ctx(TaskId(id)).unwrap();
    assert_eq!(pipeline.run(&task, &ctx(1), FileSet::default(), &host).await, Err(failed));
    assert_eq!(names(&pipeline.run(&task, &ctx(2), FileSet::default(), &host).await.unwrap()), ["Extract"]);
}

struct Engine {
    id: &'static str,
    uploaded: Log,
}

impl Provider for Engine {
    fn id(&self) -> &str {
        self.id
    }
}

#[async_trait]
impl Downloader for Engine {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    async fn download(&self, _: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        if self.id == "boom" {
            panic!("boom");
        }
        Ok(FileSet::from(vec![written(ctx, "downloaded", None)]).into())
    }
}

#[async_trait]
impl Uploader for Engine {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }
    async fn upload(&self, job: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        self.uploaded.lock().unwrap().extend(names(&job.files));
        Ok(Uploaded::default())
    }
}

#[tokio::test]
async fn the_local_executor_reports_each_state_and_every_failure_to_the_advisor() {
    let uploaded = Log::default();
    let engine = |id| Arc::new(Engine { id, uploaded: Arc::clone(&uploaded) });
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(engine("http"));
    downloaders.register(engine("boom"));
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(engine("mega"));
    let (pipeline, log) = pipeline(&[(StepId::Extract, Does::Add)]);
    let executor = LocalExecutor {
        pipeline,
        resolvers: Arc::new(Registry::new([])),
        downloaders: Arc::new(downloaders),
        uploaders: Arc::new(uploaders),
        cloners: Arc::new(Registry::new([])),
        host: Arc::new(Recording::new(Arc::clone(&log))),
    };

    assert!(executor.execute(TaskId(2), spec(EngineHint::Auto)).await.is_ok());
    assert_eq!(*uploaded.lock().unwrap(), ["downloaded", "Extract"]);
    let states = [
        "2 Downloading",
        "2 Processing(Extract)",
        "run Extract",
        "after Extract 2",
        "2 QueuedUpload",
        "2 slot",
        "2 Uploading",
        "2 uploaded downloaded",
    ];
    assert_eq!(*log.lock().unwrap(), states);
    log.lock().unwrap().clear();
    let key = |result: Result<Uploaded, TaskError>| match result {
        Err(TaskError::Failed { key, .. }) => key,
        other => panic!("{other:?}"),
    };
    assert_eq!(key(executor.execute(TaskId(2), spec(EngineHint::Named("boom".into()))).await), "pipeline.panicked");
    let missing = spec(EngineHint::Named("nope".into()));
    assert_eq!(key(executor.execute(TaskId(2), missing).await), "registry.unavailable");
    assert_eq!(key(executor.execute(TaskId(9), spec(EngineHint::Auto)).await), "pipeline.unknown_task");
    let failures: Vec<_> = log.lock().unwrap().iter().filter(|l| l.starts_with("failed")).cloned().collect();
    assert_eq!(
        failures,
        ["failed pipeline.panicked: boom", "failed registry.unavailable: provider `nope` is unknown or disabled"]
    );
}

#[tokio::test]
async fn the_uploader_is_looked_up_only_once_the_files_are_ready() {
    let log = Log::default();
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::new(Engine { id: "http", uploaded: Log::default() }));
    let executor = LocalExecutor {
        pipeline: pipeline(&[]).0,
        resolvers: Arc::new(Registry::new([])),
        downloaders: Arc::new(downloaders),
        uploaders: Arc::new(Registry::<dyn Uploader>::new([])),
        cloners: Arc::new(Registry::new([])),
        host: Arc::new(Recording::new(Arc::clone(&log))),
    };
    let failed = executor.execute(TaskId(2), spec(EngineHint::Auto)).await;
    assert!(matches!(failed, Err(TaskError::Failed { key, .. }) if key == "registry.none_accepts"));
    assert_eq!(*log.lock().unwrap(), ["2 Downloading"]);
}

struct Probe {
    stopped: bool,
    seed: bool,
    log: Log,
}

impl Provider for Probe {
    fn id(&self) -> &str {
        if self.stopped { "stopped" } else { "plain" }
    }
}

#[async_trait]
impl Downloader for Probe {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    fn adds_stopped(&self) -> bool {
        self.stopped
    }
    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        self.log.lock().unwrap().push(format!("called {}", self.id()));
        if let Err(error) = job.start.wait(ctx).await {
            self.log.lock().unwrap().push(format!("cancelled {}", self.id()));
            return Err(error);
        }
        self.log.lock().unwrap().push(format!("started {}", self.id()));
        let seed = self.seed.then(|| Box::new(Seeds(Arc::clone(&self.log))) as Box<dyn Seeder>);
        let name = job.opts.name.as_deref().unwrap_or("a.mkv");
        Ok(Downloaded { files: FileSet::from(vec![written(ctx, name, None)]), seed, more: None })
    }
}

struct Seeds(Log);

#[async_trait]
impl Seeder for Seeds {
    async fn seed(self: Box<Self>, _: SeedLimits, ctx: &TaskCtx) -> Result<(), TaskError> {
        self.0.lock().unwrap().push("seeding".into());
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }
}

fn probing(host: &Arc<Recording>, seed: bool) -> Arc<LocalExecutor> {
    probing_with(host, seed, pipeline(&[]).0)
}

fn probing_with(host: &Arc<Recording>, seed: bool, pipeline: Pipeline) -> Arc<LocalExecutor> {
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    for stopped in [true, false] {
        downloaders.register(Arc::new(Probe { stopped, seed, log: Arc::clone(&host.log) }));
    }
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(Arc::new(Engine { id: "mega", uploaded: Log::default() }));
    let (downloaders, uploaders) = (Arc::new(downloaders), Arc::new(uploaders));
    Arc::new(LocalExecutor {
        pipeline,
        resolvers: Arc::new(Registry::new([])),
        downloaders,
        uploaders,
        cloners: Arc::new(Registry::new([])),
        host: Arc::clone(host) as Arc<dyn Host>,
    })
}

async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

fn has(log: &Log, line: &str) -> bool {
    log.lock().unwrap().iter().any(|l| l == line)
}

#[tokio::test]
async fn only_a_downloader_that_adds_stopped_is_called_before_its_slot() {
    let host = Arc::new(Recording::with_slots(Log::default(), 0));
    let executor = probing(&host, false);
    let run = |engine: &str| {
        let executor = Arc::clone(&executor);
        let spec = spec(EngineHint::Named(engine.into()));
        tokio::spawn(async move { executor.execute(TaskId(2), spec).await })
    };
    let stopped = run("stopped");
    settle().await;
    assert!(has(&host.log, "called stopped") && !has(&host.log, "started stopped"));
    host.download_slots.add_permits(1);
    assert!(stopped.await.unwrap().is_ok() && has(&host.log, "started stopped"));

    let plain = run("plain");
    settle().await;
    assert!(!has(&host.log, "called plain"));
    host.download_slots.add_permits(1);
    assert!(plain.await.unwrap().is_ok() && has(&host.log, "started plain"));

    let queued = run("stopped");
    settle().await;
    host.cancel.cancel();
    assert_eq!(queued.await.unwrap(), Err(TaskError::Cancelled));
    assert!(has(&host.log, "cancelled stopped"));
}

#[tokio::test]
async fn a_seeding_task_seeds_through_its_upload_and_a_cancel_ends_it_done() {
    let host = Arc::new(Recording::new(Log::default()));
    let executor = probing(&host, true);
    let mut seeding = spec(EngineHint::Named("plain".into()));
    seeding.opts.seed = Some(Seed { ratio: None, minutes: None });
    let task = tokio::spawn({
        let executor = Arc::clone(&executor);
        async move { executor.execute(TaskId(2), seeding).await }
    });
    while !has(&host.log, "2 Seeding") {
        settle().await;
    }
    let log = host.log.lock().unwrap().clone();
    let at = |line: &str| log.iter().position(|l| l == line).unwrap();
    assert!(has(&host.log, "seeding") && at("2 uploaded a.mkv") < at("2 Seeding"));
    host.cancel.cancel();
    assert!(task.await.unwrap().is_ok());
    assert!(has(&host.log, "2 seeding stopped"));
}

#[tokio::test]
async fn the_n_flag_names_the_upload() {
    let host = Arc::new(Recording::new(Log::default()));
    let mut named = spec(EngineHint::Named("plain".into()));
    named.opts.name = Some("task-7.bin".into());
    assert!(probing(&host, false).execute(TaskId(2), named.clone()).await.is_ok());
    assert!(has(&host.log, "2 uploaded task-7.bin"));
    let zipped = probing_with(&host, false, pipeline(&[(StepId::Compress, Does::Rename)]).0);
    assert!(zipped.execute(TaskId(2), named).await.is_ok());
    assert!(has(&host.log, "2 uploaded x"), "the archive names the upload, not the folder it lies in");
}

#[tokio::test]
async fn without_a_seed_flag_the_seeder_is_dropped() {
    let host = Arc::new(Recording::new(Log::default()));
    assert!(probing(&host, true).execute(TaskId(2), spec(EngineHint::Named("plain".into()))).await.is_ok());
    assert!(!has(&host.log, "seeding") && !has(&host.log, "2 Seeding"));
}

struct Named;

impl Provider for Named {
    fn id(&self) -> &str {
        "named"
    }
}

#[async_trait]
impl Downloader for Named {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    async fn download(&self, _: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        ctx.progress.update_detail(|d| d.name = "[METADATA]a.mkv".into());
        tokio::time::sleep(Duration::from_millis(600)).await;
        ctx.progress.update_detail(|d| d.name = "a.mkv".into());
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }
}

struct Holds;

impl Provider for Holds {
    fn id(&self) -> &str {
        "drive"
    }
}

#[async_trait]
impl Uploader for Holds {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }
    async fn upload(&self, _: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        Ok(Uploaded::default())
    }
    async fn existing(&self, name: &str, _: &UploadJob, _: &TaskCtx) -> Result<Vec<Link>, TaskError> {
        let link =
            |n: u64| Link { name: name.into(), url: format!("https://drive/{n}"), kind: LinkKind::Cloud, size: None };
        Ok(if name.starts_with("[METADATA]") { vec![] } else { vec![link(1), link(2)] })
    }
}

struct Quick;

impl Provider for Quick {
    fn id(&self) -> &str {
        "quick"
    }
}

#[async_trait]
impl Downloader for Quick {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    async fn download(&self, _: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        ctx.progress.update_detail(|d| d.name = "a.mkv".into());
        Ok(FileSet::from(vec![written(ctx, "a.mkv", None)]).into())
    }
}

#[tokio::test]
async fn a_drive_mirror_of_a_name_already_there_fails_during_or_right_after_its_download() {
    for downloader in [Arc::new(Named) as Arc<dyn Downloader>, Arc::new(Quick)] {
        let mut downloaders = Registry::<dyn Downloader>::new([]);
        downloaders.register(downloader);
        let mut uploaders = Registry::<dyn Uploader>::new([]);
        uploaders.register(Arc::new(Holds));
        let executor = LocalExecutor {
            pipeline: pipeline(&[]).0,
            resolvers: Arc::new(Registry::new([])),
            downloaders: Arc::new(downloaders),
            uploaders: Arc::new(uploaders),
            cloners: Arc::new(Registry::new([])),
            host: Arc::new(Recording::new(Log::default())),
        };
        let mut drive = spec(EngineHint::Auto);
        drive.dest = Destination::GDrive { id: None, index: None };
        let failed = tokio::time::timeout(Duration::from_secs(5), executor.execute(TaskId(2), drive)).await.unwrap();
        let Err(TaskError::Failed { key, links, .. }) = failed else { panic!("{failed:?}") };
        assert_eq!((key.as_str(), links.len()), ("pipeline.duplicate", 2));
    }
}

#[test]
fn every_failure_key_renders_without_arguments() {
    let i18n = I18n::embedded().unwrap();
    let registry = [
        RegistryError::NoneAccepts,
        RegistryError::Unavailable(String::new()),
        RegistryError::Refused(String::new()),
        RegistryError::Options { provider: String::new(), error: rmlx_types::SchemaError::Unknown(String::new()) },
    ];
    for key in ["pipeline.panicked", "pipeline.unknown_task", "pipeline.unsafe_file"]
        .into_iter()
        .chain(registry.iter().map(|e| e.key()))
    {
        assert!(i18n.text("en", key, &[]).is_ok(), "{key}");
    }
}

struct Debrid(Log);

impl Provider for Debrid {
    fn id(&self) -> &str {
        "alldebrid"
    }
}

#[async_trait]
impl Resolver for Debrid {
    fn accepts(&self, _: &Source) -> Accept {
        Accept::Yes(1)
    }
    async fn resolve(&self, _: &Source, _: &TaskCtx) -> Result<Resolution, TaskError> {
        let file = DirectFile { url: Secret::new("https://d/f"), headers: vec![], name: None, size: None, path: None };
        Ok(Resolution { resolved: Resolved::Direct(vec![file]), release: Some("7".into()) })
    }
    async fn release(&self, handle: &str) {
        self.0.lock().unwrap().push(format!("release {handle}"));
    }
}

#[tokio::test]
async fn a_failed_download_releases_the_resolvers_handle_once() {
    let log = Log::default();
    let executor = |downloader: &'static str| {
        let mut resolvers = Registry::<dyn Resolver>::new([]);
        resolvers.register(Arc::new(Debrid(Arc::clone(&log))));
        let mut downloaders = Registry::<dyn Downloader>::new([]);
        downloaders.register(Arc::new(Engine { id: downloader, uploaded: Log::default() }));
        let mut uploaders = Registry::<dyn Uploader>::new([]);
        uploaders.register(Arc::new(Engine { id: "mega", uploaded: Log::default() }));
        LocalExecutor {
            pipeline: pipeline(&[]).0,
            resolvers: Arc::new(resolvers),
            downloaders: Arc::new(downloaders),
            uploaders: Arc::new(uploaders),
            cloners: Arc::new(Registry::new([])),
            host: Arc::new(Recording::new(Log::default())),
        }
    };
    let debrid = TaskSpec { opts: TaskOptions { debrid: true, ..TaskOptions::default() }, ..spec(EngineHint::Auto) };
    assert!(executor("boom").execute(TaskId(2), debrid.clone()).await.is_err());
    assert!(executor("http").execute(TaskId(2), debrid).await.is_ok());
    assert_eq!(*log.lock().unwrap(), ["release 7"]);
}

#[tokio::test]
async fn a_clone_task_runs_its_cloner_and_nothing_else() {
    let (uploaded, log) = (Log::default(), Log::default());
    let engine = |id| Arc::new(Engine { id, uploaded: Arc::clone(&uploaded) });
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(engine("http"));
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(engine("mega"));
    let made = Uploaded {
        links: vec![Link { name: "copy".into(), url: "https://c/1".into(), kind: LinkKind::Cloud, size: None }],
        ..Uploaded::default()
    };
    let cloner = Arc::new(FakeCloner::new("fake", Ok(made.clone())));
    let mut cloners = Registry::<dyn Cloner>::new([]);
    cloners.register(Arc::clone(&cloner) as Arc<dyn Cloner>);
    let executor = LocalExecutor {
        pipeline: pipeline(&[]).0,
        resolvers: Arc::new(Registry::new([])),
        downloaders: Arc::new(downloaders),
        uploaders: Arc::new(uploaders),
        cloners: Arc::new(cloners),
        host: Arc::new(Recording::new(Arc::clone(&log))),
    };

    assert_eq!(executor.execute(TaskId(2), spec(EngineHint::Clone)).await, Ok(made));
    assert_eq!(cloner.calls.load(Ordering::Relaxed), 1);
    assert!(uploaded.lock().unwrap().is_empty(), "no engine ran");
    assert_eq!(*log.lock().unwrap(), ["2 Downloading", "2 uploaded "]);
}

#[tokio::test]
async fn a_clone_no_cloner_accepts_fails_with_the_registry_message() {
    let executor = LocalExecutor {
        pipeline: pipeline(&[]).0,
        resolvers: Arc::new(Registry::new([])),
        downloaders: Arc::new(Registry::<dyn Downloader>::new([])),
        uploaders: Arc::new(Registry::<dyn Uploader>::new([])),
        cloners: Arc::new(Registry::<dyn Cloner>::new([])),
        host: Arc::new(Recording::new(Log::default())),
    };
    let failed = executor.execute(TaskId(2), spec(EngineHint::Clone)).await;
    assert!(matches!(failed, Err(TaskError::Failed { key, .. }) if key == RegistryError::NoneAccepts.key()));
}

struct Seedr(Log);

impl Provider for Seedr {
    fn id(&self) -> &str {
        "seedr"
    }
}

#[async_trait]
impl Resolver for Seedr {
    fn accepts(&self, _: &Source) -> Accept {
        Accept::Yes(1)
    }
    async fn resolve(&self, _: &Source, _: &TaskCtx) -> Result<Resolution, TaskError> {
        let file = DirectFile { url: Secret::new("https://d/f"), headers: vec![], name: None, size: None, path: None };
        Ok(Resolution { resolved: Resolved::Direct(vec![file]), release: Some("9".into()) })
    }
    async fn release(&self, handle: &str) {
        self.0.lock().unwrap().push(format!("release {handle}"));
    }
}

#[tokio::test]
async fn a_seedr_task_goes_through_the_seedr_resolver_and_releases_after_success() {
    let log = Log::default();
    let mut resolvers = Registry::<dyn Resolver>::new([]);
    resolvers.register(Arc::new(Seedr(Arc::clone(&log))));
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::new(Engine { id: "http", uploaded: Log::default() }));
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(Arc::new(Engine { id: "mega", uploaded: Log::default() }));
    let executor = LocalExecutor {
        pipeline: pipeline(&[]).0,
        resolvers: Arc::new(resolvers),
        downloaders: Arc::new(downloaders),
        uploaders: Arc::new(uploaders),
        cloners: Arc::new(Registry::new([])),
        host: Arc::new(Recording::new(Log::default())),
    };
    assert!(executor.execute(TaskId(2), spec(EngineHint::Named("seedr".into()))).await.is_ok());
    assert_eq!(*log.lock().unwrap(), ["release 9"]);
}

struct Small(&'static str, Log);

impl Provider for Small {
    fn id(&self) -> &str {
        self.0
    }
}

#[async_trait]
impl Downloader for Small {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        self.1.lock().unwrap().push(format!("{} {:?}", self.0, job.opts.stream));
        if self.0 != "torrent" {
            written(ctx, "left behind", None);
            return Err(TaskError::failed(HAND_OVER, ""));
        }
        let names = ["show/1", "show/2", "show/3"];
        let left = match &job.left {
            Some(left) if left.torrent != "show" => return Err(TaskError::failed(CHANGED, "")),
            Some(left) => left.files.clone(),
            None => vec![0, 1, 2],
        };
        Box::new(Files(left.into_iter().rev().map(|i| names[i]).collect())).next(ctx).await
    }
}

struct Files(Vec<&'static str>);

#[async_trait]
impl More for Files {
    fn left(&self) -> Left {
        let files = self.0.iter().rev().map(|name| usize::from(name.as_bytes()[5] - b'1')).collect();
        Left { torrent: "show".into(), files, total: 3, count: 3 }
    }
    async fn next(mut self: Box<Self>, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        assert_eq!(std::fs::read_dir(&ctx.folder).map_or(0, Iterator::count), 0, "the round before is deleted");
        let file = written(ctx, self.0.pop().unwrap(), None);
        let more = (!self.0.is_empty()).then_some(self as Box<dyn More>);
        Ok(Downloaded { files: FileSet::from(vec![file]), seed: None, more })
    }
}

struct Counts(Log, &'static [&'static str]);

impl Provider for Counts {
    fn id(&self) -> &str {
        "tg"
    }
}

#[async_trait]
impl Uploader for Counts {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }
    async fn upload(&self, job: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        let names: Vec<_> = names(&job.files).iter().map(|n| n.replace('\\', "/")).collect();
        if let Some(name) = names.iter().find(|n| self.1.contains(&n.as_str())) {
            return Err(TaskError::failed(CORRUPTED, name.clone()));
        }
        self.0.lock().unwrap().extend(names.iter().map(|n| format!("sent {n}")));
        Ok(Uploaded { file_count: 1, ..Uploaded::default() })
    }
}

#[tokio::test]
async fn a_torrent_too_large_for_the_disk_is_handed_over_and_goes_file_by_file() {
    let log = Log::default();
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::new(Small("qbittorrent", Arc::clone(&log))));
    downloaders.register(Arc::new(Small("torrent", Arc::clone(&log))));
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(Arc::new(Counts(Arc::clone(&log), &[])));
    let executor = LocalExecutor {
        pipeline: pipeline(&[]).0,
        resolvers: Arc::new(Registry::new([])),
        downloaders: Arc::new(downloaders),
        uploaders: Arc::new(uploaders),
        cloners: Arc::new(Registry::new([])),
        host: Arc::new(Recording::with_slots(Arc::clone(&log), 1)),
    };
    let dest = Destination::Telegram { chat: None, copy: None, pm: None };
    let task = TaskSpec { dest, ..spec(EngineHint::Named("qbittorrent".into())) };
    let uploaded = executor.execute(TaskId(1), task).await.unwrap();
    assert_eq!(uploaded.file_count, 3);
    let upload = ["1 QueuedUpload", "1 slot", "1 Uploading"];
    let again = ["1 QueuedDownload", "1 Downloading"];
    let expected = [
        &["1 Downloading", "qbittorrent None", "1 Downloading", "torrent Some(4294967295)"][..],
        &upload,
        &["sent show/1"],
        &again,
        &upload,
        &["sent show/2"],
        &again,
        &upload,
        &["sent show/3", "1 uploaded show"],
    ]
    .concat();
    assert_eq!(*log.lock().unwrap(), expected);
}

#[tokio::test]
async fn a_round_of_unfit_files_is_skipped_unless_every_round_is() {
    for unfit in [&["show/1"][..], &["show/2"], &["show/3"], &["show/1", "show/2", "show/3"]] {
        let log = Log::default();
        let mut downloaders = Registry::<dyn Downloader>::new([]);
        downloaders.register(Arc::new(Small("torrent", Arc::clone(&log))));
        let mut uploaders = Registry::<dyn Uploader>::new([]);
        uploaders.register(Arc::new(Counts(Arc::clone(&log), unfit)));
        let executor = LocalExecutor {
            pipeline: pipeline(&[]).0,
            resolvers: Arc::new(Registry::new([])),
            downloaders: Arc::new(downloaders),
            uploaders: Arc::new(uploaders),
            cloners: Arc::new(Registry::new([])),
            host: Arc::new(Recording::with_slots(Arc::clone(&log), 1)),
        };
        let dest = Destination::Telegram { chat: None, copy: None, pm: None };
        let ended = executor.execute(TaskId(1), TaskSpec { dest, ..spec(EngineHint::Auto) }).await;
        let count = |start: &str| log.lock().unwrap().iter().filter(|l| l.starts_with(start)).count();
        assert_eq!((count("sent "), count("1 Uploading")), (3 - unfit.len(), 3), "{unfit:?}");
        match ended {
            Ok(up) => assert_eq!((up.file_count, up.corrupted, unfit.len()), (3, 1, 1)),
            Err(error) => {
                assert!(unfit.len() == 3 && matches!(&error, TaskError::Failed { key, .. } if key == CORRUPTED));
                assert_eq!(count("1 uploaded"), 0);
            }
        }
    }
}

#[tokio::test]
async fn a_resumed_torrent_takes_only_what_is_left_and_lists_all_unless_it_changed() {
    for (torrent, files, sent) in [("show", 3, &["sent show/3"][..]), ("other", 3, &ALL)] {
        let log = Log::default();
        let mut downloaders = Registry::<dyn Downloader>::new([]);
        downloaders.register(Arc::new(Small("qbittorrent", Arc::clone(&log))));
        downloaders.register(Arc::new(Small("torrent", Arc::clone(&log))));
        let mut uploaders = Registry::<dyn Uploader>::new([]);
        uploaders.register(Arc::new(Counts(Arc::clone(&log), &[])));
        let host = Arc::new(Recording::with_slots(Arc::clone(&log), 1));
        let left = Left { torrent: torrent.into(), files: vec![2], total: 3, count: 3 };
        let uploaded = Uploaded { file_count: 2, ..Uploaded::default() };
        *host.sent.lock().unwrap() = Some(Sent { left, ..Sent::new("show".into(), 2, uploaded) });
        let executor = LocalExecutor {
            pipeline: pipeline(&[]).0,
            resolvers: Arc::new(Registry::new([])),
            downloaders: Arc::new(downloaders),
            uploaders: Arc::new(uploaders),
            cloners: Arc::new(Registry::new([])),
            host,
        };
        let dest = Destination::Telegram { chat: None, copy: None, pm: None };
        let task = TaskSpec { dest, ..spec(EngineHint::Named("qbittorrent".into())) };
        assert_eq!(executor.execute(TaskId(1), task).await.unwrap().file_count, files, "{torrent}");
        let log = log.lock().unwrap();
        assert!(!log.iter().any(|l| l.starts_with("qbittorrent")), "it would take every file again: {log:?}");
        assert_eq!(log.iter().filter(|l| l.starts_with("sent")).collect::<Vec<_>>(), sent.iter().collect::<Vec<_>>());
    }
}

const ALL: [&str; 3] = ["sent show/1", "sent show/2", "sent show/3"];

struct Page(Resolved);

impl Provider for Page {
    fn id(&self) -> &str {
        "page"
    }
}

#[async_trait]
impl Resolver for Page {
    fn accepts(&self, link: &Source) -> Accept {
        if matches!(link, Source::Url(_)) { Accept::Yes(1) } else { Accept::No }
    }
    async fn resolve(&self, _: &Source, _: &TaskCtx) -> Result<Resolution, TaskError> {
        Ok(Resolution { resolved: self.0.clone(), release: None })
    }
    async fn release(&self, _: &str) {}
}

async fn page(resolved: Resolved, log: &Log) -> Result<Uploaded, TaskError> {
    let mut resolvers = Registry::<dyn Resolver>::new([]);
    resolvers.register(Arc::new(Page(resolved)));
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::new(Small("aria2", Arc::clone(log))));
    downloaders.register(Arc::new(Small("torrent", Arc::clone(log))));
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(Arc::new(Counts(Arc::clone(log), &[])));
    let executor = LocalExecutor {
        pipeline: pipeline(&[]).0,
        resolvers: Arc::new(resolvers),
        downloaders: Arc::new(downloaders),
        uploaders: Arc::new(uploaders),
        cloners: Arc::new(Registry::new([])),
        host: Arc::new(Recording::new(Log::default())),
    };
    let dest = Destination::Telegram { chat: None, copy: None, pm: None };
    let source = Source::Url(Secret::new("https://page.invalid/1"));
    executor.execute(TaskId(1), TaskSpec { source, dest, ..spec(EngineHint::Auto) }).await
}

#[tokio::test]
async fn a_page_that_leads_to_a_switched_off_kind_is_refused() {
    let log = Log::default();
    let refused = page(Resolved::Nzb(vec![1]), &log).await.unwrap_err();
    assert!(matches!(refused, TaskError::Failed { ref key, .. } if key == "gate.nzb_disabled"), "{refused:?}");
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_pages_torrent_too_large_for_the_disk_is_resolved_again_and_streamed() {
    let log = Log::default();
    let uploaded = page(Resolved::Magnet("magnet:?xt=urn:btih:abc".into()), &log).await.unwrap();
    assert_eq!(uploaded.file_count, 3);
    assert_eq!(log.lock().unwrap()[..2], ["aria2 None", "torrent Some(4294967295)"]);
}
