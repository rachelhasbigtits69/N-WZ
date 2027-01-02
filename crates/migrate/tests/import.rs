//! Tests importing both synthetic WZML-X databases end to end, including dry runs, stopped imports and later adoption.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use bson::{Bson, doc};
use rmlx_engine::config::settings::Config;
use rmlx_engine::crypto::sealed;
use rmlx_engine::runtime::lifecycle::recover;
use rmlx_migrate::{Imported, Job, Wzmlx, adopt, dry_run, import, wanted};
use rmlx_store::{
    Blacklist, Chat, Collection, Identity, Legacy, Mode, Playlist, RssFeed, Setting, Store, StoreError, Stream,
    StreamIndex, User, Verified,
};
use rmlx_types::{
    Kind, MsgRef, OptionValue, Scope, Sensitivity, SettingSpec, Settings,
    py_literal::{self, PyValue},
    settings,
};
use serde_json::Value;

const BOT: &str = "7000000001";
const FIXTURES: [(&str, &str); 2] = [("wzmlx-partitioned.json", "-100777"), ("wzmlx-bot-id.json", "-100888")];

#[cfg(test)]
mod support {
    use super::*;

    pub fn fixture(name: &str) -> Wzmlx {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
        Wzmlx::from_fixture(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    pub async fn store(dir: &Path) -> Arc<dyn Store> {
        rmlx_store::open(dir, None, "rmlx").await.unwrap()
    }

    pub fn job(env: &HashMap<String, String>) -> Job<'_> {
        Job { bot: BOT, toml: None, env, force: false }
    }

    pub async fn user(store: &dyn Store, telegram: i64) -> User {
        let identity = store.load::<Identity>(format!("telegram:{telegram}")).await.unwrap().unwrap();
        store.load::<User>(identity.user.0).await.unwrap().unwrap()
    }

    pub async fn legacy(store: &dyn Store, key: &str) -> bson::Document {
        let record = store.load::<Legacy>(key).await.unwrap().unwrap_or_else(|| panic!("no legacy {key}"));
        let Bson::Document(doc) = Bson::try_from(serde_json::from_str::<Value>(&record.keys).unwrap()).unwrap() else {
            panic!()
        };
        doc
    }

    #[derive(Debug)]
    pub struct Failing {
        pub inner: Arc<dyn Store>,
        pub left: AtomicUsize,
    }

    impl Failing {
        fn write(&self) -> Result<(), StoreError> {
            let left = self.left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
            left.map(drop).map_err(|_| StoreError::Closed)
        }
    }

    #[async_trait]
    impl Store for Failing {
        async fn get(&self, collection: Collection, key: &str) -> Result<Option<Value>, StoreError> {
            self.inner.get(collection, key).await
        }
        async fn list(&self, collection: Collection) -> Result<Vec<(String, Value)>, StoreError> {
            self.inner.list(collection).await
        }
        async fn put(&self, collection: Collection, key: &str, doc: &Value) -> Result<(), StoreError> {
            self.write()?;
            self.inner.put(collection, key, doc).await
        }
        async fn delete(&self, collection: Collection, key: &str) -> Result<(), StoreError> {
            self.inner.delete(collection, key).await
        }
        async fn put_file(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, StoreError> {
            self.write()?;
            self.inner.put_file(name, bytes).await
        }
        async fn file(&self, name: &str) -> Result<Option<PathBuf>, StoreError> {
            self.inner.file(name).await
        }
        async fn delete_file(&self, name: &str) -> Result<(), StoreError> {
            self.inner.delete_file(name).await
        }
        fn mode(&self) -> Mode {
            self.inner.mode()
        }
        async fn close(&self) {}
    }

    pub async fn sizes(store: &dyn Store) -> Vec<usize> {
        let mut sizes = Vec::new();
        for collection in Collection::ALL {
            sizes.push(store.list(collection).await.unwrap().len());
        }
        sizes
    }
}

use support::{Failing, fixture, job, legacy, sizes, store, user};

#[tokio::test]
async fn each_fixture_imports() {
    let env = HashMap::new();
    for (name, log_chat) in FIXTURES {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path()).await;
        let wzmlx = fixture(name);
        let Imported { report, config_toml } = import(&wzmlx, Arc::clone(&store), &job(&env)).await.unwrap().unwrap();
        let toml = config_toml.unwrap();
        let shown = report.to_string();

        let setting = |key: &'static str| {
            let store = Arc::clone(&store);
            async move { store.load::<Setting>(key).await.unwrap().map(|s| s.value) }
        };
        assert_eq!(setting("STATUS_LIMIT").await, Some(OptionValue::Int(6)), "{name}");
        assert!(toml.contains("STATUS_LIMIT = 4") && toml.contains("QUEUE_ALL = 3"), "{name}: {toml}");
        assert_eq!(setting("QUEUE_ALL").await, None, "{name}");
        assert_eq!(setting("USER_MAX_TASKS").await, None, "{name}");
        for key in ["OWNER_ID", "BOT_TOKEN", "DATABASE_URL", "ENABLE_SHELL"] {
            assert!(!toml.contains(key), "{name}: {key} in config.toml");
            assert_eq!(setting(key).await, None, "{name}: {key}");
        }
        assert!(matches!(setting("ARIA2C_OPTIONS").await, Some(OptionValue::List(o)) if o.len() == 3), "{name}");
        let config = Config::load(Arc::clone(&store), settings(), &toml, &env).await.unwrap();
        assert_eq!(config.get("LEECH_LOG_CHAT"), Some(OptionValue::Str(log_chat.into())), "{name}");
        assert_eq!(config.get("STATUS_LIMIT"), Some(OptionValue::Int(6)), "{name}");
        assert_eq!(config.get("MEM_BUDGET"), Some(OptionValue::Int(256)), "{name}");
        assert_eq!(config.get("MEM_DEEP_STATS"), Some(OptionValue::Bool(true)), "{name}");
        assert_eq!(
            config.get("MEGA_PASSWORD"),
            Some(OptionValue::Str("hunter2".into())),
            "{name}: the bot's Mega password"
        );
        assert_eq!(config.get("AUTHOR_NAME"), Some(OptionValue::Str("Fixture".into())), "{name}");
        assert!(!shown.contains("hunter2"), "{name}: a secret value in the report");
        for key in [
            "ALLDEBRID_API_KEY",
            "ALLDEBRID_NO_SEED_TIMEOUT",
            "DEBRID_LINK_API",
            "FILELION_API",
            "STREAMWISH_API",
            "INSTADL_API",
            "IMDB_TEMPLATE",
        ] {
            assert!(
                shown.lines().any(|l| l.contains(key) && l.contains("plugin")),
                "{name}: {key} has no reason in the report"
            );
        }

        let file = |name: &'static str| {
            let store = Arc::clone(&store);
            async move { store.file(name).await.unwrap().map(|path| std::fs::read(path).unwrap()) }
        };
        assert_eq!(file("accounts.zip").await.as_deref(), Some(&b"PK\x03\x04 accounts"[..]), "{name}");
        assert_eq!(file(".netrc").await.as_deref(), Some(&b"machine example.com login me password pw\n"[..]));
        assert_eq!(file("SABnzbd.ini").await, None, "{name}: read into USENET_SERVERS and SABNZBD_OPTIONS instead");
        assert_eq!(file("config.py").await, None);

