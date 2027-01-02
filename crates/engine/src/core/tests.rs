//! Core tests of the door, shutdown, search and remote tools, with shared fakes: `setup`, `setup_with`, `setup_extra`:
//! a `Core` on `Fake` stages; `actor`, `spec`, `downloading`: helpers.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use rmlx_store::{Identity, Store, StoredTask, User};
use rmlx_types::{
    Accept, Actor, Cloner, Count, Destination, DownloadJob, Downloaded, Downloader, EngineHint, Entry, EntryKind,
    FileEntry, FileKind, FileSet, Hit, MsgRef, Origin, Prompt, PromptFile, Provider, Query, QueryMode, Remote,
    RemoteQuery, RemoteRef, Role, SchemaError, Search, SearchKind, Settings, Source, State, Step, StepId, StoredLookup,
    Surface, TaskCtx, TaskError, TaskOptions, TaskSpec, TaskView, UploadJob, Uploaded, Uploader, UserId, settings,
};
use tokio::sync::{Notify, Semaphore};

use super::streams::{Mint, NewPlaylist};
use super::{Core, CoreError, Parts};
use crate::access::auth::Auth;
use crate::access::gates::{GateHook, Gates, Refusal};
use crate::clock::FixedClock;
use crate::config::i18n::I18n;
use crate::config::settings::{Config, ConfigError};
use crate::registry::Registry;
use crate::runtime::events::Events;
use crate::runtime::lifecycle::{Daemons, SHUTDOWN_LIMIT, shut_down};
use crate::runtime::pipeline::{NoAdvisor, Pipeline};

pub(super) const OWNER: UserId = UserId(1);
pub(super) const SUDO: UserId = UserId(2);
pub(super) const USER: UserId = UserId(3);
pub(super) const OTHER: UserId = UserId(4);
pub(super) const STRANGER: UserId = UserId(9);

pub(super) type Jobs = Arc<Mutex<Vec<(String, Vec<String>)>>>;

struct Fake {
    gate: Arc<Semaphore>,
    downloads: Arc<AtomicUsize>,
    jobs: Jobs,
}

impl Fake {
    async fn wait(&self) {
        self.gate.acquire().await.unwrap().forget();
    }
}

impl Provider for Fake {
    fn id(&self) -> &str {
        "fake"
    }
}

#[async_trait]
impl Downloader for Fake {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        match &job.source {
            Source::Magnet(m) if m == "ask" => {
                ctx.ask(Prompt::choose("q", vec!["a".into()])).await?;
            }
            Source::Magnet(m) if m == "select" => {
                ctx.ask(Prompt::SelectFiles(vec![
                    PromptFile { path: "a.mkv".into(), size: 1 },
                    PromptFile { path: "b.srt".into(), size: 2 },
                ]))
                .await?;
            }
            Source::Magnet(m) if m == "big" => ctx.progress.set_total(2 << 30),
            Source::Magnet(m) if m == "fast-big" => {
                ctx.progress.set_total(2 << 30);
                return Ok(FileSet::default().into());
            }
            Source::Magnet(m) if m == "small" => ctx.progress.set_total(1 << 20),
            Source::Magnet(m) if m.starts_with("merge:") => {
                let name = m.strip_prefix("merge:").unwrap_or_default();
                self.downloads.fetch_add(1, SeqCst);
                tokio::fs::write(ctx.folder.join(name), b"x").await.unwrap();
                return Ok(FileSet::from(vec![FileEntry::new(name, 1, FileKind::Other)]).into());
            }
            _ => {}
        }
        self.downloads.fetch_add(1, SeqCst);
        self.wait().await;
        Ok(FileSet::default().into())
    }
}

