//! Tests of user roles, sudo grants, blacklists, verification expiry and concurrent changes to one user.

use std::time::Duration;

use rmlx_store::{Blacklist, Identity, User, Verified};
use rmlx_types::{ChatRef, OptionValue, Role, Secret, UserId};

use crate::core::CoreError;
use crate::core::tests::{Extra, OTHER, OWNER, STRANGER, SUDO, Setup, USER, actor, setup, setup_on, setup_with, spec};

fn outcome(result: Result<(), CoreError>) -> String {
    result.err().map_or("ok".into(), |e| e.key().to_owned())
}

async fn role(s: &Setup, user: UserId, chat: Option<ChatRef>) -> &'static str {
    match s.core.auth.role(user, chat).await {
        Ok(Role::User) => "user",
        Ok(Role::Sudo) => "sudo",
        Ok(Role::Owner) => "owner",
        Err(e) => e.key(),
    }
}

#[tokio::test]
async fn only_the_owner_grants_or_removes_sudo() {
    let s = setup().await;
    let (owner, sudo) = (actor(OWNER), actor(SUDO));
    assert_eq!(outcome(s.core.add_sudo(&sudo, None, USER).await), "auth.owner_only");
    s.core.add_sudo(&owner, None, USER).await.unwrap();
    assert_eq!(role(&s, USER, None).await, "sudo");
    assert_eq!(outcome(s.core.remove_sudo(&sudo, None, USER).await), "auth.owner_only");
    s.core.remove_sudo(&owner, None, USER).await.unwrap();
    assert_eq!(role(&s, USER, None).await, "user", "still authorized");
    s.core.add_sudo(&owner, None, STRANGER).await.unwrap();
    s.core.remove_sudo(&owner, None, STRANGER).await.unwrap();
    assert_eq!(role(&s, STRANGER, None).await, "auth.no_role");
}

#[tokio::test]
async fn grants_from_the_config_are_taken_back_only_there() {
    let s = setup_with(
        "SUDO_USERS = \"105\"
AUTHORIZED_CHATS = \"-200\"",
    )
    .await;
    s.store.save(&Identity { id: "telegram:105".into(), user: STRANGER }).await.unwrap();
    let (owner, sudo) = (actor(OWNER), actor(SUDO));
    let chat = ChatRef { chat: -200, thread: Some(3) };
    assert_eq!(outcome(s.core.remove_sudo(&owner, None, STRANGER).await), "auth.from_config");
    assert_eq!(outcome(s.core.unauthorize_chat(&sudo, None, chat).await), "auth.from_config");

    s.core.add_sudo(&owner, None, STRANGER).await.unwrap();
    assert_eq!(outcome(s.core.remove_sudo(&owner, None, STRANGER).await), "auth.from_config");
    assert!(!s.store.load::<User>(STRANGER.0).await.unwrap().unwrap().sudo, "the stored part is cleared");
    s.core.authorize_chat(&sudo, None, chat).await.unwrap();
    s.core.unauthorize_chat(&sudo, None, chat).await.unwrap();
    assert_eq!(role(&s, STRANGER, None).await, "sudo", "the config still grants it");
}

#[tokio::test]
async fn a_blacklisting_in_the_config_is_listed_and_stays() {
    let s = setup_with("SUDO_USERS = \"105\"\nBLACKLIST_USERS = \"103 105 101\"").await;
    for (id, user) in [("telegram:103", USER), ("telegram:105", STRANGER)] {
        s.store.save(&Identity { id: id.into(), user }).await.unwrap();
    }
    let owner = actor(OWNER);
    s.core.blacklist(&owner, None, USER, Some(5)).await.unwrap();
    assert_eq!(outcome(s.core.unblacklist(&owner, None, USER).await), "auth.from_config");
    assert_eq!(s.store.load::<User>(USER.0).await.unwrap().unwrap().blacklist, None, "the stored part is cleared");
    let users = s.core.users(&owner, None).await.unwrap().users;
    let shown = |user| users.iter().find(|u| u.id == user).map(|u| (u.role, u.blacklist));
    assert_eq!(shown(USER), Some((Some(Role::User), Some(Blacklist::Forever))));
    assert_eq!(shown(STRANGER), Some((Some(Role::Sudo), Some(Blacklist::Forever))), "without a stored record");
    assert_eq!(shown(OWNER), Some((Some(Role::Owner), None)), "nobody blocks the owner");
}

