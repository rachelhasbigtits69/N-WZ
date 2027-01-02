//! Tests of the Seedr client: token refresh, refusal texts, links and never pairing a user's email with the bot's
//! password.

use std::collections::HashMap;

use rmlx_types::{OptionValue, Settings};
use serde_json::json;

use super::{Client, Endpoint, credentials};
use crate::testing::Fake;

fn value(pairs: &[(String, String)], key: &str) -> String {
    pairs.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone()).unwrap()
}

#[tokio::test]
async fn an_expired_token_is_refreshed_once_and_the_call_retried() {
    let fake = Fake::new(vec![
        json!({"access_token": "a1", "refresh_token": "r1"}),
        json!({"error": "expired_token"}),
        json!({"access_token": "a2", "refresh_token": "r2"}),
        json!({"space_max": "2000", "space_used": 1500}),
    ]);
    let client = Client::connect(fake.clone(), "user@example.com", "hunter2").await.unwrap();
    assert_eq!(client.space().await.unwrap(), (2000, 1500));

    let calls = fake.calls();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[0].endpoint, Endpoint::Token);
    assert!(calls[0].query.is_empty());
    assert_eq!(value(&calls[0].form, "username"), "user@example.com");
    assert_eq!(value(&calls[0].form, "password"), "hunter2");
    assert_eq!(value(&calls[0].form, "grant_type"), "password");
    assert_eq!(value(&calls[0].form, "client_id"), "seedr_chrome");
    assert_eq!(value(&calls[0].form, "type"), "login");

    assert_eq!(calls[1].endpoint, Endpoint::Resource);
    assert_eq!(value(&calls[1].query, "access_token"), "a1");
    assert_eq!(value(&calls[1].query, "func"), "list_contents");
    assert_eq!(value(&calls[1].form, "content_type"), "folder");
    assert_eq!(value(&calls[1].form, "content_id"), "0");

    assert_eq!(calls[2].endpoint, Endpoint::Token);
    assert_eq!(value(&calls[2].form, "refresh_token"), "r1");
    assert_eq!(value(&calls[2].form, "grant_type"), "refresh_token");
    assert_eq!(value(&calls[2].form, "client_id"), "seedr_chrome");

    assert_eq!(calls[3].endpoint, Endpoint::Resource);
    assert_eq!(value(&calls[3].query, "access_token"), "a2");
    assert_eq!(value(&calls[3].query, "func"), "list_contents");
}

#[tokio::test]
async fn a_refused_login_gives_wzml_x_s_text() {
    let fake = Fake::new(vec![json!({
        "error": "invalid_grant",
        "error_description": "Invalid username and password combination"
    })]);
    let Err(error) = Client::connect(fake, "user@example.com", "wrong").await else {
        panic!("a refused login must not connect");
    };
    assert_eq!(error.0, "Seedr Login Failed: Invalid username and password combination");
}

#[tokio::test]
async fn an_added_torrent_returns_its_id_and_title() {
    let fake = Fake::new(vec![
        json!({"access_token": "a1"}),
        json!({"result": true, "torrent_id": 4321, "title": "Big Buck"}),
    ]);
    let client = Client::connect(fake.clone(), "user@example.com", "hunter2").await.unwrap();
    let added = client.add_torrent("magnet:?xt=urn:btih:hash").await.unwrap();
    assert_eq!(added.id, "4321");
    assert_eq!(added.title, "Big Buck");

    let calls = fake.calls();
    assert_eq!(value(&calls[1].query, "func"), "add_torrent");
    assert_eq!(value(&calls[1].form, "torrent_magnet"), "magnet:?xt=urn:btih:hash");
    assert_eq!(value(&calls[1].form, "folder_id"), "0");
}

#[tokio::test]
async fn a_refused_add_torrent_gives_wzml_x_s_texts() {
    let fake = Fake::new(vec![
        json!({"access_token": "a1"}),
        json!({"result": false, "error": "not_enough_space"}),
        json!({"space_max": 2147483648u64, "space_used": 2000000000u64}),
    ]);
    let client = Client::connect(fake, "user@example.com", "hunter2").await.unwrap();
    let Err(error) = client.add_torrent("magnet:?xt=urn:btih:hash").await else {
        panic!("a space error must fail");
    };
    assert_eq!(error.0, "Not enough space in Seedr account! (Free: 140.65 MB / Total: 2 GB)");

    let fake = Fake::new(vec![json!({"access_token": "a1"}), json!({"result": false, "error": "queue_full"})]);
    let client = Client::connect(fake, "user@example.com", "hunter2").await.unwrap();
    let Err(error) = client.add_torrent("magnet:?xt=urn:btih:hash").await else {
        panic!("a queue error must fail");
    };
    assert_eq!(error.0, "Seedr account download queue is full! Please clear existing downloads.");

    let fake = Fake::new(vec![json!({"access_token": "a1"}), json!({"error": "invalid_torrent"})]);
    let client = Client::connect(fake, "user@example.com", "hunter2").await.unwrap();
    let Err(error) = client.add_torrent("magnet:?xt=urn:btih:hash").await else {
        panic!("an invalid error must fail");
    };
    assert_eq!(error.0, "Invalid magnet link or torrent!");
}

#[test]
fn a_link_seedr_does_not_take_is_refused_before_any_request() {
    let error = crate::cloud::check("ftp://x/y.torrent").unwrap_err();
    assert_eq!(error.0, "Seedr only accepts magnet links or .torrent URLs!");
    assert!(crate::cloud::check("magnet:?xt=urn:btih:abc").is_ok());
    assert!(crate::cloud::check("https://x.test/a.torrent").is_ok());
}

struct Map(HashMap<String, String>);

impl Map {
    fn new(entries: &[(&str, &str)]) -> Self {
        Self(entries.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect())
    }
}

impl Settings for Map {
    fn get(&self, key: &str) -> Option<OptionValue> {
        self.0.get(key).map(|value| OptionValue::Str(value.clone()))
    }
}

#[test]
fn a_user_s_own_email_never_runs_on_the_bot_s_password() {
    let bot = Map::new(&[("SEEDR_EMAIL", "bot@example.com"), ("SEEDR_PASSWORD", "bot-secret")]);
    let only_email = Map::new(&[("SEEDR_EMAIL", "user@example.com")]);
    assert!(credentials(&only_email, &bot).is_err());

    let own = Map::new(&[("SEEDR_EMAIL", "user@example.com"), ("SEEDR_PASSWORD", "user-secret")]);
    assert_eq!(credentials(&own, &bot), Ok(("user@example.com".into(), "user-secret".into())));
}
