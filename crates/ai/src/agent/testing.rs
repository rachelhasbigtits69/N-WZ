//! Agent test harness: a real `Core` on a temporary store with an owner, a Sudo user and two users. `harness`: builds
//! it from TOML; `Harness::set`: a user's setting; `Harness::task`: a live task.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::Gates;
use rmlx_engine::clock::FixedClock;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::{Core, Media, Parts};
use rmlx_engine::registry::Registry;
use rmlx_engine::runtime::events::Events;
use rmlx_engine::runtime::pipeline::{NoAdvisor, Pipeline};
use rmlx_store::{Identity, Store, User};
use rmlx_types::{
    Accept, Actor, Destination, DownloadJob, Downloaded, Downloader, EngineHint, OptionValue, Origin, Provider,
    Settings, Source, Surface, TaskCtx, TaskError, TaskId, TaskOptions, TaskSpec, UserId, settings,
};
use tempfile::TempDir;

pub(crate) const SUDO: UserId = UserId(2);
pub(crate) const USER: UserId = UserId(3);
pub(crate) const OTHER: UserId = UserId(4);

struct Stalls;

impl Provider for Stalls {
    fn id(&self) -> &str {
        "stalls"
    }
}

#[async_trait]
impl Downloader for Stalls {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, _: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }
}

pub(crate) struct Harness {
    pub(crate) core: Arc<Core>,
    pub(crate) store: Arc<dyn Store>,
    pub(crate) clock: Arc<FixedClock>,
    _dir: TempDir,
}

pub(crate) async fn harness(toml: &str) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    for (id, sudo) in [(SUDO, true), (USER, false), (OTHER, false)] {
        let user = User {
            id,
            authorized: !sudo,
            sudo,
            web: !sudo,
            blacklist: None,
            settings: BTreeMap::new(),
            session: None,
            verified: None,
        };
        store.save(&user).await.unwrap();
    }
    store.save(&Identity { id: "telegram:101".into(), user: UserId(1) }).await.unwrap();
    let env = HashMap::from([("OWNER_ID".to_owned(), "101".to_owned())]);
    let config = Arc::new(Config::load(Arc::clone(&store), settings(), toml, &env).await.unwrap());
    let clock = Arc::new(FixedClock::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000)));
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::new(Stalls));
    let core = Core::new(Parts {
        store: Arc::clone(&store),
        auth: Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::clone(&clock) as _),
        config,
        gates: Gates::new(vec![]),
        resolvers: Registry::new([]),
        downloaders,
        uploaders: Registry::new([]),
        cloners: Registry::new([]),
        search: Registry::new([]),
        remotes: Registry::new([]),
        accounts: Registry::new([]),
        seedr_links: None,
        pipeline: Pipeline::new(vec![], Arc::new(NoAdvisor)),
        media: Media::default(),
        events: Arc::new(Events::new(256)),
        prompt_timeout: Duration::from_secs(60),
        downloads: dir.path().join("downloads"),
        clock: Arc::clone(&clock) as _,
    })
    .unwrap();
    Harness { core: Arc::new(core), store, clock, _dir: dir }
}

pub(crate) const fn actor(user: UserId) -> Actor {
    Actor { user, surface: Surface::Telegram }
}

pub(crate) const ORIGIN: Origin = Origin::Api { token: 1 };

impl Harness {
    pub(crate) fn now(&self) -> SystemTime {
        rmlx_engine::clock::Clock::now(&*self.clock)
    }

    pub(crate) async fn set(&self, user: UserId, key: &str, value: OptionValue) {
        self.core.set_user_setting(&actor(user), None, key, Some(value)).await.unwrap();
    }

    pub(crate) async fn task(&self, user: UserId, name: &str) -> TaskId {
        let spec = TaskSpec {
            owner: user,
            origin: ORIGIN,
            source: Source::Magnet("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions { name: Some(name.into()), ..TaskOptions::default() },
            dest: Destination::Mega,
        };
        self.core.submit(&actor(user), None, spec).await.unwrap()
    }
}