        let Some(OptionValue::Str(text)) = setting("USENET_SERVERS").await else { panic!("{name}") };
        assert!(matches!(py_literal::parse(&text), Ok(PyValue::List(servers)) if servers.len() == 2), "{name}: {text}");
        assert_eq!(
            text,
            "[{'name': 'main', 'host': 'news.example.com', 'port': 563, 'username': 'u', 'password': 's3cretpw', \
             'connections': 8}, {'name': 'backup', 'host': 'news2.example.com', 'port': 119}]",
            "{name}"
        );
        assert_eq!(
            setting("SABNZBD_OPTIONS").await,
            Some(OptionValue::List(vec![
                OptionValue::Str("bandwidth_max=50M".into()),
                OptionValue::Str("direct_unpack=0".into())
            ])),
            "{name}"
        );
        assert!(shown.contains("script_dir") && shown.contains("api_key"), "{name}: {shown}");
        assert!(shown.contains("empty"), "{name}: {shown}");
        assert!(!shown.contains("s3cretpw") && !shown.contains("abc"), "{name}: a password or key value");

        let sudo = user(&*store, 6000000002).await;
        assert!(sudo.sudo && !sudo.authorized, "{name}");
        let thumbnail = store.file(&format!("thumbnails/{}.jpg", sudo.id.0)).await.unwrap().unwrap();
        assert_eq!(std::fs::read(thumbnail).unwrap(), b"\xff\xd8\xff\xe0 thumbnail of 6000000002");
        assert!(sudo.settings.contains_key("YT_DLP_OPTIONS"), "{name}");
        assert_eq!(sudo.settings.get("LEECH_PREFIX"), Some(&OptionValue::Str("@me".into())), "{name}");
        assert_eq!(sudo.settings.get("YT_DESP"), Some(&OptionValue::Str("Sudo's uploads".into())), "{name}");
        assert_eq!(user(&*store, 6000000003).await.settings.get("DEFAULT_LANG"), Some(&OptionValue::Str("bn".into())));
        assert_eq!(user(&*store, 6000000004).await.blacklist, Some(Blacklist::Until(1893456000)), "{name}");
        assert_eq!(user(&*store, 6000000005).await.blacklist, Some(Blacklist::Forever), "{name}");
        assert_eq!(user(&*store, 6000000006).await.verified, Some(Verified::Until(1765000000 + 3600)), "{name}");
        assert_eq!(user(&*store, 6000000007).await.verified, Some(Verified::Login), "{name}");
        assert_eq!(user(&*store, 6000000008).await.verified, None, "{name}: a pending token isn't kept");
        let session = user(&*store, 6000000008).await.settings.remove("USER_SESSION");
        let Some(OptionValue::Str(session)) = session else { panic!("{name}: {session:?}") };
        let aad = sealed::session_aad(6000000008);
        let (session, _) =
            sealed::open("correct horse battery", &aad, &serde_json::from_str(&session).unwrap()).await.unwrap();
        assert_eq!(session.expose(), "1BVtsOK8Bu5-session-string", "{name}");
        let dump = user(&*store, 6000000009).await.settings;
        let chats = OptionValue::Str(r#"{"Default": "-100123456789"}"#.into());
        assert_eq!(dump.get("LEECH_DUMP_CHATS"), Some(&chats), "{name}: from `ldump`");
        assert_eq!(store.load::<Legacy>("users/6000000009").await.unwrap(), None, "{name}: METADATA_CMDS dropped");
        for key in ["-1001000000001:3", "-1001000000001:7", "-1001000000002"] {
            assert!(store.load::<Chat>(key).await.unwrap().is_some_and(|c| c.authorized), "{name}: {key}");
        }
        assert_eq!(store.load::<Chat>("-1001000000001").await.unwrap(), None, "{name}: topics only");
        assert_eq!(store.load::<Identity>("telegram:6000000099").await.unwrap(), None, "{name}: another bot's");
        assert_eq!(store.list(Collection::PmUsers).await.unwrap().len(), 2, "{name}");

        let downloads = dir.path().join("downloads");
        assert_eq!(recover(&*store, dir.path(), &downloads).await.unwrap().len(), 2, "{name}");
        assert_eq!(legacy(&*store, "streams/stream-token-two").await.get_str("pl"), Ok("playlist-token"));
        assert!(store.load::<Legacy>("rss/6000000002").await.unwrap().is_some(), "{name}");
        assert!(shown.contains("`imdb`"), "{name}: {shown}");
        let plugins = store.list(Collection::Legacy).await.unwrap();
        assert!(!plugins.iter().any(|(key, _)| key.starts_with("plugins/")), "{name}");
    }
}