#[tokio::test]
async fn a_forgotten_pm_user_stays_gone_after_reopening() {
    let s = setup().await;
    for user in [USER, OTHER] {
        s.core.remember_pm(user).await.unwrap();
    }
    s.core.forget_pm(OTHER).await.unwrap();
    let Setup { _dir: dir, store, core, .. } = s;
    drop(core);
    store.close().await;
    let reopened = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    let s = setup_on(dir, reopened, "", vec![], Extra::default()).await;
    s.store.save(&Identity { id: "telegram:103".into(), user: USER }).await.unwrap();
    assert_eq!(s.core.pm_users(&actor(SUDO), None).await.unwrap(), [(USER, 103)]);
    assert_eq!(s.core.pm_users(&actor(USER), None).await.unwrap_err().key(), "auth.sudo_only");
}

#[tokio::test]
async fn users_lists_roles_blacklists_and_chats_but_never_a_session() {
    let s = setup_with("AUTHORIZED_CHATS = \"-300\"").await;
    let sudo = actor(SUDO);
    let mut user = s.store.load::<User>(USER.0).await.unwrap().unwrap();
    user.session = Some(Secret::new("session-string-1234"));
    s.store.save(&user).await.unwrap();
    s.core.blacklist(&sudo, None, OTHER, None).await.unwrap();
    let topic = ChatRef { chat: -100, thread: Some(7) };
    s.core.authorize_chat(&sudo, None, topic).await.unwrap();
    s.store.save(&Identity { id: "telegram:103".into(), user: USER }).await.unwrap();

    let users = s.core.users(&sudo, None).await.unwrap();
    assert!(!format!("{users:?}").contains("session-string"), "{users:?}");
    let shown: Vec<_> = users.users.iter().map(|u| (u.id, u.telegram, u.role, u.blacklist)).collect();
    assert_eq!(
        shown,
        [
            (SUDO, None, Some(Role::Sudo), None),
            (USER, Some(103), Some(Role::User), None),
            (OTHER, None, Some(Role::User), Some(Blacklist::Forever)),
        ]
    );
    assert_eq!(users.chats, [ChatRef { chat: -300, thread: None }, topic]);
    assert_eq!(s.core.users(&actor(USER), None).await.unwrap_err().key(), "auth.sudo_only");
}

#[tokio::test]
async fn nobody_blacklists_the_owner_and_sudo_users_spare_each_other() {
    let s = setup().await;
    let (owner, sudo) = (actor(OWNER), actor(SUDO));
    assert_eq!(outcome(s.core.blacklist(&sudo, None, OWNER, None).await), "auth.protected");
    assert_eq!(outcome(s.core.blacklist(&owner, None, OWNER, None).await), "auth.protected");
    s.core.add_sudo(&owner, None, OTHER).await.unwrap();
    assert_eq!(outcome(s.core.blacklist(&sudo, None, OTHER, None).await), "auth.protected");
    assert_eq!(outcome(s.core.blacklist(&actor(USER), None, OTHER, None).await), "auth.sudo_only");
    s.core.blacklist(&owner, None, OTHER, None).await.unwrap();
    assert_eq!(role(&s, OTHER, None).await, "auth.blacklisted");
    let blacklist = async |user: UserId| s.store.load::<User>(user.0).await.unwrap().unwrap().blacklist;
    assert_eq!(blacklist(OTHER).await, Some(Blacklist::Forever));

    s.core.blacklist(&sudo, None, USER, Some(u64::MAX)).await.unwrap();
    assert_eq!(blacklist(USER).await, Some(Blacklist::Until(i64::MAX as u64)));
    s.core.blacklist(&sudo, None, USER, Some(5)).await.unwrap();
    assert!(matches!(blacklist(USER).await, Some(Blacklist::Until(_))));
    assert_eq!(s.core.submit(&actor(USER), None, spec(USER)).await.unwrap_err().key(), "auth.blacklisted");
    s.core.unblacklist(&sudo, None, USER).await.unwrap();
    assert_eq!(role(&s, USER, None).await, "user");
}

