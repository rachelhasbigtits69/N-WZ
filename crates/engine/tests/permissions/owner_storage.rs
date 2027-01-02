//! Tests that the owner's Drive, remotes and Telegram session, and other users' feeds, are reachable only by the
//! allowed roles.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rmlx_engine::access::borrowed;
use rmlx_engine::core::rss::ops::Change;
use rmlx_store::{RssFeed, Store};
use rmlx_testkit::{FakeCloner, FakeRemote};
use rmlx_types::{
    Count, EngineHint, EntryKind, RemoteQuery, RemoteRef, Secret, Source, TaskSpec, Uploaded, UserId, settings,
};

use super::*;

const SUDO: UserId = UserId(2);
const USER: UserId = UserId(3);

struct Bot {
    _dir: tempfile::TempDir,
    store: Arc<dyn Store>,
    core: Core,
}

async fn bot() -> Bot {
    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    for (id, sudo) in [(SUDO, true), (USER, false)] {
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
    let feed = RssFeed {
        user: TARGET,
        title: "theirs".into(),
        link: Secret::new("https://feeds.example/rss"),
        last_link: None,
        last_title: None,
        include: Vec::new(),
        exclude: Vec::new(),
        paused: false,
        command: None,
        sensitive: false,
        tag: None,
    };
    store.save(&feed).await.unwrap();
    store.save(&Identity { id: "telegram:20".into(), user: TARGET }).await.unwrap();
    store.save(&Identity { id: "telegram:101".into(), user: OWNER }).await.unwrap();
    let env = HashMap::from([("OWNER_ID".to_owned(), "101".to_owned())]);
    let config = Arc::new(Config::load(Arc::clone(&store), settings(), "", &env).await.unwrap());
    let mut remotes = Registry::<dyn rmlx_types::Remote>::new([]);
    let remote = FakeRemote { count: Count::default(), entries: Vec::new(), deleted: Mutex::new(Vec::new()) };
    remotes.register(Arc::new(remote));
    let mut cloners = Registry::<dyn rmlx_types::Cloner>::new([]);
    cloners.register(Arc::new(FakeCloner::new("fake-cloner", Ok(Uploaded::default()))));
    let core = Core::new(Parts {
        store: Arc::clone(&store),
        auth: Auth::new(Arc::clone(&store), config.clone() as Arc<dyn Settings>, Arc::new(SystemClock)),
        config,
        gates: Gates::new(vec![]),
        resolvers: Registry::new([]),
        downloaders: Registry::new([]),
        uploaders: Registry::new([]),
        cloners,
        search: Registry::new([]),
        remotes,
        accounts: Registry::new([]),
        seedr_links: None,
        pipeline: Pipeline::new(vec![], Arc::new(NoAdvisor)),
        media: rmlx_engine::core::Media::default(),
        events: Arc::new(Events::new(64)),
        prompt_timeout: Duration::from_secs(60),
        downloads: dir.path().join("downloads"),
        clock: Arc::new(SystemClock),
    })
    .unwrap();
    Bot { _dir: dir, store, core }
}

async fn row(b: &Bot, name: &str, who: &Actor, role: Role) -> Result<(), String> {
    let core = &b.core;
    let key = |e: CoreError| e.key().to_owned();
    let drive = || RemoteRef::Drive("tp:0AbCdEf".into());
    let clone = |source| TaskSpec { engine: EngineHint::Clone, source, ..spec(who.user) };
    match name {
        "/count drive" => core.remote_count(who, None, drive()).await.map(drop).map_err(key),
        "/count rclone" => {
            core.remote_count(who, None, RemoteRef::Rclone("gd:Films".into())).await.map(drop).map_err(key)
        }
        "/list" => {
            let query = RemoteQuery { text: "x".into(), kind: EntryKind::Both, recursive: false, drive: "0AbC".into() };
            core.remote_search(who, None, query).await.map(drop).map_err(key)
        }
        "/del" => core.remote_delete(who, None, drive()).await.map_err(key),
        "/gdclean" => core.remote_clean(who, None, drive()).await.map_err(key),
        "/clone drive" => core.submit(who, None, clone(Source::GDriveId("0AbC".into()))).await.map(drop).map_err(key),
        "/clone rclone" => {
            core.submit(who, None, clone(Source::RclonePath("gd:Films".into()))).await.map(drop).map_err(key)
        }
        "owner's session" => {
            let private = TaskSpec {
                source: Source::TgMessage { chat: ChatRef { chat: -1_002_000, thread: None }, message: 5, last: None },
                ..spec(who.user)
            };
            let config = Config::load(Arc::clone(&b.store), settings(), "", &HashMap::new()).await.unwrap();
            let reads = borrowed::authority(&private, role, None, &config).telegram.bot_session;
            if reads { Ok(()) } else { Err("own session only".into()) }
        }
        "/rss pause" => {
            let updated = core.rss_update(who, None, &["theirs".into()], Change::Pause).await.map_err(key)?;
            if updated.done.is_empty() { Err("not found".into()) } else { Ok(()) }
        }
        "/rss AllMyFeeds" => core.rss_theirs(who, None, 20, Change::Pause).await.map(drop).map_err(key),
        other => panic!("no row {other}"),
    }
}

#[tokio::test]
async fn the_owners_storage_and_other_users_feeds_follow_section_21_4() {
    let rows = [
        ("/count drive", "gate.owner_cloud"),
        ("/count rclone", "gate.owner_cloud"),
        ("/list", "gate.owner_cloud"),
        ("/del", "gate.owner_cloud"),
        ("/gdclean", "gate.owner_cloud"),
        ("/clone drive", "gate.owner_cloud"),
        ("/clone rclone", "gate.owner_cloud"),
        ("owner's session", "own session only"),
        ("/rss pause", "not found"),
        ("/rss AllMyFeeds", "auth.sudo_only"),
    ];
    let mut wrong = Vec::new();
    for (name, refused) in rows {
        let callers =
            [(OWNER, Role::Owner, Ok(())), (SUDO, Role::Sudo, Ok(())), (USER, Role::User, Err(refused.into()))];
        for (who, role, expected) in callers {
            let b = bot().await;
            let got = row(&b, name, &actor(who), role).await;
            if got != expected {
                wrong.push(format!("{name} as {who:?}: expected {expected:?}, got {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
