//! End-to-end tests driving tasks through the core's door with fake providers: steps, cancellation, queue limits and
//! prompts.

#![cfg(test)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::Gates;
use rmlx_engine::clock::SystemClock;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::{Core, Parts};
use rmlx_engine::registry::Registry;
use rmlx_engine::runtime::events::Events;
use rmlx_engine::runtime::pipeline::{NoAdvisor, Pipeline};
use rmlx_store::Identity;
use rmlx_testkit::{FakeDownloader, FakeUploader, FixtureServer};
use rmlx_types::{
    Accept, Actor, Answer, Destination, DownloadJob, Downloaded, Downloader, EngineHint, Event, FileSet, Origin,
    Prompt, Provider, Secret, Settings, Source, State, Step, StepId, Surface, TaskCtx, TaskError, TaskId, TaskOptions,
    TaskSpec, TaskView, UploadJob, Uploaded, Uploader, UserId, settings,
};
use tokio::sync::{Semaphore, broadcast};
use tokio_util::sync::CancellationToken;

const OWNER: UserId = UserId(1);
const STEPS: [StepId; 2] = [StepId::Extract, StepId::Compress];

type Gate = Arc<Semaphore>;

async fn pass(gate: &Gate) {
    gate.acquire().await.unwrap().forget();
}

struct Download {
    fake: FakeDownloader,
    gate: Gate,
    answered: Mutex<Option<Answer>>,
}

impl Provider for Download {
    fn id(&self) -> &str {
        self.fake.id()
    }
}

#[async_trait]
impl Downloader for Download {
    fn accepts(&self, source: &Source, hint: &EngineHint) -> Accept {
        self.fake.accepts(source, hint)
    }
    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        if matches!(&job.source, Source::Magnet(m) if m == "magnet:ask") {
            let options = vec!["480p".into(), "720p".into()];
            let answer = ctx.ask(Prompt::choose("quality", options)).await?;
            *self.answered.lock().unwrap() = Some(answer);
        }
        pass(&self.gate).await;
        self.fake.download(job, ctx).await
    }
}

struct Upload {
    fake: FakeUploader,
    gate: Gate,
}

impl Provider for Upload {
    fn id(&self) -> &str {
        self.fake.id()
    }
}

#[async_trait]
impl Uploader for Upload {
    fn accepts(&self, dest: &Destination) -> Accept {
        self.fake.accepts(dest)
    }
    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        pass(&self.gate).await;
        self.fake.upload(job, ctx).await
    }
}

struct Stub {
    id: StepId,
    gate: Gate,
    seen: Arc<Mutex<Vec<(StepId, usize)>>>,
}

#[async_trait]
impl Step for Stub {
    fn id(&self) -> StepId {
        self.id
    }
    fn wanted(&self, _: TaskView<'_>) -> bool {
        true
    }
    async fn run(&self, _: TaskView<'_>, _: &TaskCtx, files: FileSet) -> Result<FileSet, TaskError> {
        pass(&self.gate).await;
        self.seen.lock().unwrap().push((self.id, files.files.len()));
        Ok(files)
    }
}

struct Frontend {
    _dir: tempfile::TempDir,
    core: Arc<Core>,
    gate: Gate,
    upload: Gate,
    download: Arc<Download>,
    steps_seen: Arc<Mutex<Vec<(StepId, usize)>>>,
    events: broadcast::Receiver<Arc<Event>>,
    stop: CancellationToken,
}

impl Drop for Frontend {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn frontend(toml: &str) -> Frontend {
    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    store.save(&Identity { id: "telegram:101".into(), user: OWNER }).await.unwrap();
    let env = HashMap::from([("OWNER_ID".to_owned(), "101".to_owned())]);
    let config = Arc::new(Config::load(Arc::clone(&store), settings(), toml, &env).await.unwrap());
    let gate = Arc::new(Semaphore::new(0));
    let download =
        Arc::new(Download { fake: FakeDownloader::default(), gate: Arc::clone(&gate), answered: Mutex::default() });
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::clone(&download) as _);
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    let upload = Arc::new(Semaphore::new(0));
    uploaders.register(Arc::new(Upload { fake: FakeUploader::default(), gate: Arc::clone(&upload) }));
    let steps_seen = Arc::default();
    let steps =
        STEPS.map(|id| Arc::new(Stub { id, gate: Arc::clone(&gate), seen: Arc::clone(&steps_seen) }) as Arc<dyn Step>);
    let core = Arc::new(
        Core::new(Parts {
            store: Arc::clone(&store),
            auth: Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::new(SystemClock)),
            config,
            gates: Gates::new(vec![]),
            resolvers: rmlx_engine::registry::Registry::new([]),
            downloaders,
            uploaders,
            cloners: rmlx_engine::registry::Registry::new([]),
            search: rmlx_engine::registry::Registry::new([]),
            remotes: rmlx_engine::registry::Registry::new([]),
            accounts: rmlx_engine::registry::Registry::new([]),
            seedr_links: None,
            pipeline: Pipeline::new(steps.into(), Arc::new(NoAdvisor)),
            media: rmlx_engine::core::Media::default(),
            events: Arc::new(Events::new(256)),
            prompt_timeout: Duration::from_secs(60),
            downloads: dir.path().join("downloads"),
            clock: Arc::new(SystemClock),
        })
        .unwrap(),
    );
    let events = core.events();
    let stop = CancellationToken::new();
    let ticking = (Arc::clone(&core), stop.clone());
    tokio::spawn(async move { ticking.0.run_ticks(Duration::from_millis(5), &ticking.1).await });
    Frontend { _dir: dir, core, gate, upload, download, steps_seen, events, stop }
}