#[async_trait]
impl Uploader for Fake {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }
    async fn upload(&self, job: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        let files = job
            .files
            .files
            .iter()
            .map(|f| f.path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()))
            .collect();
        self.jobs.lock().unwrap().push((job.name.clone(), files));
        self.wait().await;
        Ok(Uploaded::default())
    }
    async fn preflight(&self, job: &UploadJob, _: &dyn StoredLookup) -> Result<(), TaskError> {
        match job.opts.name.as_deref() {
            Some("refused") => Err(TaskError::failed("core.unavailable", "refused by preflight")),
            _ => Ok(()),
        }
    }
    fn part_limit(&self, _: &UploadJob) -> u64 {
        4000 << 20
    }
}

#[async_trait]
impl Step for Fake {
    fn id(&self) -> StepId {
        StepId::Extract
    }
    fn wanted(&self, _: TaskView<'_>) -> bool {
        true
    }
    async fn run(&self, _: TaskView<'_>, _: &TaskCtx, files: FileSet) -> Result<FileSet, TaskError> {
        self.wait().await;
        Ok(files)
    }
}

struct Yields;

#[async_trait]
impl GateHook for Yields {
    async fn check(&self, _: &TaskSpec, _: Role) -> Result<(), Refusal> {
        tokio::task::yield_now().await;
        Ok(())
    }
}

pub(super) struct Setup {
    pub(super) _dir: tempfile::TempDir,
    pub(super) store: Arc<dyn Store>,
    pub(super) core: Core,
    pub(super) clock: Arc<FixedClock>,
    pub(super) gate: Arc<Semaphore>,
    pub(super) downloads: Arc<AtomicUsize>,
    pub(super) jobs: Jobs,
}

#[derive(Default)]
pub(super) struct Extra {
    pub(super) search: Vec<Arc<dyn Search>>,
    pub(super) remotes: Vec<Arc<dyn Remote>>,
    pub(super) cloners: Vec<Arc<dyn Cloner>>,
    pub(super) downloaders: Vec<Arc<dyn Downloader>>,
    pub(super) uploaders: Vec<Arc<dyn Uploader>>,
}

pub(super) async fn setup() -> Setup {
    setup_with("").await
}

pub(super) async fn setup_with(toml: &str) -> Setup {
    setup_extra(toml, Extra::default()).await
}

pub(super) async fn setup_extra(toml: &str, extra: Extra) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    setup_on(dir, store, toml, vec![Arc::new(Yields)], extra).await
}

pub(super) async fn setup_on(
    dir: tempfile::TempDir,
    store: Arc<dyn Store>,
    toml: &str,
    hooks: Vec<Arc<dyn GateHook>>,
    extra: Extra,
) -> Setup {
    for (id, sudo) in [(SUDO, true), (USER, false), (OTHER, false)] {
        let (blacklist, settings, session) = (None, BTreeMap::new(), None);
        let user = User { id, authorized: !sudo, sudo, web: !sudo, blacklist, settings, session, verified: None };
        store.save(&user).await.unwrap();
    }
    store.save(&Identity { id: "telegram:101".into(), user: OWNER }).await.unwrap();
    let env = HashMap::from([("OWNER_ID".to_owned(), "101".to_owned())]);
    let config = Arc::new(Config::load(Arc::clone(&store), settings(), toml, &env).await.unwrap());
    let (gate, downloads, jobs) = (Arc::new(Semaphore::new(0)), Arc::default(), Arc::default());
    let fake = Arc::new(Fake { gate: Arc::clone(&gate), downloads: Arc::clone(&downloads), jobs: Arc::clone(&jobs) });
    let clock = Arc::new(FixedClock::new(start()));
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::clone(&fake) as _);
    extra.downloaders.into_iter().for_each(|d| downloaders.register(d));
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(Arc::clone(&fake) as _);
    extra.uploaders.into_iter().for_each(|u| uploaders.register(u));
    let mut cloners = Registry::<dyn Cloner>::new([]);
    extra.cloners.into_iter().for_each(|c| cloners.register(c));
    let mut search = Registry::<dyn Search>::new([]);
    extra.search.into_iter().for_each(|s| search.register(s));
    let mut remotes = Registry::<dyn Remote>::new([]);
    extra.remotes.into_iter().for_each(|r| remotes.register(r));
    let core = Core::new(Parts {
        store: Arc::clone(&store),
        auth: Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::clone(&clock) as _),
        config,
        gates: Gates::new(hooks),
        resolvers: crate::registry::Registry::new([]),
        downloaders,
        uploaders,
        cloners,
        search,
        remotes,
        accounts: Registry::new([]),
        seedr_links: None,
        pipeline: Pipeline::new(vec![fake], Arc::new(NoAdvisor)),
        media: crate::core::Media {
            thumbnailer: Some(Arc::new(rmlx_testkit::FakeThumbnailer::default())),
            prober: Some(Arc::new(rmlx_testkit::FakeProber::default())),
        },
        events: Arc::new(Events::new(64)),
        prompt_timeout: Duration::from_secs(60),
        downloads: dir.path().join("downloads"),
        clock: Arc::clone(&clock) as _,
    })
    .unwrap();
    Setup { _dir: dir, store, core, clock, gate, downloads, jobs }
}

