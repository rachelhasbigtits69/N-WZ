//! Tests of roles, blacklists, authorized chats, identities and verification expiry.

use std::collections::BTreeMap;

use std::collections::HashMap;

use rmlx_store::Sqlite;
use rmlx_types::{Surface, operations, settings};

use super::*;
use crate::clock::SystemClock;
use crate::config::i18n::I18n;
use crate::config::settings::Config;

const OWNER: UserId = UserId(1);
const SUDO: UserId = UserId(2);
const USER: UserId = UserId(3);
const STRANGER: UserId = UserId(4);
const CONFIG_SUDO: UserId = UserId(5);
const GROUP: ChatRef = ChatRef { chat: -100, thread: None };

fn op(name: &str) -> OpSpec {
    operations().into_iter().find(|o| o.name == name).unwrap()
}

fn actor(user: UserId) -> Actor {
    Actor { user, surface: Surface::Telegram }
}

fn user(id: UserId, role: Option<Role>, blacklist: Option<Blacklist>) -> User {
    let (authorized, sudo) = (role == Some(Role::User), role >= Some(Role::Sudo));
    User { id, authorized, sudo, web: false, blacklist, settings: BTreeMap::new(), session: None, verified: None }
}

async fn setup() -> (tempfile::TempDir, Arc<dyn Store>, Arc<Config>, Auth) {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn Store> = Arc::new(Sqlite::open(dir.path().join("cache.db")).await.unwrap());
    store.save(&user(SUDO, Some(Role::Sudo), None)).await.unwrap();
    store.save(&user(USER, Some(Role::User), None)).await.unwrap();
    for id in [OWNER, SUDO, USER, CONFIG_SUDO] {
        store.save(&Identity { id: format!("telegram:{}", 100 + id.0), user: id }).await.unwrap();
    }
    let toml = "OWNER_ID = 101\nSUDO_USERS = \"105 999\"";
    let config = Arc::new(Config::load(Arc::clone(&store), settings(), toml, &HashMap::new()).await.unwrap());
    let auth = Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::new(SystemClock));
    (dir, store, config, auth)
}

#[tokio::test]
async fn editing_sudo_users_at_runtime_applies_on_the_next_check() {
    let (_dir, store, config, auth) = setup().await;
    let cancel_all = async || auth.check(&actor(USER), &op("cancel_all"), None, None).await;
    assert!(matches!(cancel_all().await, Err(AuthError::Needs(Role::Sudo))));
    config.set("SUDO_USERS", Some(OptionValue::List(vec![OptionValue::Int(103)]))).await.unwrap();
    assert_eq!(cancel_all().await.unwrap(), Role::Sudo);
    assert!(matches!(auth.role(CONFIG_SUDO, None).await, Err(AuthError::NoRole)), "105 left the list");
    config.set("BLACKLIST_USERS", Some(OptionValue::List(vec![OptionValue::Int(103)]))).await.unwrap();
    assert!(matches!(cancel_all().await, Err(AuthError::Blacklisted)));
    config.set("BLACKLIST_USERS", None).await.unwrap();
    config.set("SUDO_USERS", None).await.unwrap();
    assert!(matches!(cancel_all().await, Err(AuthError::Needs(Role::Sudo))));
    assert_eq!(auth.role(CONFIG_SUDO, None).await.unwrap(), Role::Sudo);
    store.close().await;
}

#[tokio::test]
async fn editing_authorized_chats_at_runtime_applies_on_the_next_check() {
    let (_dir, store, config, auth) = setup().await;
    let topic = |chat, thread| Some(ChatRef { chat, thread: Some(thread) });
    let submit = async |chat| auth.check(&actor(STRANGER), &op("submit"), None, chat).await;
    assert!(matches!(submit(topic(-500, 7)).await, Err(AuthError::NoRole)));
    let chats = ["-500|7|8", "-600", "not a chat"].map(|c| OptionValue::Str(c.into())).to_vec();
    config.set("AUTHORIZED_CHATS", Some(OptionValue::List(chats))).await.unwrap();
    for chat in [topic(-500, 7), topic(-500, 8), topic(-600, 3), Some(ChatRef { chat: -600, thread: None })] {
        assert_eq!(submit(chat).await.unwrap(), Role::User, "{chat:?}");
    }
    assert!(matches!(submit(topic(-500, 9)).await, Err(AuthError::NoRole)));
    config.set("AUTHORIZED_CHATS", None).await.unwrap();
    assert!(matches!(submit(topic(-500, 7)).await, Err(AuthError::NoRole)));
    store.close().await;
}

