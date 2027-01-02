//! Tests of login links, session and token expiry, revocation, blacklisting, and that no plain token is stored.

use std::time::Duration;

use rmlx_store::{ApiToken, Collection};
use rmlx_types::{Actor, OptionValue, Role, Surface, TokenScope};

use crate::core::CoreError;
use crate::core::tests::{OTHER, OWNER, SUDO, USER, actor, setup, setup_with};

fn web(user: rmlx_types::UserId) -> Actor {
    Actor { user, surface: Surface::Web }
}

fn failed<T: std::fmt::Debug>(result: Result<T, CoreError>) {
    match result {
        Err(CoreError::Refused(r)) if r.key == "web_auth.failed" => {}
        other => panic!("expected web_auth.failed, got {other:?}"),
    }
}

#[tokio::test]
async fn a_link_works_once() {
    let s = setup().await;
    let link = s.core.web_login(&actor(OWNER), None).await.unwrap();
    let new = s.core.redeem(&link).await.unwrap();
    assert_eq!(new.actor, web(OWNER));
    let live = s.core.session(&new.cookie).await.unwrap().unwrap();
    assert_eq!(live.actor, web(OWNER));
    failed(s.core.redeem(&link).await);
}

#[tokio::test]
async fn a_link_lives_five_minutes_and_a_session_thirty_days_however_used() {
    let s = setup().await;
    let link = s.core.web_login(&actor(OWNER), None).await.unwrap();
    s.clock.advance(Duration::from_secs(299));
    let new = s.core.redeem(&link).await.unwrap();
    let late = s.core.web_login(&actor(OWNER), None).await.unwrap();
    s.clock.advance(Duration::from_secs(301));
    failed(s.core.redeem(&late).await);
    for _ in 0..4 {
        s.clock.advance(Duration::from_secs(6 * 86_400));
        assert!(s.core.session(&new.cookie).await.unwrap().is_some(), "used every 6 days, it isn't idle");
    }
    s.clock.advance(Duration::from_secs(6 * 86_400));
    assert!(s.core.session(&new.cookie).await.unwrap().is_none(), "30 days after the login it ends");
}

#[tokio::test]
async fn an_expired_or_idle_session_and_a_revoked_token_give_no_actor() {
    let s = setup().await;
    let link = s.core.web_login(&actor(OWNER), None).await.unwrap();
    let new = s.core.redeem(&link).await.unwrap();
    s.clock.advance(Duration::from_secs(8 * 86_400));
    assert!(s.core.session(&new.cookie).await.unwrap().is_none());
    let token = s.core.create_token(&web(OWNER), TokenScope::Read, "t", None).await.unwrap();
    assert_eq!(s.core.bearer(&token.token).await.unwrap().unwrap().0, Actor { user: OWNER, surface: Surface::Api });
    s.core.revoke_token(&web(OWNER), &token.record.id).await.unwrap();
    assert!(s.core.bearer(&token.token).await.unwrap().is_none());
    let day = s.core.create_token(&web(OWNER), TokenScope::Read, "d", Some(1)).await.unwrap();
    s.clock.advance(Duration::from_secs(2 * 86_400));
    assert!(s.core.bearer(&day.token).await.unwrap().is_none());
}

#[tokio::test]
async fn blacklisting_a_user_ends_their_session_and_tokens() {
    let s = setup().await;
    let token = s.core.create_token(&web(USER), TokenScope::Read, "t", None).await.unwrap();
    let link = s.core.web_login(&actor(USER), None).await.unwrap();
    let new = s.core.redeem(&link).await.unwrap();
    s.core.blacklist(&actor(OWNER), None, USER, None).await.unwrap();
    assert!(s.core.bearer(&token.token).await.unwrap().is_none());
    assert!(s.core.session(&new.cookie).await.unwrap().is_none());
}

#[tokio::test]
async fn the_store_holds_no_plain_token() {
    let s = setup().await;
    let link = s.core.web_login(&actor(OWNER), None).await.unwrap();
    let new = s.core.redeem(&link).await.unwrap();
    let token = s.core.create_token(&web(OWNER), TokenScope::Read, "t", None).await.unwrap();
    let secret = token.token.strip_prefix("rmlx_").and_then(|rest| rest.split_once('_')).unwrap().1;
    let mut all = String::new();
    for collection in [Collection::Sessions, Collection::ApiTokens] {
        for (_, doc) in s.store.list(collection).await.unwrap() {
            all.push_str(&doc.to_string());
        }
    }
    for plain in [&new.cookie, &token.token, secret] {
        assert!(!all.contains(plain), "the store holds a plain token");
    }
}

#[tokio::test]
async fn the_owner_password_signs_in_only_the_owner() {
    let s = setup_with("OWNER_ID = 101\nWEB_ACCESS_PASSWORD = \"pw\"\n").await;
    let new = s.core.password_login("pw").await.unwrap();
    assert_eq!(new.actor, web(OWNER));
    failed(s.core.password_login("nope").await);
}

#[tokio::test]
async fn a_new_link_replaces_the_old_one() {
    let s = setup().await;
    let first = s.core.web_login(&actor(OWNER), None).await.unwrap();
    let second = s.core.web_login(&actor(OWNER), None).await.unwrap();
    failed(s.core.redeem(&first).await);
    let new = s.core.redeem(&second).await.unwrap();
    assert_eq!(new.actor, web(OWNER));
}