pub(super) fn start() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_700_000_000)
}

pub(super) fn actor(user: UserId) -> Actor {
    Actor { user, surface: Surface::Api }
}

pub(super) fn spec(owner: UserId) -> TaskSpec {
    TaskSpec {
        owner,
        origin: Origin::Api { token: 1 },
        source: Source::Magnet("magnet:?xt=urn:btih:abc".into()),
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    }
}

pub(super) async fn downloading(s: &Setup, count: usize) {
    let wait = async {
        while s.downloads.load(SeqCst) < count {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await.expect("downloads start");
}

#[tokio::test]
async fn shutdown_keeps_the_running_tasks_for_the_next_start() {
    let s = setup().await;
    let torrent = TaskSpec { source: Source::TorrentFile(vec![1; 4096]), ..spec(USER) };
    let id = s.core.submit(&actor(USER), None, torrent).await.unwrap();
    downloading(&s, 1).await;
    let folder = s.core.tasks.lock().live[&id].ctx.folder.clone();
    let stopped = s.core.stop_tasks();
    let refused = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap_err();
    assert_eq!(refused.key(), "core.closing");
    let stop = async { stopped };
    shut_down(stop, &*s.store, &s.core.tasks.events, &Daemons::default(), SHUTDOWN_LIMIT).await.unwrap();
    let ended = async {
        while !s.core.tasks.lock().live.is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), ended).await.unwrap();
    assert!(folder.is_dir(), "the driver left the folder for the next start");

    let reopened = rmlx_store::open(s._dir.path(), None, "rmlx").await.unwrap();
    let kept = reopened.load::<StoredTask>(id).await.unwrap().unwrap();
    assert_eq!((kept.state, kept.spec.source), (State::Downloading, Source::TorrentFile(vec![])));
}

#[test]
fn every_door_key_renders() {
    let i18n = I18n::embedded().unwrap();
    let config = |e| CoreError::Config(e);
    for error in [
        CoreError::NoTask,
        CoreError::Closing,
        CoreError::UnknownOp("x"),
        config(ConfigError::Unknown(String::new())),
        config(ConfigError::Locked(String::new())),
        config(ConfigError::Invalid(SchemaError::Unknown(String::new()))),
    ] {
        assert!(i18n.text("en", error.key(), &[]).is_ok(), "{}", error.key());
    }
}

struct Held {
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl GateHook for Held {
    async fn check(&self, _: &TaskSpec, _: Role) -> Result<(), Refusal> {
        self.entered.notify_one();
        self.release.notified().await;
        Ok(())
    }
}

#[tokio::test]
async fn allow_ops_needs_the_role_of_one_of_the_operations() {
    let s = setup().await;
    assert_eq!(s.core.allow_ops(&actor(USER), None, &["list_tasks"]).await.unwrap(), Role::User);
    assert!(s.core.allow_ops(&actor(STRANGER), None, &["list_tasks"]).await.is_err());
    assert!(s.core.allow_ops(&actor(USER), None, &["authorize_user", "authorize_chat"]).await.is_err());
    assert_eq!(s.core.allow_ops(&actor(SUDO), None, &["authorize_user"]).await.unwrap(), Role::Sudo);
    assert!(matches!(s.core.allow_ops(&actor(OWNER), None, &["nope"]).await, Err(CoreError::UnknownOp(_))));
}

#[tokio::test]
async fn allow_role_needs_at_least_the_named_role() {
    let s = setup().await;
    assert_eq!(s.core.allow_role(&actor(USER), None, Role::User, "imdb").await.unwrap(), Role::User);
    assert!(s.core.allow_role(&actor(USER), None, Role::Sudo, "imdb").await.is_err());
    assert!(s.core.allow_role(&actor(STRANGER), None, Role::User, "imdb").await.is_err());
    assert_eq!(s.core.allow_role(&actor(OWNER), None, Role::Sudo, "imdb").await.unwrap(), Role::Owner);
    assert!(!s.core.has_role(&actor(USER), None, Role::Sudo).await, "a probe");
    let log = s.store.load_all::<rmlx_store::AuditEntry>().await.unwrap();
    let shown: Vec<_> = log.iter().map(|e| (e.actor, e.action.as_str(), e.result.as_str())).collect();
    assert_eq!(shown, [(USER, "imdb", "refused")], "only the user's want of a role");
}

#[tokio::test]
async fn a_submit_still_in_its_hooks_when_shutdown_starts_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    let (entered, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let hook = Arc::new(Held { entered: Arc::clone(&entered), release: Arc::clone(&release) });
    let s = setup_on(dir, store, "", vec![hook], Extra::default()).await;
    let user = actor(USER);
    let submit = s.core.submit(&user, None, spec(USER));
    let stop = async {
        entered.notified().await;
        let stopped = s.core.stop_tasks();
        release.notify_one();
        stopped
    };
    let (submitted, stopped) = tokio::join!(submit, stop);
    assert!(stopped.is_empty());
    assert_eq!(submitted.unwrap_err().key(), "core.closing");
    assert!(s.core.tasks.lock().live.is_empty());
}

#[tokio::test]
async fn a_clone_needs_a_cloner_and_seedr_no_downloader_at_submit() {
    let s = setup_with("DISABLE_SEEDR = false").await;
    let clone = TaskSpec { engine: EngineHint::Clone, ..spec(USER) };
    assert_eq!(s.core.submit(&actor(USER), None, clone).await.unwrap_err().key(), "registry.none_accepts");
    let seedr = TaskSpec { engine: EngineHint::Named("seedr".into()), ..spec(USER) };
    assert!(s.core.submit(&actor(USER), None, seedr).await.is_ok());
}

async fn search_setup(toml: &str, fake: rmlx_testkit::FakeSearch) -> (Setup, Arc<rmlx_testkit::FakeSearch>) {
    let fake = Arc::new(fake);
    let extra = Extra { search: vec![Arc::clone(&fake) as _], ..Extra::default() };
    let s = setup_extra(toml, extra).await;
    (s, fake)
}

fn query(kind: SearchKind) -> Query {
    Query { text: "ubuntu".into(), kind, site: None, limit: 0, mode: QueryMode::Search }
}

#[tokio::test]
async fn a_search_goes_to_the_provider_with_the_limit() {
    let (s, fake) = search_setup("SEARCH_LIMIT = 7", rmlx_testkit::FakeSearch::default()).await;
    let hits = s.core.search(&actor(USER), None, None, query(SearchKind::Torrent)).await.unwrap();
    let names: Vec<_> = hits.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["ubuntu 0", "ubuntu 1", "ubuntu 2", "ubuntu 3", "ubuntu 4", "ubuntu 5", "ubuntu 6"]);
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.last().map(|q| q.limit), Some(7));
}

