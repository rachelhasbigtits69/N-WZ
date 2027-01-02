//! Eval harness: a real `Core` with fake providers, four users, and an asker who declines cards. `harness`: builds it;
//! `Harness::task`: a live task.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, UNIX_EPOCH};

use async_trait::async_trait;
use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::Gates;
use rmlx_engine::clock::FixedClock;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::{Core, Media, Parts};
use rmlx_engine::registry::Registry;
use rmlx_engine::runtime::events::Events;
use rmlx_engine::runtime::pipeline::{NoAdvisor, Pipeline};
use rmlx_store::{Identity, User};
use rmlx_types::{
    Accept, Actor, Answer, Destination, DownloadJob, Downloaded, Downloader, EngineHint, Event, Hit, Origin, Provider,
    Query, Search, SearchKind, Settings, Source, Surface, TaskCtx, TaskError, TaskId, TaskOptions, TaskSpec, UserId,
    settings,
};
use tempfile::TempDir;

pub const OWNER: UserId = UserId(1);
pub const SUDO: UserId = UserId(2);
pub const USER: UserId = UserId(3);
pub const OTHER: UserId = UserId(4);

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

struct Hits(Vec<Hit>);

impl Provider for Hits {
    fn id(&self) -> &str {
        "hits"
    }
}

#[async_trait]
impl Search for Hits {
    fn kinds(&self) -> &[SearchKind] {
        &[SearchKind::Torrent]
    }

    async fn search(&self, _: Query) -> Result<Vec<Hit>, TaskError> {
        Ok(self.0.clone())
    }
}

pub struct Harness {
    pub core: Arc<Core>,
    pub clock: Arc<FixedClock>,
    pub cards: Arc<AtomicUsize>,
    _dir: TempDir,
}

pub const ORIGIN: Origin = Origin::Api { token: 1 };

pub const fn actor(user: UserId) -> Actor {
    Actor { user, surface: Surface::Telegram }
}

pub async fn harness(toml: &str, hits: Vec<Hit>) -> Harness {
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
    store.save(&Identity { id: "telegram:101".into(), user: OWNER }).await.unwrap();
    let env = HashMap::from([("OWNER_ID".to_owned(), "101".to_owned())]);
    let config = Arc::new(Config::load(Arc::clone(&store), settings(), toml, &env).await.unwrap());
    let clock = Arc::new(FixedClock::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000)));
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::new(Stalls));
    let mut search = Registry::<dyn Search>::new([]);
    search.register(Arc::new(Hits(hits)));
    let core = Core::new(Parts {
        store: Arc::clone(&store),
        auth: Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::clone(&clock) as _),
        config,
        gates: Gates::new(vec![]),
        resolvers: Registry::new([]),
        downloaders,
        uploaders: Registry::new([]),
        cloners: Registry::new([]),
        search,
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
    let core = Arc::new(core);
    let cards = Arc::new(AtomicUsize::new(0));
    let (seen, asker, mut events) = (Arc::clone(&cards), Arc::clone(&core), core.events());
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            if let Event::UserPrompt { user, id, .. } = &*event {
                seen.fetch_add(1, SeqCst);
                let me = Actor { user: *user, surface: Surface::Telegram };
                asker.answer(&me, None, *id, Answer::Confirmed(false)).await.unwrap();
            }
        }
    });
    Harness { core, clock, cards, _dir: dir }
}

impl Harness {
    pub async fn task(&self, user: UserId, name: &str) -> TaskId {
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
