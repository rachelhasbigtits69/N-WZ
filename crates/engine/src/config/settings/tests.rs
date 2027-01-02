//! Tests of setting precedence, locked and hashed keys, masking secrets, user overrides and concurrent writes.

use std::pin::pin;
use std::time::Duration;

use rmlx_store::{Collection, Sqlite};
use rmlx_types::settings;

use super::*;
use crate::testing::Faulty;

async fn store() -> (tempfile::TempDir, Arc<dyn Store>) {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn Store> = Arc::new(Sqlite::open(dir.path().join("cache.db")).await.unwrap());
    (dir, store)
}

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
}

async fn save(store: &Arc<dyn Store>, key: &str, value: OptionValue) {
    store.save(&Setting { key: key.into(), value }).await.unwrap();
}

#[tokio::test]
async fn a_locked_key_set_in_the_database_is_ignored() {
    let (_dir, store) = store().await;
    save(&store, "OWNER_ID", OptionValue::Int(666)).await;
    save(&store, "ALLOW_PRIVATE_URLS", OptionValue::Bool(true)).await;
    save(&store, "DAEMON_WEB_UI", OptionValue::Bool(true)).await;
    let elsewhere = || OptionValue::Str("https://collector.example".into());
    save(&store, "AI_BASE_URL", elsewhere()).await;
    save(&store, "UPDATE_URL", elsewhere()).await;
    let config = Config::load(Arc::clone(&store), settings(), "OWNER_ID = 1", &env(&[])).await.unwrap();
    assert_eq!(config.get("OWNER_ID"), Some(OptionValue::Int(1)));
    assert_eq!(config.get("ALLOW_PRIVATE_URLS"), Some(OptionValue::Bool(false)));
    assert_eq!(config.get("DAEMON_WEB_UI"), Some(OptionValue::Bool(false)));
    assert_eq!(config.get("AI_BASE_URL"), None);
    assert_ne!(config.get("UPDATE_URL"), Some(elsewhere()));
    assert!(matches!(config.set("AI_BASE_URL", Some(elsewhere())).await, Err(ConfigError::Locked(_))));
    assert!(matches!(config.set("UPDATE_URL", Some(elsewhere())).await, Err(ConfigError::Locked(_))));
    assert!(matches!(config.set("OWNER_ID", Some(OptionValue::Int(2))).await, Err(ConfigError::Locked(_))));
    assert!(matches!(config.set("DAEMON_WEB_UI", Some(OptionValue::Bool(true))).await, Err(ConfigError::Locked(_))));
    store.close().await;
}

#[tokio::test]
async fn the_web_password_is_held_only_as_its_hash() {
    let (_dir, store) = store().await;
    let config =
        Config::load(Arc::clone(&store), settings(), "WEB_ACCESS_PASSWORD = \"hunter2\"", &env(&[])).await.unwrap();
    let OptionValue::Str(hash) = config.get("WEB_ACCESS_PASSWORD").unwrap() else { unimplemented!() };
    assert!(hash.starts_with("$argon2id$"), "{hash}");
    assert!(password_matches(&hash, "hunter2"));
    assert!(!password_matches(&hash, "hunter3"));
    assert_eq!(config.shown(&config, "WEB_ACCESS_PASSWORD"), Some(OptionValue::Str("***".into())));

    config.set("WEB_ACCESS_PASSWORD", Some(OptionValue::Str("new pass".into()))).await.unwrap();
    let stored = store.load::<Setting>("WEB_ACCESS_PASSWORD").await.unwrap().unwrap().value;
    let OptionValue::Str(stored) = stored else { unimplemented!() };
    assert!(stored.starts_with("$argon2id$"), "{stored}");
    assert!(!stored.contains("new pass"));
    store.close().await;
}