#[tokio::test]
async fn disable_search_refuses_both_calls() {
    let (s, _) = search_setup("DISABLE_SEARCH = true", rmlx_testkit::FakeSearch::default()).await;
    let user = actor(USER);
    let refused = s.core.search(&user, None, None, query(SearchKind::Torrent)).await.unwrap_err();
    assert_eq!(refused.key(), "gate.search_disabled");
    assert_eq!(s.core.search_sites(&user, None, SearchKind::Torrent).await.unwrap_err().key(), "gate.search_disabled");
}

#[tokio::test]
async fn sites_list_each_provider_of_the_kind() {
    let fake = rmlx_testkit::FakeSearch::new(vec![SearchKind::Torrent], vec!["piratebay".into()]);
    let (s, _) = search_setup("", fake).await;
    let user = actor(USER);
    assert_eq!(
        s.core.search_sites(&user, None, SearchKind::Torrent).await.unwrap(),
        [("fake-search".to_owned(), vec!["piratebay".to_owned()])]
    );
    assert_eq!(s.core.search_sites(&user, None, SearchKind::Nzb).await.unwrap(), []);
}

async fn remote_setup(fake: rmlx_testkit::FakeRemote) -> (Setup, Arc<rmlx_testkit::FakeRemote>) {
    let fake = Arc::new(fake);
    let extra = Extra { remotes: vec![Arc::clone(&fake) as _], ..Extra::default() };
    let s = setup_extra("", extra).await;
    (s, fake)
}

