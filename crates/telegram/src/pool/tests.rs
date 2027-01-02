//! Tests the client pool with a fake connector: proxies, helper failures, reconnects, reloads and users' own sessions.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{OptionValue, Settings};
use tokio_util::sync::CancellationToken;
use vaegram::Client;
use vaegram::storage::{SessionData, session_string};
use vaegram::test::{CallRecorder, TestBuilder, TestMessage};

use super::{Connect, Login, PREMIUM_SPLIT, Pool, PoolError, SPLIT, Spec};

#[derive(Debug, Default)]
struct Fake {
    premium: bool,
    flooded: Vec<&'static str>,
    refused: Vec<&'static str>,
    specs: Mutex<Vec<Spec>>,
    recorders: Mutex<Vec<CallRecorder>>,
}

#[async_trait]
impl Connect for Fake {
    async fn connect(&self, spec: &Spec) -> Result<Client, vaegram::Error> {
        self.specs.lock().unwrap().push(spec.clone());
        if self.flooded.contains(&spec.setting.as_str()) {
            return Err(vaegram::Error::Rpc(vaegram::RpcError::new(420, "FLOOD_WAIT", Some(30))));
        }
        if self.refused.contains(&spec.setting.as_str()) {
            return Err(vaegram::Error::Rpc(vaegram::RpcError::new(400, "ACCESS_TOKEN_INVALID", None)));
        }
        let builder = match &spec.login {
            Login::Bot(_) => TestBuilder::new(),
            Login::User(session) => TestBuilder::new().user(session.user_id, self.premium),
        };
        let (client, recorder) = builder.recording();
        self.recorders.lock().unwrap().push(recorder);
        Ok(client)
    }
}

fn session() -> String {
    let mut data = SessionData::new(2, [7; 256]);
    data.user_id = 55;
    session_string::export(&data)
}

struct Toml(toml::Table);

impl Settings for Toml {
    fn get(&self, key: &str) -> Option<OptionValue> {
        fn value(v: &toml::Value) -> OptionValue {
            match v {
                toml::Value::Integer(i) => OptionValue::Int(*i),
                toml::Value::Array(items) => OptionValue::List(items.iter().map(value).collect()),
                v => OptionValue::Str(v.as_str().unwrap_or_default().to_owned()),
            }
        }
        self.0.get(key).map(value)
    }
}

async fn start(extra: &str, fake: Arc<Fake>) -> Result<Pool, PoolError> {
    let toml = format!("BOT_TOKEN = \"1:abc\"\nTELEGRAM_API = 2040\nTELEGRAM_HASH = \"hash\"\n{extra}");
    Pool::start(Arc::new(Toml(toml.parse().unwrap())), fake).await
}

fn proxies(fake: &Fake) -> Vec<(String, Option<String>, bool)> {
    let specs = fake.specs.lock().unwrap();
    specs.iter().map(|s| (s.setting.clone(), s.proxy.as_ref().map(|p| p.expose().to_owned()), s.updates)).collect()
}

#[tokio::test]
async fn a_premium_user_session_splits_at_4000_mib() {
    let user = format!("USER_SESSION_STRING = \"{}\"", session());
    for (premium, split) in [(true, PREMIUM_SPLIT), (false, SPLIT)] {
        let pool = start(&user, Arc::new(Fake { premium, ..Fake::default() })).await.unwrap();
        assert_eq!(pool.clients().split, split);
        assert!(pool.clients().user.is_some());
    }
    let pool = start("", Arc::new(Fake { premium: true, ..Fake::default() })).await.unwrap();
    assert_eq!((pool.clients().split, pool.clients().user.is_none()), (SPLIT, true));
}

#[tokio::test]
async fn tg_proxy_reaches_every_client_and_never_shows() {
    let fake = Arc::new(Fake::default());
    let extra = format!("TG_PROXY = \"socks5://ann:pw@proxy:1080\"\nUSER_SESSION_STRING = \"{}\"", session());
    let pool = start(&extra, Arc::clone(&fake)).await.unwrap();
    let specs = fake.specs.lock().unwrap().clone();
    assert_eq!(specs.len(), 2);
    assert!(specs.iter().all(|s| s.proxy.as_ref().map(|p| p.expose()) == Some("socks5://ann:pw@proxy:1080")));
    let shown = format!("{specs:?} {pool:?}");
    assert!(!shown.contains("pw@") && !shown.contains("1:abc") && !shown.contains(&session()[..20]), "{shown}");
}