#[tokio::test]
async fn a_dry_run_writes_nothing_and_a_second_run_is_refused() {
    let env = HashMap::new();
    let dir = tempfile::tempdir().unwrap();
    let wzmlx = fixture(FIXTURES[0].0);
    let report = dry_run(&wzmlx, &job(&env), &dir.path().join("scratch")).await.unwrap().unwrap();
    assert!(report.counted("users") > 0);
    assert!(!dir.path().join("scratch").exists());

    let store = store(&dir.path().join("data")).await;
    assert!(wanted(&*store).await.unwrap(), "an empty database wants an import");
    assert!(import(&wzmlx, Arc::clone(&store), &job(&env)).await.unwrap().is_some());
    assert!(!wanted(&*store).await.unwrap());
    assert!(import(&wzmlx, Arc::clone(&store), &job(&env)).await.unwrap().is_none(), "the marker says done");
    let forced = Job { force: true, ..job(&env) };
    assert!(import(&wzmlx, store, &forced).await.unwrap().is_some());
}

#[tokio::test]
async fn a_stopped_import_is_redone_whole() {
    let env = HashMap::new();
    let wzmlx = fixture(FIXTURES[0].0);
    let whole = tempfile::tempdir().unwrap();
    let whole = store(whole.path()).await;
    import(&wzmlx, Arc::clone(&whole), &job(&env)).await.unwrap();

    let dir = tempfile::tempdir().unwrap();
    let inner = store(dir.path()).await;
    let users_written = 30;
    let failing: Arc<dyn Store> =
        Arc::new(Failing { inner: Arc::clone(&inner), left: AtomicUsize::new(users_written) });
    assert!(import(&wzmlx, failing, &job(&env)).await.is_err());
    assert!(wanted(&*inner).await.unwrap(), "the marker says started");
    import(&wzmlx, Arc::clone(&inner), &job(&env)).await.unwrap().unwrap();
    assert_eq!(sizes(&*inner).await, sizes(&*whole).await);
    assert_eq!(inner.list(Collection::Settings).await.unwrap(), whole.list(Collection::Settings).await.unwrap());
    assert_eq!(inner.list(Collection::Chats).await.unwrap(), whole.list(Collection::Chats).await.unwrap());
}