fn remote(entries: Vec<Entry>) -> rmlx_testkit::FakeRemote {
    rmlx_testkit::FakeRemote { count: Count::default(), entries, deleted: Mutex::new(Vec::new()) }
}

fn entry(id: &str) -> Entry {
    Entry { name: id.into(), id: id.into(), folder: false, size: Some(1), mime: None }
}

#[tokio::test]
async fn a_users_count_of_the_owners_drive_is_refused_and_of_their_own_passes() {
    let count = Count { name: "folder".into(), size: 10, mime: None, files: 2, folders: 1 };
    let (s, _) = remote_setup(rmlx_testkit::FakeRemote { count: count.clone(), ..remote(Vec::new()) }).await;
    let user = actor(USER);
    let refused = s.core.remote_count(&user, None, RemoteRef::Drive("tp:abc".into())).await.unwrap_err();
    assert_eq!(refused.key(), "gate.owner_cloud");
    assert_eq!(s.core.remote_count(&user, None, RemoteRef::Drive("mtp:abc".into())).await.unwrap(), count);
    assert_eq!(s.core.remote_count(&actor(SUDO), None, RemoteRef::Drive("tp:abc".into())).await.unwrap(), count);
}

#[tokio::test]
async fn a_users_search_of_the_owners_drives_is_refused() {
    let (s, _) = remote_setup(remote(vec![entry("mtp:1")])).await;
    let user = actor(USER);
    let query = |drive: &str| RemoteQuery {
        text: "ubuntu".into(),
        kind: EntryKind::Both,
        recursive: false,
        drive: drive.into(),
    };
    let refused = s.core.remote_search(&user, None, query("0AbCdEfGhIjKlMnOpQr")).await.unwrap_err();
    assert_eq!(refused.key(), "gate.owner_cloud");
    assert_eq!(s.core.remote_search(&user, None, query("mtp:root")).await.unwrap(), [entry("mtp:1")]);
}

#[tokio::test]
async fn a_users_gdclean_deletes_their_own_entry_and_never_the_owners() {
    let (s, fake) = remote_setup(remote(Vec::new())).await;
    let user = actor(USER);
    let refused = s.core.remote_clean(&user, None, RemoteRef::Drive("tp:b".into())).await.unwrap_err();
    assert_eq!(refused.key(), "gate.owner_cloud");
    s.core.remote_clean(&user, None, RemoteRef::Drive("mtp:a".into())).await.unwrap();
    assert_eq!(*fake.deleted.lock().unwrap(), [RemoteRef::Drive("mtp:a".into())]);
}

