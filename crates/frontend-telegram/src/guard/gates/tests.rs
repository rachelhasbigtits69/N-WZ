//! Tests the gate hook's force-sub, PM, verify-link, shortener and exemption behaviour.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::{GateHook, Refusal};
use rmlx_engine::core::CoreError;
use rmlx_net::Client;
use rmlx_store::{Store, Verified};
use rmlx_testkit::{FixtureServer, refused_url};
use rmlx_types::{ChatRef, Destination, EngineHint, Origin, Role, Source, TaskOptions, TaskSpec, UserId};

use super::TelegramGate;
use crate::client::transport::{ChatInfo, TransportError};
use crate::guard::tokens::Token;
use crate::testing::Harness;
use crate::ui::render::{self, Tr};

const USER: i64 = 202;
const CHANNEL: i64 = -100_777;
const GROUP: i64 = -100_888;

struct Setup {
    h: Harness,
    gate: TelegramGate,
    store: Arc<dyn Store>,
}

async fn setup(toml: &str) -> Setup {
    let h = Harness::new(toml).await;
    let store = rmlx_store::open(h.ctx.data.parent().unwrap(), None, "rmlx").await.unwrap();
    let auth = Auth::new(Arc::clone(&store), h.ctx.config.clone() as _, h.ctx.clock.clone());
    let (ctx, http) = (&h.ctx, Client::guarded(Role::Owner, false).unwrap());
    let gate = TelegramGate::new(
        auth,
        ctx.transport.clone(),
        ctx.config.clone(),
        ctx.i18n.clone(),
        ctx.clock.clone(),
        ctx.tokens.clone(),
        http,
    );
    h.fake.add_chat(CHANNEL, ChatInfo { title: "RMLX".into(), username: Some("rmlx".into()), invite_link: None });
    let talk = ChatInfo { title: "Talk".into(), username: None, invite_link: Some("https://t.me/+abc".into()) };
    h.fake.add_chat(GROUP, talk);
    Setup { h, gate, store }
}

impl Setup {
    async fn check(&self, telegram: i64, role: Role) -> Result<(), Refusal> {
        self.gate.check(&spec(self.h.actor(telegram).await.user), role).await
    }

    fn show(&self, refusal: Refusal) -> String {
        let tr = Tr::new(self.h.ctx.i18n.clone(), &*self.h.ctx.config);
        render::error(&tr, &CoreError::Refused(refusal)).to_string()
    }
}

fn spec(owner: UserId) -> TaskSpec {
    TaskSpec {
        owner,
        origin: Origin::Telegram { chat: ChatRef { chat: -42, thread: None }, message: 1 },
        source: Source::Magnet("magnet:?xt=urn:btih:abc".into()),
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    }
}