#[tokio::test]
async fn removing_a_role_takes_effect_on_the_next_call() {
    let (_dir, store, _config, auth) = setup().await;
    assert_eq!(auth.check(&actor(SUDO), &op("cancel_all"), None, None).await.unwrap(), Role::Sudo);
    store.save(&user(SUDO, None, None)).await.unwrap();
    assert!(matches!(auth.check(&actor(SUDO), &op("cancel_all"), None, None).await, Err(AuthError::NoRole)));
    store.close().await;
}

#[tokio::test]
async fn a_blacklisted_sudo_is_refused_until_it_expires() {
    let (_dir, store, _config, auth) = setup().await;
    store.save(&user(SUDO, Some(Role::Sudo), Some(Blacklist::Until(u64::MAX)))).await.unwrap();
    assert!(matches!(auth.check(&actor(SUDO), &op("submit"), None, None).await, Err(AuthError::Blacklisted)));
    store.save(&user(SUDO, Some(Role::Sudo), Some(Blacklist::Until(1)))).await.unwrap();
    assert!(auth.check(&actor(SUDO), &op("cancel_all"), None, None).await.is_ok());
    store.close().await;
}

#[tokio::test]
async fn sudo_cannot_act_on_the_owner_or_another_sudo() {
    let (_dir, store, _config, auth) = setup().await;
    let sudo = actor(SUDO);
    for target in [OWNER, CONFIG_SUDO] {
        for name in ["cancel", "blacklist", "unauthorize_user"] {
            let result = auth.check(&sudo, &op(name), Some(target), None).await;
            assert!(matches!(result, Err(AuthError::Protected)), "{name} on {target:?}");
        }
    }
    assert!(auth.check(&sudo, &op("cancel"), Some(USER), None).await.is_ok());
    assert!(auth.check(&sudo, &op("cancel"), Some(SUDO), None).await.is_ok(), "their own task");
    assert!(auth.check(&actor(OWNER), &op("blacklist"), Some(SUDO), None).await.is_ok());
    store.close().await;
}

#[tokio::test]
async fn only_the_owner_grants_sudo_and_users_touch_only_their_own() {
    let (_dir, store, _config, auth) = setup().await;
    let refused = |r: Result<Role, AuthError>, need| matches!(r, Err(AuthError::Needs(n)) if n == need);
    assert!(refused(auth.check(&actor(SUDO), &op("add_sudo"), Some(USER), None).await, Role::Owner));
    assert!(auth.check(&actor(OWNER), &op("add_sudo"), Some(USER), None).await.is_ok());
    assert!(refused(auth.check(&actor(USER), &op("cancel"), Some(STRANGER), None).await, Role::Sudo));
    assert!(auth.check(&actor(USER), &op("cancel"), Some(USER), None).await.is_ok());
    store.close().await;
}

#[tokio::test]
async fn the_owner_comes_from_config_only_and_ignores_a_blacklist() {
    let (_dir, store, _config, auth) = setup().await;
    store.save(&user(OWNER, None, Some(Blacklist::Forever))).await.unwrap();
    store.save(&user(STRANGER, Some(Role::Owner), None)).await.unwrap();
    assert_eq!(auth.role(OWNER, None).await.unwrap(), Role::Owner);
    assert_eq!(auth.role(STRANGER, None).await.unwrap(), Role::Sudo);
    store.close().await;
}

#[tokio::test]
async fn authorized_chats_and_topics_give_the_user_role() {
    let (_dir, store, _config, auth) = setup().await;
    let topic = ChatRef { chat: -200, thread: Some(7) };
    store.save(&Chat { chat: GROUP, authorized: true, dump: false }).await.unwrap();
    store.save(&Chat { chat: topic, authorized: true, dump: false }).await.unwrap();
    store.save(&Chat { chat: ChatRef { chat: -300, thread: None }, authorized: false, dump: true }).await.unwrap();
    let role = |chat| auth.role(STRANGER, Some(chat));
    assert_eq!(role(GROUP).await.unwrap(), Role::User);
    assert_eq!(role(ChatRef { thread: Some(9), ..GROUP }).await.unwrap(), Role::User);
    assert_eq!(role(topic).await.unwrap(), Role::User);
    assert!(matches!(role(ChatRef { thread: Some(8), ..topic }).await, Err(AuthError::NoRole)));
    assert!(matches!(role(ChatRef { chat: -300, thread: None }).await, Err(AuthError::NoRole)));
    assert!(matches!(auth.role(STRANGER, None).await, Err(AuthError::NoRole)));
    store.save(&user(STRANGER, None, Some(Blacklist::Forever))).await.unwrap();
    assert!(matches!(role(GROUP).await, Err(AuthError::Blacklisted)));
    store.close().await;
}