#[tokio::test]
async fn adopt_maps_what_a_later_phase_declares() {
    let env = HashMap::new();
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path()).await;
    let toml = import(&fixture(FIXTURES[0].0), Arc::clone(&store), &job(&env)).await.unwrap().unwrap().config_toml;
    let text = |key: &str, scope| SettingSpec {
        key: key.into(),
        kind: Kind::Str { choices: vec![] },
        default: None,
        scope,
        sensitivity: Sensitivity::Sudo,
        secret: false,
        description: String::new(),
    };
    let mut specs = settings();
    specs.extend([text("BOT_SWAP", Scope::Bot), text("NAME_SWAP", Scope::User)]);
    let config = Config::load(Arc::clone(&store), specs.clone(), &toml.unwrap(), &env).await.unwrap();
    let mut session_user = user(&*store, 6000000008).await;
    session_user.settings.remove("USER_SESSION");
    store.save(&session_user).await.unwrap();
    let sealed = doc! { "USER_SESSION": {
        "v": 1, "kdf": "scrypt", "n": 32768, "r": 8, "p": 1, "salt": "2ZnMzL5V0ByN86BQjAvqVg==",
        "nonce": "TVVlU4MTnoa5IvQI", "ct": "94TstlT0+K8TokcvDW5HY6qxRS7sMgw+hPOS4VHUsd3hOTEpzPKmnQRq",
    }, "NAME_SWAP": "old:new" };
    let keys = Bson::Document(sealed).into_canonical_extjson().to_string();
    store.save(&Legacy { source: "users".into(), id: "6000000008".into(), keys }).await.unwrap();
    let keys = Bson::Document(doc! { "BOT_SWAP": "old:new" }).into_canonical_extjson().to_string();
    store.save(&Legacy { source: "settings.config".into(), id: "test".into(), keys }).await.unwrap();
    let applied = adopt(&config, &*store, &specs).await.unwrap();
    assert!(applied.iter().any(|a| a == "users/6000000008: USER_SESSION"), "{applied:?}");
    let session = user(&*store, 6000000008).await.settings.remove("USER_SESSION");
    let Some(OptionValue::Str(session)) = session else { panic!("{session:?}") };
    let aad = sealed::session_aad(6000000008);
    let (session, _) =
        sealed::open("correct horse battery", &aad, &serde_json::from_str(&session).unwrap()).await.unwrap();
    assert_eq!(session.expose(), "1BVtsOK8Bu5-session-string");
    let swap = OptionValue::Str("old:new".into());
    assert_eq!(user(&*store, 6000000008).await.settings.get("NAME_SWAP"), Some(&swap));
    assert!(applied.iter().any(|a| a == "settings.config/test: BOT_SWAP"), "{applied:?}");
    assert_eq!(config.get("BOT_SWAP"), Some(OptionValue::Str("old:new".into())));
    assert!(store.load::<Legacy>("settings.config/test").await.unwrap().is_none());
    assert!(adopt(&config, &*store, &specs).await.unwrap().is_empty(), "nothing left to adopt");
}