fn owner() -> Actor {
    Actor { user: OWNER, surface: Surface::Api }
}

fn spec(source: Source) -> TaskSpec {
    TaskSpec {
        owner: OWNER,
        origin: Origin::Api { token: 1 },
        source,
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    }
}

fn magnet() -> Source {
    Source::Magnet("magnet:?xt=urn:btih:abc".into())
}

impl Frontend {
    async fn submit(&self, source: Source) -> TaskId {
        self.core.submit(&owner(), None, spec(source)).await.unwrap()
    }

    async fn states(&self) -> Vec<State> {
        self.core.list(&owner(), None, true).await.unwrap().into_iter().map(|t| t.state).collect()
    }

    async fn reaches(&self, id: TaskId, state: State) {
        let wait = async {
            loop {
                let tasks = self.core.list(&owner(), None, true).await.unwrap();
                if tasks.iter().any(|t| t.id == id && t.state == state) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait).await.unwrap_or_else(|_| panic!("{id} never {state:?}"));
    }

    async fn until<T>(&mut self, pick: impl Fn(&Event) -> Option<T>) -> T {
        let wait = async {
            loop {
                if let Some(found) = pick(&self.events.recv().await.unwrap()) {
                    return found;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait).await.expect("the event")
    }
}

#[tokio::test]
async fn task_runs_every_step() {
    let server = FixtureServer::start().await.unwrap();
    let mut f = frontend("").await;
    let id = f.submit(Source::Url(Secret::new(server.url("/bytes/64")))).await;
    f.until(|e| matches!(e, Event::TaskAdded(t) if *t == id).then_some(())).await;
    for state in [State::Downloading, State::Processing(StepId::Extract), State::Processing(StepId::Compress)] {
        f.reaches(id, state).await;
        f.gate.add_permits(1);
    }
    f.reaches(id, State::Uploading).await;
    f.upload.add_permits(1);
    let announced = f.until(|e| match e {
        Event::TaskUploaded { task, uploaded, .. } if *task == id => Some(uploaded.clone()),
        Event::TaskDone { task, .. } if *task == id => panic!("TaskDone came before TaskUploaded"),
        _ => None,
    });
    let announced = announced.await;
    let uploaded = f.until(|e| match e {
        Event::TaskDone { task, uploaded, .. } if *task == id => Some(uploaded.clone()),
        _ => None,
    });
    assert_eq!(uploaded.await, announced);
    assert!(!announced.links.is_empty());
    assert_eq!(
        *f.steps_seen.lock().unwrap(),
        [(StepId::Extract, 1), (StepId::Compress, 1)],
        "each step got the download"
    );
    assert_eq!(server.connections(), 1, "the fake downloader fetched the link");
    assert!(f.states().await.is_empty());
}

async fn cancel_in(state: State) {
    let mut f = frontend("").await;
    let id = f.submit(magnet()).await;
    for passed in [State::Downloading, State::Processing(StepId::Extract), State::Processing(StepId::Compress)] {
        if passed == state {
            break;
        }
        f.reaches(id, passed).await;
        f.gate.add_permits(1);
    }
    f.reaches(id, state).await;
    let folder = f._dir.path().join("downloads").join(id.to_string());
    assert!(folder.is_dir());
    f.core.cancel(&owner(), None, id).await.unwrap();
    f.until(|e| matches!(e, Event::TaskCancelled(t) if *t == id).then_some(())).await;
    assert!(!folder.exists());
    assert!(f.states().await.is_empty());
}

#[tokio::test]
async fn cancel_mid_download() {
    cancel_in(State::Downloading).await;
}

#[tokio::test]
async fn cancel_mid_step() {
    cancel_in(State::Processing(StepId::Compress)).await;
}

#[tokio::test]
async fn cancel_mid_upload() {
    cancel_in(State::Uploading).await;
}

#[tokio::test]
async fn queue_limits_hold() {
    let f = frontend(
        "QUEUE_DOWNLOAD = 1
QUEUE_UPLOAD = 1",
    )
    .await;
    let (first, second) = (f.submit(magnet()).await, f.submit(magnet()).await);
    f.reaches(first, State::Downloading).await;
    assert_eq!(f.core.list(&owner(), None, true).await.unwrap()[1].state, State::QueuedDownload);
    f.gate.add_permits(1);
    f.reaches(first, State::Processing(StepId::Extract)).await;
    f.reaches(second, State::Downloading).await;
    f.gate.add_permits(5);
    f.reaches(first, State::Uploading).await;
    f.reaches(second, State::QueuedUpload).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(f.states().await, [State::Uploading, State::QueuedUpload], "one upload at a time");
    f.upload.add_permits(2);
    let wait = async {
        while !f.states().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await.expect("both tasks end");
}

#[tokio::test]
async fn prompt_round_trip() {
    let mut f = frontend("").await;
    let id = f.submit(Source::Magnet("magnet:ask".into())).await;
    let prompt = f
        .until(|e| match e {
            Event::Prompt { task, id: prompt, prompt: Prompt::Choose { options, .. } } if *task == id => {
                assert_eq!(options.len(), 2);
                Some(*prompt)
            }
            _ => None,
        })
        .await;
    f.core.answer(&owner(), None, prompt, Answer::Chosen(1)).await.unwrap();
    let answered = async {
        loop {
            if let Some(answer) = f.download.answered.lock().unwrap().clone() {
                return answer;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    let answered = tokio::time::timeout(Duration::from_secs(10), answered).await.expect("the provider resumes");
    assert_eq!(answered, Answer::Chosen(1));
    f.gate.add_permits(3);
    f.upload.add_permits(1);
    f.until(|e| matches!(e, Event::TaskDone { task, .. } if *task == id).then_some(())).await;
}