#[tokio::test]
async fn a_telegram_id_keeps_one_user_across_restarts_and_first_contacts() {
    let dir = tempfile::tempdir().unwrap();
    let open = async || {
        let store: Arc<dyn Store> = Arc::new(Sqlite::open(dir.path().join("cache.db")).await.unwrap());
        let config = Config::load(Arc::clone(&store), settings(), "", &HashMap::new()).await.unwrap();
        let auth = Auth::new(Arc::clone(&store), Arc::new(config), Arc::new(SystemClock));
        (store, auth)
    };
    let (store, auth) = open().await;
    let hook = auth.clone();
    let (a, b) = tokio::join!(auth.identify(555), hook.identify(555));
    let user = a.unwrap();
    assert_eq!(b.unwrap(), user);
    assert_eq!(store.load_all::<Identity>().await.unwrap().len(), 1, "two first contacts make one identity");
    let other = auth.identify(556).await.unwrap();
    assert!(![user, other].contains(&UserId(555)) && ![user, other].contains(&UserId(556)) && user != other);
    assert!(user.0 >= 1 && other.0 >= 1 && user.0 <= i64::MAX as u64);
    assert_eq!(auth.telegram_id(STRANGER).await.unwrap(), None);
    store.close().await;

    let (store, auth) = open().await;
    assert_eq!(auth.identify(555).await.unwrap(), user);
    assert_eq!(auth.telegram_id(other).await.unwrap(), Some(556));
    store.close().await;
}

#[tokio::test]
async fn an_expired_verification_reads_as_unverified() {
    let (_dir, store, _config, auth) = setup().await;
    let verified = async |v| {
        store.save(&User { verified: v, ..user(USER, Some(Role::User), None) }).await.unwrap();
        auth.verified(USER).await.unwrap()
    };
    assert!(!verified(None).await);
    assert!(!verified(Some(Verified::Until(1))).await);
    assert!(verified(Some(Verified::Until(i64::MAX as u64))).await);
    assert!(verified(Some(Verified::Login)).await);
    assert!(!auth.verified(STRANGER).await.unwrap());
    store.close().await;
}

#[test]
fn every_operation_needs_its_declared_role() {
    for op in operations() {
        for role in [Role::User, Role::Sudo, Role::Owner] {
            assert_eq!(decide(role, &op, On::Own).is_ok(), role >= op.role, "{} as {role:?}", op.name);
        }
    }
}

#[test]
fn every_refusal_has_text() {
    let i18n = I18n::embedded().unwrap();
    let errors = [
        AuthError::NoRole,
        AuthError::Blacklisted,
        AuthError::Needs(Role::Sudo),
        AuthError::Needs(Role::Owner),
        AuthError::Protected,
        AuthError::Store(StoreError::Closed),
    ];
    for error in errors {
        i18n.text("en", error.key(), &[]).unwrap();
    }
}

#[tokio::test]
async fn a_long_list_of_blocked_users_costs_no_read_per_name() {
    let (_dir, store, config, _) = setup().await;
    let store = Arc::new(crate::testing::Faulty::new(store));
    let auth = Auth::new(Arc::clone(&store) as _, Arc::clone(&config) as Arc<dyn Settings>, Arc::new(SystemClock));
    let ids = (1000..1500).chain([104]).map(OptionValue::Int).collect();
    config.set("BLACKLIST_USERS", Some(OptionValue::List(ids))).await.unwrap();
    assert_eq!(auth.role(USER, None).await.unwrap(), Role::User);
    let first = store.reads.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(auth.role(USER, None).await.unwrap(), Role::User);
    let reads = store.reads.load(std::sync::atomic::Ordering::SeqCst) - first;
    assert!(first < 10 && reads < 5, "{first} reads, then {reads}");
    let late = auth.identify(104).await.unwrap();
    assert!(matches!(auth.role(late, None).await, Err(AuthError::Blacklisted)), "met after the first check");
}