#[tokio::test]
async fn adopt_converts_streams_and_playlists() {
    let env = HashMap::new();
    let specs = settings();
    {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path()).await;
        let toml = import(&fixture(FIXTURES[0].0), Arc::clone(&store), &job(&env)).await.unwrap().unwrap().config_toml;
        let old = doc! { "cid": -1001000000002i64, "mid": 300i64, "exp": 1000i64 };
        let keys = Bson::Document(old).into_canonical_extjson().to_string();
        store.save(&Legacy { source: "streams".into(), id: "old-token".into(), keys }).await.unwrap();
        let config = Config::load(Arc::clone(&store), specs.clone(), &toml.unwrap(), &env).await.unwrap();
        let applied = adopt(&config, &*store, &specs).await.unwrap();
        for line in [
            "streams/stream-token-one: converted",
            "streams/stream-token-two: converted",
            "playlists/playlist-token: converted",
        ] {
            assert!(applied.iter().any(|a| a == line), "{applied:?}: {line}");
        }
        assert!(applied.iter().any(|a| a == "streams/old-token: expired, dropped"), "{applied:?}");

        let chat = MsgRef { chat: -1001000000002, message: 100 };
        let one = store.load::<Stream>("stream-token-one").await.unwrap().unwrap();
        assert_eq!((one.message, one.expires, one.poster.clone(), one.playlist.clone()), (chat, 0, None, None));
        let index = store.load::<StreamIndex>(StreamIndex::key_of(chat)).await.unwrap().unwrap();
        assert_eq!(index, StreamIndex { message: chat, token: "stream-token-one".into() });
        let two = store.load::<Stream>("stream-token-two").await.unwrap().unwrap();
        assert_eq!(two.message, MsgRef { chat: -1001000000002, message: 101 });
        assert_eq!((two.expires, two.playlist.clone()), (1893456000, Some(("playlist-token".into(), 0))));
        let playlist = store.load::<Playlist>("playlist-token").await.unwrap().unwrap();
        assert_eq!((playlist.name.as_str(), playlist.merged), ("Season 1", false));
        assert_eq!(playlist.streams, ["stream-token-two"]);
        assert_eq!(playlist.durations, [60]);
        assert_eq!(playlist.trims, [0]);
        assert_eq!((playlist.expires, playlist.poster), (1893456000, None));
        assert_eq!(store.load::<Stream>("old-token").await.unwrap(), None, "expired: nothing written");
        let left = store.list(Collection::Legacy).await.unwrap();
        assert!(!left.iter().any(|(key, _)| key.starts_with("streams/") || key.starts_with("playlists/")), "{left:?}");
        assert!(adopt(&config, &*store, &specs).await.unwrap().is_empty(), "nothing left to adopt");
    }
    {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path()).await;
        let toml = import(&fixture(FIXTURES[0].0), Arc::clone(&store), &job(&env)).await.unwrap().unwrap().config_toml;
        let newer = MsgRef { chat: -1001000000002, message: 999 };
        store
            .save(&Stream {
                token: "stream-token-one".into(),
                message: newer,
                expires: 0,
                poster: None,
                playlist: None,
            })
            .await
            .unwrap();
        let config = Config::load(Arc::clone(&store), specs.clone(), &toml.unwrap(), &env).await.unwrap();
        let applied = adopt(&config, &*store, &specs).await.unwrap();
        assert!(applied.iter().any(|a| a == "streams/stream-token-one: converted"), "{applied:?}");
        assert_eq!(store.load::<Stream>("stream-token-one").await.unwrap().unwrap().message, newer);
    }
}