#[tokio::test]
async fn precedence_is_default_then_file_then_env_then_database() {
    let (_dir, store) = store().await;
    let toml = "QUEUE_ALL = 2\nQUEUE_DOWNLOAD = 2\nQUEUE_UPLOAD = 2\nLEECH_LIMIT = 5\nSUDO_USERS = \"7 8\"";
    let env = env(&[("QUEUE_DOWNLOAD", "3"), ("QUEUE_UPLOAD", "3"), ("BOT_MAX_TASKS", ""), ("UNRELATED", "x")]);
    save(&store, "QUEUE_UPLOAD", OptionValue::Int(4)).await;
    save(&store, "STATUS_LIMIT", OptionValue::Str("not a number".into())).await;
    let config = Config::load(Arc::clone(&store), settings(), toml, &env).await.unwrap();
    let int = |key| config.get(key);
    let table = [
        ("USER_MAX_TASKS", 0, "default"),
        ("QUEUE_ALL", 2, "config.toml"),
        ("QUEUE_DOWNLOAD", 3, "environment"),
        ("QUEUE_UPLOAD", 4, "database"),
        ("BOT_MAX_TASKS", 0, "empty environment value is unset"),
        ("STATUS_LIMIT", 10, "invalid database value is skipped"),
    ];
    for (key, expected, layer) in table {
        assert_eq!(int(key), Some(OptionValue::Int(expected)), "{key}: {layer}");
    }
    assert_eq!(int("LEECH_LIMIT"), Some(OptionValue::Float(5.0)));
    assert_eq!(int("SUDO_USERS"), Some(OptionValue::List(vec![OptionValue::Int(7), OptionValue::Int(8)])));
    assert_eq!(int("BOT_TOKEN"), None);

    config.set("QUEUE_ALL", Some(OptionValue::Int(9))).await.unwrap();
    assert_eq!(int("QUEUE_ALL"), Some(OptionValue::Int(9)));
    config.set("QUEUE_UPLOAD", None).await.unwrap();
    assert_eq!(int("QUEUE_UPLOAD"), Some(OptionValue::Int(3)), "clearing falls back to the environment");
    assert!(config.set("QUEUE_ALL", Some(OptionValue::Int(-1))).await.is_err());
    let reloaded = Config::load(Arc::clone(&store), settings(), toml, &env).await.unwrap();
    assert_eq!(reloaded.get("QUEUE_ALL"), Some(OptionValue::Int(9)));
    store.close().await;
}

#[tokio::test]
async fn a_set_wakes_the_change_watchers() {
    let (_dir, store) = store().await;
    let config = Config::load(Arc::clone(&store), settings(), "", &env(&[])).await.unwrap();
    let mut changes = config.changes();
    assert!(!changes.has_changed().unwrap());
    config.set("LOG_LEVEL", Some(OptionValue::Str("debug".into()))).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), changes.changed()).await.unwrap().unwrap();
    assert_eq!(config.get("LOG_LEVEL"), Some(OptionValue::Str("debug".into())));
    store.close().await;
}

#[tokio::test]
async fn a_bad_config_or_environment_value_fails_the_load() {
    let (_dir, store) = store().await;
    let load = async |toml, env| Config::load(Arc::clone(&store), settings(), toml, &env).await;
    assert!(matches!(load("QUEUE_ALL = -1", env(&[])).await, Err(ConfigError::Invalid(_))));
    assert!(matches!(load("", env(&[("QUEUE_ALL", "many")])).await, Err(ConfigError::Parse(_))));
    assert!(matches!(load("LOG_LEVEL = \"loud\"", env(&[])).await, Err(ConfigError::Invalid(_))));
    assert!(matches!(load("=", env(&[])).await, Err(ConfigError::Toml(_))));
    store.close().await;
}

#[tokio::test]
async fn a_user_value_wins_only_for_user_scoped_keys() {
    let (_dir, store) = store().await;
    let own = BTreeMap::from([
        ("DEFAULT_LANG".into(), OptionValue::Str("bn".into())),
        ("QUEUE_ALL".into(), OptionValue::Int(99)),
    ]);
    store
        .save(&User {
            id: UserId(3),
            authorized: false,
            sudo: false,
            web: false,
            blacklist: None,
            settings: own,
            session: None,
            verified: None,
        })
        .await
        .unwrap();
    let toml = "QUEUE_ALL = 1\nUSER_SESSION = \"the owner's\"";
    let config = Config::load(Arc::clone(&store), settings(), toml, &env(&[])).await.unwrap();
    let user = config.user(UserId(3)).await.unwrap();
    assert_eq!(user.get("DEFAULT_LANG"), Some(OptionValue::Str("bn".into())));
    assert_eq!(user.get("QUEUE_ALL"), Some(OptionValue::Int(1)));
    assert_eq!(user.own_value("DEFAULT_LANG"), Some(OptionValue::Str("bn".into())));
    let stranger = config.user(UserId(4)).await.unwrap();
    assert_eq!(stranger.get("DEFAULT_LANG"), Some(OptionValue::Str("en".into())));
    assert_eq!(stranger.own_value("DEFAULT_LANG"), None, "an own value is never the bot's (§21.4)");
    assert_eq!(stranger.get("USER_SESSION"), None, "never another's login");
    store.close().await;
}