#[tokio::test]
async fn sudo_users_authorize_users_and_chats() {
    let s = setup().await;
    let sudo = actor(SUDO);
    let chat = ChatRef { chat: -100, thread: None };
    assert_eq!(outcome(s.core.authorize_user(&actor(USER), None, STRANGER).await), "auth.sudo_only");
    s.core.authorize_user(&sudo, None, STRANGER).await.unwrap();
    assert_eq!(role(&s, STRANGER, None).await, "user");
    s.core.unauthorize_user(&sudo, None, STRANGER).await.unwrap();
    assert_eq!(role(&s, STRANGER, None).await, "auth.no_role");
    s.core.unauthorize_user(&actor(OWNER), None, SUDO).await.unwrap();
    assert_eq!(role(&s, SUDO, None).await, "sudo", "a sudo user stays sudo");

    s.core.authorize_chat(&sudo, None, chat).await.unwrap();
    assert_eq!(role(&s, STRANGER, Some(chat)).await, "user");
    s.core.unauthorize_chat(&sudo, None, chat).await.unwrap();
    assert_eq!(role(&s, STRANGER, Some(chat)).await, "auth.no_role");
}

#[tokio::test]
async fn concurrent_changes_to_one_user_keep_both() {
    let s = setup().await;
    let (owner, user) = (actor(OWNER), actor(USER));
    let bn = Some(OptionValue::Str("bn".into()));
    let (setting, sudo) = tokio::join!(
        s.core.set_user_setting(&user, None, "DEFAULT_LANG", bn.clone()),
        s.core.add_sudo(&owner, None, USER),
    );
    setting.unwrap();
    sudo.unwrap();
    let stored = s.store.load::<User>(USER.0).await.unwrap().unwrap();
    assert_eq!((stored.sudo, stored.settings.get("DEFAULT_LANG").cloned()), (true, bn));
}

#[tokio::test]
async fn verification_and_blacklist_expire_by_the_injected_clock() {
    let s = setup().await;
    let in_a_minute = s.core.auth.now() + 60;
    s.core.set_verified(STRANGER, Verified::Until(in_a_minute)).await.unwrap();
    s.core.blacklist(&actor(OWNER), None, STRANGER, Some(1)).await.unwrap();
    assert!(s.core.auth.verified(STRANGER).await.unwrap());
    assert!(matches!(s.core.auth.role(STRANGER, None).await, Err(crate::access::auth::AuthError::Blacklisted)));
    s.clock.advance(Duration::from_secs(61));
    assert!(!s.core.auth.verified(STRANGER).await.unwrap());
    assert!(!matches!(s.core.auth.role(STRANGER, None).await, Err(crate::access::auth::AuthError::Blacklisted)));
}

#[tokio::test]
async fn set_verified_keeps_a_concurrent_change_and_is_read_back() {
    let s = setup().await;
    let (user, bn) = (actor(USER), Some(OptionValue::Str("bn".into())));
    let (verified, setting) = tokio::join!(
        s.core.set_verified(USER, Verified::Login),
        s.core.set_user_setting(&user, None, "DEFAULT_LANG", bn),
    );
    verified.unwrap();
    setting.unwrap();
    let stored = s.store.load::<User>(USER.0).await.unwrap().unwrap();
    assert_eq!(stored.verified, Some(Verified::Login));
    assert!(stored.settings.contains_key("DEFAULT_LANG"));
    s.core.set_verified(STRANGER, Verified::Until(u64::MAX)).await.unwrap();
    let stored = s.store.load::<User>(STRANGER.0).await.unwrap().unwrap();
    assert_eq!(stored.verified, Some(Verified::Until(i64::MAX as u64)), "MongoDB stores integers as i64");
    assert!(s.core.auth.verified(STRANGER).await.unwrap());
}