#[tokio::test]
async fn a_users_clone_from_the_owners_remote_is_refused_at_submit() {
    let cloner = Arc::new(rmlx_testkit::FakeCloner::new("fake-cloner", Ok(Uploaded::default())));
    let extra = Extra { cloners: vec![Arc::clone(&cloner) as _], ..Extra::default() };
    let s = setup_extra("", extra).await;
    let clone = TaskSpec { engine: EngineHint::Clone, source: Source::GDriveId("abc".into()), ..spec(USER) };
    assert_eq!(s.core.submit(&actor(USER), None, clone).await.unwrap_err().key(), "gate.owner_cloud");
    assert_eq!(cloner.calls.load(SeqCst), 0, "the clone never ran");
}

#[tokio::test]
async fn streams_switched_off_are_neither_made_nor_served_but_store_links_open() {
    for off in [false, true] {
        let s = setup_with(&format!("DISABLE_STREAM = {off}")).await;
        let message = MsgRef { chat: -1001, message: 7 };
        let token = s.core.store_link(message).await.unwrap();
        assert_eq!(s.core.stored_message(&token).await.unwrap(), Some(message));
        assert_eq!(s.core.stream_resolve(&token).await.unwrap().is_none(), off);
        let owner = actor(OWNER);
        let minted = s.core.stream_mint(&owner, None, message, Mint::default()).await;
        let listed = s.core.playlist_add(&owner, None, NewPlaylist::default()).await;
        for result in [minted.map(drop), listed.map(drop)] {
            assert_eq!(result.map_err(|e| e.key().to_owned()).err(), off.then(|| "gate.stream_disabled".to_owned()));
        }
    }
}

struct QbitSearch;

impl Provider for QbitSearch {
    fn id(&self) -> &str {
        "qbittorrent"
    }
}

#[async_trait]
impl Search for QbitSearch {
    fn kinds(&self) -> &[SearchKind] {
        &[SearchKind::Torrent]
    }

    async fn search(&self, _: Query) -> Result<Vec<Hit>, TaskError> {
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn torrents_switched_off_take_qbittorrent_search_with_them() {
    for off in [false, true] {
        let extra = Extra { search: vec![Arc::new(QbitSearch) as _], ..Extra::default() };
        let s = setup_extra(&format!("DISABLE_TORRENTS = {off}"), extra).await;
        let s_actor = actor(USER);
        let found = |name| s.core.search(&s_actor, None, name, query(SearchKind::Torrent));
        let named = found(Some("qbittorrent")).await.map_err(|e| e.key().to_owned()).err();
        assert_eq!(named, off.then(|| "gate.torrents_disabled".to_owned()));
        assert_eq!(found(None).await.is_err(), off);
        let sites = s.core.search_sites(&s_actor, None, SearchKind::Torrent).await.unwrap();
        assert_eq!(sites.is_empty(), off);
    }
}

#[tokio::test]
async fn a_task_cut_off_by_a_restart_keeps_what_it_was_counted_for() {
    let s = setup_with("DAILY_TASK_LIMIT = 1\nDAILY_MIRROR_LIMIT = 3").await;
    let big = TaskSpec { source: Source::Magnet("big".into()), ..spec(USER) };
    let id = s.core.submit(&actor(USER), None, big).await.unwrap();
    let stored = async {
        loop {
            match s.store.load::<StoredTask>(id).await.unwrap() {
                Some(task) if task.paid > 0 => break task,
                _ => tokio::time::sleep(Duration::from_millis(5)).await,
            }
        }
    };
    let task = tokio::time::timeout(Duration::from_secs(10), stored).await.expect("a crash keeps it");
    assert_eq!(s.core.stop_tasks()[0].paid, 2 << 30);
    let Setup { _dir: dir, store, core, .. } = s;
    drop(core);
    let s = setup_on(dir, store, "DAILY_TASK_LIMIT = 1\nDAILY_MIRROR_LIMIT = 3", Vec::new(), Extra::default()).await;
    let id = s.core.resume(&actor(USER), None, &task).await.unwrap();
    downloading(&s, 1).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let used = s.core.used_today(USER).await.unwrap();
    assert!(s.core.task(id).is_some(), "not refused by its own bytes");
    assert_eq!((used.tasks, used.mirrored), (1, 2 << 30));
}