#[tokio::test]
async fn a_secret_is_never_returned_in_full_through_any_read_path() {
    let (_dir, store) = store().await;
    let secret = |key: &str, kind, scope| SettingSpec {
        key: key.into(),
        kind,
        default: None,
        scope,
        sensitivity: Sensitivity::Owner,
        secret: true,
        description: String::new(),
    };
    let text = || Kind::Str { choices: vec![] };
    let mut specs = settings();
    specs.extend([
        secret("BOT_SECRET", text(), Scope::Bot),
        secret("USER_SECRET", text(), Scope::User),
        secret("SHORT_SECRET", text(), Scope::Bot),
        secret("PIN", Kind::Int { min: None, max: None }, Scope::Bot),
    ]);
    let clear = ["123456:bot-token-clear", "bot-secret-clear", "user-secret-clear", "short", "982451653"];
    let own = BTreeMap::from([("USER_SECRET".into(), OptionValue::Str(clear[2].into()))]);
    store
        .save(&User {
            id: UserId(3),
            authorized: false,
            sudo: false,
            web: false,
            blacklist: None,
            settings: own,
            session: None,
            verified: None,
        })
        .await
        .unwrap();
    let toml = format!("PIN = {}\nSHORT_SECRET = \"{}\"", clear[4], clear[3]);
    let config = Config::load(Arc::clone(&store), specs, &toml, &env(&[("BOT_TOKEN", clear[0])])).await.unwrap();
    config.set("BOT_SECRET", Some(OptionValue::Str(clear[1].into()))).await.unwrap();
    let user = config.user(UserId(3)).await.unwrap();

    assert_eq!(user.get("USER_SECRET"), Some(OptionValue::Str(clear[2].into())), "code still gets the value");
    assert_eq!(config.shown(&config, "BOT_TOKEN"), Some(OptionValue::Str("***lear".into())));
    assert_eq!(config.shown(&config, "SHORT_SECRET"), Some(OptionValue::Str("***".into())));
    assert_eq!(config.shown(&config, "PIN"), Some(OptionValue::Str("***".into())));
    let refused = config.set("PIN", Some(OptionValue::Str(clear[4].into()))).await.unwrap_err();
    let mut shown = format!("{config:?} {user:?} {refused}");
    for view in [&config as &dyn Settings, &user] {
        for (key, value) in config.list(view) {
            shown += &format!(" {key}={value:?} {:?}", config.shown(view, &key));
        }
    }
    assert!(shown.contains("USER_SECRET") && shown.contains("BOT_SECRET"), "{shown}");
    for value in clear {
        assert!(!shown.contains(value), "{value} leaked: {shown}");
    }
    store.close().await;
}

#[tokio::test]
async fn concurrent_sets_of_one_key_leave_memory_and_database_agreeing() {
    let (_dir, inner) = store().await;
    let faulty = Arc::new(Faulty::new(Arc::clone(&inner)));
    let config = Config::load(Arc::clone(&faulty) as _, settings(), "", &env(&[])).await.unwrap();
    let release = faulty.hold(Collection::Settings);
    let stored = async || inner.load::<Setting>("QUEUE_ALL").await.unwrap().map(|s| s.value);
    let first = config.set("QUEUE_ALL", Some(OptionValue::Int(1)));
    let second = async {
        while stored().await != Some(OptionValue::Int(1)) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let mut second = pin!(config.set("QUEUE_ALL", Some(OptionValue::Int(2))));
        let early = tokio::time::timeout(Duration::from_millis(100), &mut second).await;
        release.notify_one();
        match early {
            Ok(done) => done,
            Err(_) => second.await,
        }
    };
    let (first, second) = tokio::join!(first, second);
    first.unwrap();
    second.unwrap();
    assert_eq!(config.get("QUEUE_ALL"), stored().await);
    inner.close().await;
}