#[tokio::test]
async fn a_token_cannot_manage_tokens_or_sessions() {
    let s = setup().await;
    let who = Actor { user: OWNER, surface: Surface::Api };
    assert_eq!(
        s.core.create_token(&who, TokenScope::Read, "t", None).await.unwrap_err().key(),
        "web_auth.not_by_token"
    );
    assert_eq!(s.core.tokens(&who).await.unwrap_err().key(), "web_auth.not_by_token");
    assert_eq!(s.core.revoke_token(&who, "x").await.unwrap_err().key(), "web_auth.not_by_token");
    assert_eq!(s.core.sessions(&who).await.unwrap_err().key(), "web_auth.not_by_token");
    assert_eq!(s.core.end_session(&who, "x").await.unwrap_err().key(), "web_auth.not_by_token");
}

#[tokio::test]
async fn a_touch_does_not_bring_back_a_revoked_token() {
    let s = setup().await;
    let token = s.core.create_token(&web(OWNER), TokenScope::Read, "t", None).await.unwrap();
    let id = token.record.id.clone();
    assert!(s.core.bearer(&token.token).await.unwrap().is_some());
    s.core.revoke_token(&web(OWNER), &id).await.unwrap();
    s.clock.advance(Duration::from_secs(61));
    assert!(s.core.bearer(&token.token).await.unwrap().is_none());
    assert!(s.store.load::<ApiToken>(&id).await.unwrap().is_none());
}

#[tokio::test]
async fn a_new_password_signs_the_owner_out_everywhere_and_is_never_empty() {
    let s = setup_with("OWNER_ID = 101\nWEB_ACCESS_PASSWORD = \"pw\"\n").await;
    let new = s.core.password_login("pw").await.unwrap();
    let token = s.core.create_token(&web(OWNER), TokenScope::Admin, "t", None).await.unwrap();
    let owner = web(OWNER);
    let set =
        |text: &str| s.core.set_bot_setting(&owner, None, "WEB_ACCESS_PASSWORD", Some(OptionValue::Str(text.into())));
    assert!(set("").await.is_err() && set("  ").await.is_err());
    assert!(s.core.session(&new.cookie).await.unwrap().is_some());
    set("better").await.unwrap();
    assert!(s.core.session(&new.cookie).await.unwrap().is_none());
    assert!(s.core.bearer(&token.token).await.unwrap().is_none());
    failed(s.core.password_login("pw").await);
    failed(s.core.password_login("").await);
    s.core.password_login("better").await.unwrap();
}

#[tokio::test]
async fn a_link_says_whose_it_is_without_being_spent() {
    let s = setup().await;
    let user = s.core.identify(101).await.unwrap();
    let link = s.core.web_login(&actor(user), None).await.unwrap();
    assert_eq!(s.core.link_user(&link).await.unwrap(), Some(101));
    assert_eq!(s.core.link_user("other").await.unwrap(), None);
    s.core.redeem(&link).await.unwrap();
}

#[tokio::test]
async fn the_bot_alone_gives_no_website_and_taking_the_website_ends_it_at_once() {
    let s = setup().await;
    let owner = actor(OWNER);
    let refused = |e: CoreError| e.key().to_owned();
    s.core.set_web(&owner, None, USER, false).await.unwrap();
    assert_eq!(s.core.web_login(&actor(USER), None).await.map_err(refused), Err("web_auth.not_allowed".to_owned()));
    assert_eq!(
        s.core.open_session(USER, "widget").await.map(drop).map_err(refused),
        Err("web_auth.not_allowed".to_owned())
    );
    assert!(s.core.has_role(&actor(USER), None, Role::User).await, "the bot still works");
    assert_eq!(s.core.set_web(&web(OTHER), None, USER, true).await.map_err(refused), Err("auth.sudo_only".to_owned()));

    s.core.set_web(&owner, None, USER, true).await.unwrap();
    let session = s.core.open_session(USER, "widget").await.unwrap();
    let token = s.core.create_token(&web(USER), TokenScope::Read, "t", None).await.unwrap().token;
    s.core.authorize_user(&owner, None, USER).await.unwrap();
    assert!(s.core.session(&session.cookie).await.unwrap().is_some(), "a plain authorize takes nothing away");
    s.core.set_web(&owner, None, USER, false).await.unwrap();
    assert!(s.core.session(&session.cookie).await.unwrap().is_none());
    assert!(s.core.bearer(&token).await.unwrap().is_none());
    s.core.set_web(&owner, None, USER, true).await.unwrap();
    assert!(s.core.session(&session.cookie).await.unwrap().is_none(), "an old session never comes back");
    s.core.unauthorize_user(&owner, None, USER).await.unwrap();
    s.core.authorize_user(&owner, None, USER).await.unwrap();
    assert!(s.core.web_login(&actor(USER), None).await.is_err(), "removing the bot removes the website too");

    let sudo = s.core.open_session(SUDO, "widget").await.unwrap();
    s.core.remove_sudo(&owner, None, SUDO).await.unwrap();
    assert!(s.core.session(&sudo.cookie).await.unwrap().is_none());
}