#[tokio::test]
async fn adopt_converts_rss_feeds() {
    let env = HashMap::new();
    let specs = settings();
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path()).await;
    let toml = import(&fixture(FIXTURES[0].0), Arc::clone(&store), &job(&env)).await.unwrap().unwrap().config_toml;
    let second = doc! { "Feed Two": {
        "link": "https://example.org/feed",
        "last_title": "Item 2",
        "inf": [["480p", "720p"]],
        "exf": [["trailer"]],
        "paused": true,
        "command": Bson::Null,
        "sensitive": Bson::Null,
    } };
    let keys = Bson::Document(second).into_canonical_extjson().to_string();
    store.save(&Legacy { source: "rss".into(), id: "6000000001".into(), keys }).await.unwrap();
    let waiting = doc! { "Feed Three": { "link": "https://example.net/feed" } };
    let keys = Bson::Document(waiting).into_canonical_extjson().to_string();
    store.save(&Legacy { source: "rss".into(), id: "6000000100".into(), keys }).await.unwrap();
    let config = Config::load(Arc::clone(&store), specs.clone(), &toml.unwrap(), &env).await.unwrap();

    let applied = adopt(&config, &*store, &specs).await.unwrap();
    assert!(applied.iter().any(|a| a == "rss/6000000001: Feed Two"), "{applied:?}");
    assert!(applied.iter().any(|a| a == "rss/6000000002: Feed One"), "{applied:?}");
    assert!(!applied.iter().any(|a| a.contains("6000000100")), "{applied:?}");

    let feed = |telegram: i64, title: &str| {
        let store = Arc::clone(&store);
        let title = title.to_owned();
        async move {
            let user = user(&*store, telegram).await;
            store.load::<RssFeed>(format!("{}:{title}", user.id.0)).await.unwrap()
        }
    };
    let one = feed(6000000002, "Feed One").await.unwrap();
    assert_eq!(one.link.expose(), "https://example.com/feed.xml");
    assert_eq!(
        (one.last_link.clone(), one.last_title.clone()),
        (Some("https://example.com/item/1".into()), Some("Item 1".into()))
    );
    assert_eq!(one.include, [vec!["720p".to_owned()]]);
    assert_eq!(one.exclude, Vec::<Vec<String>>::new());
    assert!(!one.paused);
    assert_eq!(one.command, Some("/mirror".into()));
    assert!(!one.sensitive);
    assert_eq!(one.tag, Some("@sudo".into()));
    let two = feed(6000000001, "Feed Two").await.unwrap();
    assert_eq!(two.link.expose(), "https://example.org/feed");
    assert_eq!((two.last_link, two.last_title), (None, Some("Item 2".into())));
    assert_eq!(two.include, [vec!["480p".to_owned(), "720p".to_owned()]]);
    assert_eq!(two.exclude, [vec!["trailer".to_owned()]]);
    assert!(two.paused);
    assert_eq!(two.command, None);
    assert!(!two.sensitive);
    assert_eq!(two.tag, None);

    assert_eq!(store.load::<Legacy>("rss/6000000001").await.unwrap(), None);
    assert_eq!(store.load::<Legacy>("rss/6000000002").await.unwrap(), None);
    assert!(store.load::<Legacy>("rss/6000000100").await.unwrap().is_some(), "no identity yet");

    assert!(adopt(&config, &*store, &specs).await.unwrap().is_empty(), "nothing left to adopt");
    assert_eq!(feed(6000000002, "Feed One").await.unwrap(), one);
}
