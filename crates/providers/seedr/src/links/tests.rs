//! Tests of the `/seedrlink` poll loop against the recorded-answer fake.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmlx_types::{Link, LinkKind, OptionValue, SeedrLinks, Settings, TaskError};
use serde_json::{Value, json};

use super::SeedrFlow;
use crate::testing::Fake;

const MAGNET: &str = "magnet:?xt=urn:btih:1234";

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

fn sink() -> (Arc<Mutex<Vec<String>>>, impl Fn(String)) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&lines);
    let progress = move |line: String| {
        if let Ok(mut seen) = sink.lock() {
            seen.push(line);
        }
    };
    (lines, progress)
}

fn link(name: &str, url: &str, size: u64) -> Link {
    Link { name: name.to_owned(), url: url.to_owned(), kind: LinkKind::Cloud, size: Some(size) }
}

fn value(pairs: &[(String, String)], key: &str) -> String {
    pairs.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone()).expect(key)
}

fn deleted(fake: &Fake, kind: &str, id: i64) {
    let calls = fake.calls();
    let last = calls.last().expect("a delete call");
    assert_eq!(value(&last.query, "func"), "delete");
    let delete_arr: Value = serde_json::from_str(&value(&last.form, "delete_arr")).expect("delete_arr is json");
    assert_eq!(delete_arr, json!([{ "type": kind, "id": id }]));
}

#[tokio::test(start_paused = true)]
async fn a_finished_folder_gives_its_files_and_stays_in_the_account() {
    let fake = Fake::new(vec![
        json!({"access_token": "a1"}),
        json!({"result": true, "torrent_id": 9, "title": "Pack"}),
        json!({}),
        json!({"torrents": [{"id": 9, "name": "Pack", "progress": 40}], "folders": [{"id": 77, "name": "Pack"}]}),
        json!({"files": [
            {"folder_file_id": 1, "name": "a.mkv", "size": 10},
            {"folder_file_id": 2, "name": "b.mkv", "size": 20},
            {"folder_file_id": 3, "name": "c.mkv", "size": 30},
        ]}),
        json!({"files": [
            {"folder_file_id": 1, "name": "a.mkv", "size": 10},
            {"folder_file_id": 2, "name": "b.mkv", "size": 20},
            {"folder_file_id": 3, "name": "c.mkv", "size": 30},
        ]}),
        json!({"url": "https://dl/a"}),
        json!({"url": "https://dl/b"}),
        json!({"url": "https://dl/c"}),
    ]);
    let flow = SeedrFlow::with(settings(vec![]), fake.clone());
    let (lines, progress) = sink();
    let links = flow.links(MAGNET, &*user(), &progress).await.expect("the links");
    assert_eq!(
        links,
        vec![link("a.mkv", "https://dl/a", 10), link("b.mkv", "https://dl/b", 20), link("c.mkv", "https://dl/c", 30),]
    );
    let seen = lines.lock().expect("the lines");
    assert_eq!(*seen, vec!["added\tPack", "download\t40.0\tPack", "links"]);
    drop(seen);
    assert!(fake.calls().iter().all(|call| call.form.iter().all(|(name, _)| name != "delete_arr")));
}

#[tokio::test(start_paused = true)]
async fn a_torrent_that_never_moves_stalls_and_deletes_itself() {
    let mut answers =
        vec![json!({"access_token": "a1"}), json!({"result": true, "torrent_id": 9, "title": "Pack"}), json!({})];
    for _ in 0..401 {
        answers.push(json!({"torrents": [{"id": 9, "name": "Pack", "progress": 40}]}));
    }
    let fake = Fake::new(answers);
    let flow = SeedrFlow::with(settings(vec![]), fake.clone());
    let (_, progress) = sink();
    let Err(TaskError::Failed { detail, .. }) = flow.links(MAGNET, &*user(), &progress).await else {
        panic!("a stalled download must fail");
    };
    assert_eq!(detail, "Seedr cloud download stalled with no progress!");
    tokio::time::sleep(Duration::from_millis(1)).await;
    deleted(&fake, "torrent", 9);
}

#[tokio::test(start_paused = true)]
async fn a_user_with_only_their_own_email_never_reaches_seedr() {
    let fake = Fake::new(vec![]);
    let bot = settings(vec![("SEEDR_PASSWORD", OptionValue::Str("botpw".into()))]);
    let flow = SeedrFlow::with(bot, fake.clone());
    let user = settings(vec![("SEEDR_EMAIL", OptionValue::Str("own@example.com".into()))]);
    let (_, progress) = sink();
    let Err(TaskError::Failed { key, .. }) = flow.links(MAGNET, &*user, &progress).await else {
        panic!("without credentials the links must fail");
    };
    assert_eq!(key, "tg_seedr.no_credentials");
    assert!(fake.calls().is_empty());
}
