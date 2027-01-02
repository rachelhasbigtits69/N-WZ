//! Tests of the `-seedr` resolver's poll loop, cancellation, progress and folder release against the recorded-answer
//! fake.

use std::sync::Arc;
use std::time::Duration;

use rmlx_testkit::Env;
use rmlx_types::{
    DirectFile, OptionValue, Resolution, Resolved, Resolver, Secret, Settings, Source, TaskCtx, TaskError,
};
use serde_json::{Value, json};

use super::Seedr;
use crate::testing::Fake;

const MAGNET: &str = "magnet:?xt=urn:btih:1234";

fn user(delete_folder: bool) -> Vec<(&'static str, OptionValue)> {
    let mut settings = vec![
        ("SEEDR_EMAIL", OptionValue::Str("user@example.com".into())),
        ("SEEDR_PASSWORD", OptionValue::Str("upw".into())),
    ];
    if delete_folder {
        settings.push(("SEEDR_DELETE_FOLDER", OptionValue::Bool(true)));
    }
    settings
}

fn settings(pairs: Vec<(&'static str, OptionValue)>) -> Arc<dyn Settings> {
    struct Map(Vec<(&'static str, OptionValue)>);
    impl Settings for Map {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.iter().find(|(name, _)| *name == key).map(|(_, value)| value.clone())
        }
    }
    Arc::new(Map(pairs))
}

async fn task_ctx(user: Vec<(&'static str, OptionValue)>) -> TaskCtx {
    let env = Env::start().await.expect("the test env starts");
    TaskCtx { settings: settings(user), ..env.ctx() }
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

fn one_poll() -> Vec<Value> {
    vec![
        json!({"access_token": "a1"}),
        json!({"result": true, "torrent_id": 9, "title": "Pack"}),
        json!({}),
        json!({"torrents": [{"id": 9, "name": "Pack", "size": 3000, "progress": 40, "download_rate": 100}]}),
    ]
}

fn source() -> Source {
    Source::Magnet(MAGNET.into())
}

fn file(link: &str, name: &str, size: u64, path: Option<&str>) -> DirectFile {
    DirectFile {
        url: Secret::new(link),
        headers: Vec::new(),
        name: Some(name.to_owned()),
        size: Some(size),
        path: path.map(str::to_owned),
    }
}

#[tokio::test(start_paused = true)]
async fn a_finished_folder_resolves_to_its_files_and_releases_the_folder() {
    let fake = Fake::new(vec![
        json!({"access_token": "a1"}),
        json!({"result": true, "torrent_id": 9, "title": "Pack"}),
        json!({}),
        json!({"torrents": [{"id": 9, "name": "Pack", "size": 3000, "progress": 40, "download_rate": 100}]}),
        json!({"folders": [{"id": 77, "name": "Pack"}]}),
        json!({"files": [{"folder_file_id": 1, "name": "a.mkv", "size": 10}]}),
        json!({"folders": [{"id": 78, "name": "Sub"}], "files": [{"folder_file_id": 1, "name": "a.mkv", "size": 10}]}),
        json!({"files": [{"folder_file_id": 2, "name": "b.mkv", "size": 20}]}),
        json!({"url": "https://dl/b"}),
        json!({"url": "https://dl/a"}),
        json!({"result": true}),
    ]);
    let seedr = Seedr::with(settings(vec![]), fake.clone());
    let ctx = task_ctx(user(true)).await;
    let resolution = seedr.resolve(&source(), &ctx).await.expect("the resolve");
    let Resolution { resolved, release } = resolution;
    let Resolved::Direct(files) = resolved else {
        panic!("the resolve must give direct files");
    };
    assert_eq!(files, vec![file("https://dl/b", "b.mkv", 20, Some("Sub")), file("https://dl/a", "a.mkv", 10, None)]);
    assert_eq!(release, Some("seedr-0".to_owned()));

    seedr.release("seedr-0").await;
    deleted(&fake, "folder", 77);
}

#[tokio::test(start_paused = true)]
async fn a_poll_without_an_answer_keeps_the_torrent_and_the_next_one_goes_on() {
    let mut answers = one_poll();
    answers.extend([
        Value::Null,
        json!({"folders": [{"id": 77, "name": "Pack"}]}),
        json!({"files": [{"folder_file_id": 1, "name": "a.mkv", "size": 10}]}),
        json!({"files": [{"folder_file_id": 1, "name": "a.mkv", "size": 10}]}),
        json!({"url": "https://dl/a"}),
    ]);
    let seedr = Seedr::with(settings(vec![]), Fake::new(answers));
    let got = seedr.resolve(&source(), &task_ctx(user(false)).await).await.expect("the resolve");
    assert!(matches!(got.resolved, Resolved::Direct(files) if files == [file("https://dl/a", "a.mkv", 10, None)]));
}

#[tokio::test(start_paused = true)]
async fn polls_that_keep_failing_and_a_cancelled_resolve_delete_the_torrent() {
    let fake = Fake::new(vec![
        json!({"access_token": "a1"}),
        json!({"result": true, "torrent_id": 9, "title": "Pack"}),
        json!({}),
    ]);
    let seedr = Seedr::with(settings(vec![]), fake.clone());
    let ctx = task_ctx(user(false)).await;
    let Err(TaskError::Failed { key, .. }) = seedr.resolve(&source(), &ctx).await else {
        panic!("the failed poll must fail the resolve");
    };
    assert_eq!(key, "tg_seedr.error");
    tokio::time::sleep(Duration::from_millis(1)).await;
    deleted(&fake, "torrent", 9);

    let fake = Fake::new(one_poll());
    let seedr = Seedr::with(settings(vec![]), fake.clone());
    let ctx = task_ctx(user(false)).await;
    let dropped = tokio::time::timeout(Duration::from_secs(6), seedr.resolve(&source(), &ctx)).await;
    assert!(dropped.is_err());
    tokio::time::sleep(Duration::from_millis(1)).await;
    deleted(&fake, "torrent", 9);
}

#[tokio::test(start_paused = true)]
async fn a_seen_torrent_updates_the_progress() {
    let fake = Fake::new(one_poll());
    let seedr = Seedr::with(settings(vec![]), fake);
    let ctx = task_ctx(user(false)).await;
    let dropped = tokio::time::timeout(Duration::from_secs(6), seedr.resolve(&source(), &ctx)).await;
    assert!(dropped.is_err());
    let snapshot = ctx.progress.snapshot();
    assert_eq!(snapshot.total, 3000);
    assert_eq!(snapshot.done, 1200);
    assert_eq!(snapshot.speed, 100);
    assert_eq!(snapshot.detail.engine, "Seedr");
    assert_eq!(snapshot.detail.name, "Pack");
}

#[tokio::test(start_paused = true)]
async fn a_user_with_only_their_own_email_never_reaches_seedr() {
    let fake = Fake::new(vec![]);
    let bot = settings(vec![("SEEDR_PASSWORD", OptionValue::Str("botpw".into()))]);
    let seedr = Seedr::with(bot, fake.clone());
    let ctx = task_ctx(vec![("SEEDR_EMAIL", OptionValue::Str("own@example.com".into()))]).await;
    let Err(TaskError::Failed { key, .. }) = seedr.resolve(&source(), &ctx).await else {
        panic!("without credentials the resolve must fail");
    };
    assert_eq!(key, "tg_seedr.no_credentials");
    assert!(fake.calls().is_empty());
}
