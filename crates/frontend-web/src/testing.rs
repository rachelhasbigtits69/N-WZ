//! Test harness: a `Web` over a real core and temporary store. `Harness::new`, `with_downloaders`, `with`: build it
//! from config and providers; `actor`: a Telegram user's caller; `send`: one request through the whole router.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::http::{Request, Response};
use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::Gates;
use rmlx_engine::clock::FixedClock;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::{Core, Media, Parts};
use rmlx_engine::registry::Registry;
use rmlx_engine::runtime::events::Events;
use rmlx_engine::runtime::pipeline::{NoAdvisor, Pipeline};
use rmlx_types::{Actor, Downloader, Plugins, Settings, Surface, Uploader, settings};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::state::Web;

pub const OWNER: i64 = 101;
pub const BOT_TOKEN: &str = "123456:test-token";
pub const TEST_TIME: Duration = Duration::from_secs(1_700_000_000);
pub const OWNER_INIT_DATA: &str = "query_id=AAHdF6IQAAAAAN0XohDhrOrc&user=%7B%22id%22%3A101%2C%22first_name%22%3A%22Owner%22%2C%22username%22%3A%22owner%22%7D&auth_date=1699996400&hash=ae06b88852bfa066b299a5e8aa79700568ef7afa6862239adb3b1227e75c3780";

#[derive(Debug)]
pub struct Harness {
    pub web: Web,
    pub clock: Arc<FixedClock>,
    _dir: TempDir,
}

impl Harness {
    pub async fn new(config: &str) -> Self {
        Self::with_downloaders(config, Registry::new([])).await
    }

    pub async fn with_downloaders(config: &str, downloaders: Registry<dyn Downloader>) -> Self {
        Self::with(config, downloaders, Registry::new([]), None).await
    }

    pub async fn with(
        config: &str,
        downloaders: Registry<dyn Downloader>,
        uploaders: Registry<dyn Uploader>,
        plugins: Option<Arc<dyn Plugins>>,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        let env =
            HashMap::from([("OWNER_ID".to_owned(), OWNER.to_string()), ("BOT_TOKEN".to_owned(), BOT_TOKEN.to_owned())]);
        let config = Arc::new(Config::load(Arc::clone(&store), settings(), config, &env).await.unwrap());
        let clock = Arc::new(FixedClock::new(SystemTime::UNIX_EPOCH + TEST_TIME));
        let core = Core::new(Parts {
            store: Arc::clone(&store),
            auth: Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::clone(&clock) as _),
            config: Arc::clone(&config),
            gates: Gates::new(vec![]),
            resolvers: Registry::new([]),
            downloaders,
            uploaders,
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
        let core = match plugins {
            Some(plugins) => core.with_plugins(plugins),
            None => core,
        };
        let web = Web::new(Arc::new(core), Arc::clone(&clock) as _, "RMLX");
        Self { web, clock, _dir: dir }
    }

    pub async fn actor(&self, telegram: i64, surface: Surface) -> Actor {
        Actor { user: self.web.core.identify(telegram).await.unwrap(), surface }
    }

    pub async fn send(&self, request: Request<Body>) -> Response<Body> {
        crate::router::router(self.web.clone()).oneshot(request).await.unwrap()
    }
}