#[tokio::test]
async fn a_bad_setting_names_itself_not_its_value() {
    let error = start("USER_SESSION_STRING = \"not-a-session\"", Arc::default()).await.unwrap_err();
    let shown = error.to_string();
    assert!(shown.starts_with("USER_SESSION_STRING ") && !shown.contains("not-a-session"), "{shown}");
    let error = start("TG_PROXY = \"ftp://ann:pw@h:1\"", Arc::default()).await.unwrap_err().to_string();
    assert!(error.starts_with("TG_PROXY ") && !error.contains("pw"), "{error}");
}

#[tokio::test]
async fn helper_proxies_pair_by_line_and_none_or_empty_uses_tg_proxy() {
    let fake = Arc::new(Fake::default());
    let extra = format!(
        r#"HELPER_TOKENS = ["2:a", "3:b", "4:c"]
HELPER_BOT_PROXIES = "none\nsocks5://h:1"
HELPER_STRINGS = ["{0}", "{0}"]
HELPER_USER_PROXIES = "http://p:8080\n\n"
STREAM_TOKENS = ["5:d"]"#,
        session()
    );
    start(&extra, Arc::clone(&fake)).await.unwrap();
    let some = |s: &str| Some(s.to_owned());
    assert_eq!(
        proxies(&fake),
        [
            ("BOT_TOKEN".into(), None, true),
            ("HELPER_TOKENS #1".into(), None, false),
            ("HELPER_TOKENS #2".into(), some("socks5://h:1"), false),
            ("HELPER_TOKENS #3".into(), None, false),
            ("HELPER_STRINGS #1".into(), some("http://p:8080"), false),
            ("HELPER_STRINGS #2".into(), None, false),
            ("STREAM_TOKENS #1".into(), None, false),
        ]
    );

    let fake = Arc::new(Fake::default());
    let extra =
        "TG_PROXY = \"socks5://t:9\"\nHELPER_TOKENS = [\"2:a\", \"3:b\"]\nHELPER_BOT_PROXIES = \"none\\nhttp://p:1\"";
    start(extra, Arc::clone(&fake)).await.unwrap();
    let shown: Vec<_> = proxies(&fake).into_iter().map(|(_, proxy, _)| proxy).collect();
    assert_eq!(shown, [some("socks5://t:9"), some("socks5://t:9"), some("http://p:1")]);
}

#[tokio::test]
async fn a_helper_that_fails_is_left_out_but_the_main_bot_and_user_session_stop_the_start() {
    let fake = Arc::new(Fake { flooded: vec!["HELPER_TOKENS #3", "STREAM_TOKENS #1"], ..Fake::default() });
    let extra = format!(
        r#"HELPER_TOKENS = ["2:a", "3:b", "4:c"]
HELPER_BOT_PROXIES = "none\nftp://u:pw@x:1"
HELPER_STRINGS = ["not-a-session", "{}"]
STREAM_TOKENS = ["5:d"]"#,
        session()
    );
    let pool = start(&extra, Arc::clone(&fake)).await.unwrap();
    let clients = pool.clients();
    assert_eq!((clients.helper_bots.len(), clients.helper_users.len(), clients.stream_bots.len()), (1, 1, 0));
    let tried: Vec<_> = proxies(&fake).into_iter().map(|(setting, ..)| setting).collect();
    assert_eq!(tried, ["BOT_TOKEN", "HELPER_TOKENS #1", "HELPER_TOKENS #3", "HELPER_STRINGS #2", "STREAM_TOKENS #1"]);

    let user = format!("USER_SESSION_STRING = \"{}\"", session());
    let refused = start(&user, Arc::new(Fake { refused: vec!["BOT_TOKEN"], ..Fake::default() })).await.unwrap_err();
    let said = refused.to_string();
    assert!(said.starts_with("BOT_TOKEN") && said.contains("ACCESS_TOKEN_INVALID"), "{said}");
    for flooded in ["BOT_TOKEN", "USER_SESSION_STRING"] {
        let error = start(&user, Arc::new(Fake { flooded: vec![flooded], ..Fake::default() })).await.unwrap_err();
        assert!(error.to_string().starts_with(flooded), "{error}");
    }
}