fn now(s: &Setup) -> u64 {
    s.h.ctx.clock.now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

async fn verify_link(s: &Setup) -> String {
    let refusal = s.check(USER, Role::User).await.unwrap_err();
    let [(text, url)] = &refusal.links[..] else { panic!("{refusal:?}") };
    assert_eq!(text, "Confirm access");
    url.clone()
}

fn link(text: &str, url: &str) -> (String, String) {
    (text.into(), url.into())
}

#[tokio::test]
async fn a_non_member_gets_the_join_buttons() {
    let s = setup(&format!("FORCE_SUB_IDS = \"{CHANNEL} {GROUP} @named\"")).await;
    s.h.fake.add_member(GROUP, USER);
    let refusal = s.check(USER, Role::User).await.unwrap_err();
    assert_eq!(refusal.links, [link("Join RMLX", "https://t.me/rmlx")]);
    s.h.fake.add_member(CHANNEL, USER);
    assert_eq!(s.check(USER, Role::User).await, Ok(()));
    let private = setup(&format!("FORCE_SUB_IDS = \"{GROUP}\"")).await;
    let refusal = private.check(USER, Role::User).await.unwrap_err();
    assert_eq!(refusal.links, [link("Join Talk", "https://t.me/+abc")]);
    let named = setup("FORCE_SUB_IDS = \"@rmlx\"").await;
    let refusal = named.check(USER, Role::User).await.unwrap_err();
    assert_eq!(refusal.links, [link("Join RMLX", "https://t.me/rmlx")], "a @username is checked too");
}

#[tokio::test]
async fn a_sudo_user_is_only_asked_to_start_the_bot() {
    let s = setup(&format!(
        "FORCE_SUB_IDS = \"{CHANNEL}\"
BOT_PM = true"
    ))
    .await;
    assert_eq!(s.check(USER, Role::Sudo).await, Ok(()), "not asked to join");
    s.h.fake.fail(USER, TransportError::Gone);
    let refusal = s.check(USER, Role::Sudo).await.unwrap_err();
    assert_eq!(refusal.links, [link("Start the bot", "https://t.me/rmlx_bot?start=start")]);
}

#[tokio::test]
async fn every_failed_check_comes_in_one_task_checks_message() {
    let s = setup(&format!(
        "FORCE_SUB_IDS = \"{CHANNEL} {GROUP}\"
BOT_PM = true"
    ))
    .await;
    s.h.fake.fail(USER, TransportError::Gone);
    let refusal = s.check(USER, Role::User).await.unwrap_err();
    insta::assert_snapshot!("gates_task_checks", s.show(refusal));
}

#[tokio::test]
async fn an_expired_user_gets_a_shortened_link() {
    let server = FixtureServer::start().await.unwrap();
    let s = setup(&format!(
        "VERIFY_TIMEOUT = 3600
PROTECTED_API = \"{}\"",
        server.url("/api")
    ))
    .await;
    let user = s.h.actor(USER).await.user;
    s.h.ctx.core.set_verified(user, Verified::Until(now(&s) - 1)).await.unwrap();
    assert_eq!(verify_link(&s).await, "https://sho.rt/1");
    insta::assert_snapshot!("gates_task_checks_verify", s.show(s.check(USER, Role::User).await.unwrap_err()));
}

#[tokio::test]
async fn four_failures_fall_back_to_the_long_link_to_the_bot() {
    let server = FixtureServer::start().await.unwrap();
    let s = setup(&format!(
        "VERIFY_TIMEOUT = 3600
PROTECTED_API = \"{}\"",
        server.url("/nope")
    ))
    .await;
    let url = verify_link(&s).await;
    assert_eq!(server.connections(), 4);
    let payload = url.strip_prefix("https://t.me/rmlx_bot?start=").unwrap();
    let (token, telegram) = payload.split_once('-').unwrap();
    assert_eq!(telegram, USER.to_string());
    let (token, user) = (token.parse::<Token>().unwrap(), s.h.actor(USER).await.user);
    assert!(s.h.ctx.tokens.check(user, &token, s.h.ctx.clock.now()), "/start can redeem it");
}

#[tokio::test]
async fn shorteners_come_from_shortener_txt() {
    let s = setup("VERIFY_TIMEOUT = 3600").await;
    assert!(verify_link(&s).await.starts_with("https://t.me/rmlx_bot?start="), "none configured");
    let down = refused_url().unwrap();
    let entry = down.trim_start_matches("http://").trim_end_matches('/');
    s.store
        .put_file(
            "shortener.txt",
            format!(
                "{entry} key
not an entry
"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    assert_eq!(s.gate.load_shorteners(&s.h.ctx.core).await.unwrap(), 1);
    assert!(verify_link(&s).await.starts_with("https://t.me/rmlx_bot?start="));
}

#[tokio::test]
async fn verified_and_exempt_users_pass() {
    let s = setup("VERIFY_TIMEOUT = 3600").await;
    assert_eq!(s.check(USER, Role::Sudo).await, Ok(()));
    assert_eq!(s.check(USER, Role::Owner).await, Ok(()));
    let user = s.h.actor(USER).await.user;
    s.h.ctx.core.set_verified(user, Verified::Until(now(&s) + 60)).await.unwrap();
    assert_eq!(s.check(USER, Role::User).await, Ok(()));
    s.h.ctx.core.set_verified(user, Verified::Login).await.unwrap();
    s.h.clock.advance(Duration::from_secs(86_400));
    assert_eq!(s.check(USER, Role::User).await, Ok(()), "a /login user");
}

#[tokio::test]
async fn tasks_from_elsewhere_or_without_a_telegram_user_pass() {
    let s = setup(&format!("FORCE_SUB_IDS = \"{CHANNEL}\"")).await;
    let mut api = spec(s.h.actor(USER).await.user);
    api.origin = Origin::Api { token: 1 };
    assert_eq!(s.gate.check(&api, Role::User).await, Ok(()));
    assert_eq!(s.gate.check(&spec(UserId(5)), Role::User).await, Ok(()));
}
