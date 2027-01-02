//! Tests the Seedr panel's space listing, login errors, clearing and credential mixing.

use std::sync::Arc;

use rmlx_types::{Account, OptionValue, Settings, TaskError};
use serde_json::{Value, json};

use super::SeedrAccount;
use crate::testing::Fake;

fn settings(pairs: Vec<(&'static str, OptionValue)>) -> Arc<dyn Settings> {
    struct Map(Vec<(&'static str, OptionValue)>);
    impl Settings for Map {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.iter().find(|(name, _)| *name == key).map(|(_, value)| value.clone())
        }
    }
    Arc::new(Map(pairs))
}

fn user() -> Arc<dyn Settings> {
    settings(vec![
        ("SEEDR_EMAIL", OptionValue::Str("user@example.com".into())),
        ("SEEDR_PASSWORD", OptionValue::Str("upw".into())),
    ])
}

fn value(pairs: &[(String, String)], key: &str) -> String {
    pairs.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone()).expect(key)
}

#[tokio::test]
async fn the_panel_lists_the_space_and_a_failed_login_its_error() {
    let fake = Fake::new(vec![
        json!({"access_token": "a1"}),
        json!({"space_max": 2147483648u64, "space_used": 1073741824u64}),
    ]);
    let account = SeedrAccount::with(settings(vec![]), fake);
    let details = account.details(&*user()).await.expect("the details");
    assert_eq!(details, vec![("Seedr Space".to_owned(), "1 GB / 2 GB".to_owned())]);

    let fake = Fake::new(vec![json!({"error": "invalid_grant", "error_description": "Bad credentials"})]);
    let account = SeedrAccount::with(settings(vec![]), fake);
    let Err(TaskError::Failed { key, args, .. }) = account.details(&*user()).await else {
        panic!("the failed login must fail the details");
    };
    assert_eq!(key, "tg_seedr.error");
    assert!(args.iter().any(|(_, text)| text == "Seedr Login Failed: Bad credentials"));
}

#[tokio::test]
async fn clearing_deletes_every_torrent_and_folder_and_counts_them() {
    let fake = Fake::new(vec![
        json!({"access_token": "a1"}),
        json!({"torrents": [{"id": 1}, {"user_torrent_id": 2}], "folders": [{"id": 10}]}),
        json!({}),
        json!({}),
        json!({}),
    ]);
    let account = SeedrAccount::with(settings(vec![]), fake.clone());
    let cleared = account.clear(&*user()).await.expect("the clear");
    assert_eq!(cleared, (2, 1));

    let calls = fake.calls();
    let deleted: Vec<Value> = calls[2..]
        .iter()
        .map(|call| {
            assert_eq!(value(&call.query, "func"), "delete");
            serde_json::from_str(&value(&call.form, "delete_arr")).expect("delete_arr is json")
        })
        .collect();
    assert_eq!(
        deleted,
        vec![
            json!([{ "type": "torrent", "id": 1 }]),
            json!([{ "type": "torrent", "id": 2 }]),
            json!([{ "type": "folder", "id": 10 }]),
        ]
    );
}

#[tokio::test]
async fn a_user_with_their_own_email_and_the_bots_password_is_refused() {
    let fake = Fake::new(vec![]);
    let bot = settings(vec![("SEEDR_PASSWORD", OptionValue::Str("botpw".into()))]);
    let account = SeedrAccount::with(bot, fake.clone());
    let user = settings(vec![("SEEDR_EMAIL", OptionValue::Str("own@example.com".into()))]);
    let Err(TaskError::Failed { key, .. }) = account.details(&*user).await else {
        panic!("without credentials the details must fail");
    };
    assert_eq!(key, "tg_seedr.no_credentials");
    let Err(TaskError::Failed { key, .. }) = account.clear(&*user).await else {
        panic!("without credentials the clear must fail");
    };
    assert_eq!(key, "tg_seedr.no_credentials");
    assert!(fake.calls().is_empty());
}