#[tokio::test]
async fn the_main_bot_connects_again_after_its_run_ends_and_stops_at_stop() {
    let fake = Arc::new(Fake::default());
    let pool = Arc::new(start("", Arc::clone(&fake)).await.unwrap());
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (pool, stop) = (Arc::clone(&pool), stop.clone());
        async move { pool.run(&stop, &|_| ()).await }
    });
    let reconnects = async {
        for logins in 2..=3 {
            let bot = fake.recorders.lock().unwrap().last().unwrap().clone();
            while bot.push_stream(TestMessage::private(9, "/ping")).await.is_err() {
                tokio::task::yield_now().await;
            }
            bot.close_stream();
            while fake.recorders.lock().unwrap().len() < logins {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), reconnects).await.unwrap();
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(1), running).await.unwrap().unwrap();
}

#[tokio::test]
async fn reload_rebuilds_every_client_and_hands_over_the_new_bot() {
    let fake = Arc::new(Fake::default());
    let extra = format!("HELPER_TOKENS = [\"2:a\"]\nUSER_SESSION_STRING = \"{}\"", session());
    let pool = start(&extra, Arc::clone(&fake)).await.unwrap();
    let before = fake.specs.lock().unwrap().len();
    let handed = Mutex::new(None);
    pool.reload(&|bot| *handed.lock().unwrap() = Some(bot.clone())).await.unwrap();
    assert_eq!(fake.specs.lock().unwrap().len(), 2 * before);
    let bot = fake.recorders.lock().unwrap()[before].clone();
    let handed = handed.into_inner().unwrap().unwrap();
    handed.send_message(9, "hi").await.unwrap();
    assert_eq!(bot.sent_texts(9), ["hi"]);
}

#[tokio::test(start_paused = true)]
async fn users_own_sessions_make_room_close_when_idle_and_go_on_reload() {
    let pool = start("", Arc::new(Fake::default())).await.unwrap();
    let second = Duration::from_secs(1);
    for user in 1..=8 {
        drop(pool.user_client(user, &session()).await.unwrap());
        tokio::time::sleep(second).await;
    }
    let held = pool.user_client(1, &session()).await.unwrap();
    drop(pool.user_client(9, &session()).await.unwrap());
    assert_eq!(pool.users.ids(), [1, 3, 4, 5, 6, 7, 8, 9], "the ninth closes the least recently used");
    tokio::time::sleep(Duration::from_millis(599_500)).await;
    assert_eq!(pool.users.ids(), [1, 9], "600 s unused");
    tokio::time::sleep(second).await;
    assert_eq!(pool.users.ids(), [1], "a held client stays");
    drop(held);
    tokio::time::sleep(Duration::from_millis(599_500)).await;
    assert_eq!(pool.users.ids(), [1]);
    tokio::time::sleep(second).await;
    assert!(pool.users.ids().is_empty(), "600 s after it was let go");
    let _held = pool.user_client(1, &session()).await.unwrap();
    pool.reload(&|_| {}).await.unwrap();
    assert!(pool.users.ids().is_empty());
}

#[tokio::test]
async fn a_forgotten_client_is_never_handed_out_and_closes_when_its_task_lets_go() {
    let pool = start("", Arc::new(Fake::default())).await.unwrap();
    let held = pool.user_client(1, &session()).await.unwrap();
    pool.forget(1);
    assert_eq!(pool.users.ids(), [1], "the running task keeps it");
    assert!(pool.users.get(1, &session()).is_none());
    drop(held);
    assert!(pool.users.ids().is_empty());
    drop(pool.user_client(2, &session()).await.unwrap());
    pool.forget(2);
    assert!(pool.users.ids().is_empty(), "an idle one closes at once");
}
