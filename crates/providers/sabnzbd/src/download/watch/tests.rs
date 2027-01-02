//! Tests the watch's parsers and its queue and history handling against the fake.

use std::time::Duration;

use rmlx_testkit::Env;
use rmlx_types::{Secret, Snapshot, TaskCtx, TaskError};
use serde_json::{Value, json};

use super::{percent, run, seconds, stage};
use crate::download::api::{Api, Done};
use crate::download::testing::{Fake, KEY};

const JOB: &str = "SABnzbd_nzo_1";
const POLL: Duration = Duration::from_millis(5);

fn api(fake: &Fake) -> Api {
    Api::new(fake.port, &Secret::new(KEY)).unwrap()
}

fn slot(status: &str, mb: f64, mbleft: f64, filename: &str, labels: &[&str]) -> Value {
    json!({
        "status": status,
        "mb": mb.to_string(),
        "mbleft": mbleft.to_string(),
        "size": "1.2 GB",
        "sizeleft": "1.2 GB",
        "filename": filename,
        "labels": labels,
        "cat": "tv",
        "timeleft": "0:16:44",
        "percentage": "0",
        "nzo_id": JOB,
    })
}

fn history(status: &str, action_line: &str, fail_message: &str) -> Value {
    json!({
        "nzo_id": JOB,
        "name": "TV.Show.S04E11.720p.HDTV.x264",
        "status": status,
        "action_line": action_line,
        "fail_message": fail_message,
        "bytes": 20_000_000,
    })
}

fn watching(fake: &Fake, ctx: &TaskCtx) -> tokio::task::JoinHandle<Result<Done, TaskError>> {
    let (api, ctx) = (api(fake), ctx.clone());
    tokio::spawn(async move { run(&api, JOB, &ctx, POLL).await })
}

async fn until(ctx: &TaskCtx, want: impl Fn(&Snapshot) -> bool) {
    for _ in 0..5_000 {
        let snapshot = ctx.progress.snapshot();
        if want(&snapshot) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("the watch never reported it: {:?}", ctx.progress.snapshot());
}

async fn answered(watching: tokio::task::JoinHandle<Result<Done, TaskError>>) -> Done {
    match tokio::time::timeout(Duration::from_secs(10), watching).await {
        Ok(Ok(answer)) => answer.unwrap(),
        _ => panic!("the watch never ended"),
    }
}

#[test]
fn the_pure_readers() {
    assert_eq!(stage("Verifying"), Some("tg_nzb.stage.verifying"));
    assert_eq!(stage("Downloading"), None);
    assert_eq!(percent("Verifying", "Verifying: 3/10"), Some(30.0));
    assert_eq!(percent("Repairing", "Repairing: 45.3% 0:00:12"), Some(45.3));
    assert_eq!(seconds("0:16:44"), 1004);
    assert_eq!(seconds("1:00:00:01"), 86401);
}

#[tokio::test]
async fn the_queue_names_the_job_then_the_history_stages_and_ends_it() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    fake.state.lock().unwrap().queue =
        vec![slot("Downloading", 1277.65, 1271.58, "TV.Show.S04E11.720p.HDTV.x264", &[])];
    let watching = watching(&fake, &ctx);

    until(&ctx, |s| !s.detail.name.is_empty()).await;
    let snapshot = ctx.progress.snapshot();
    assert_eq!(snapshot.detail.name, "TV.Show.S04E11.720p.HDTV.x264");
    assert_eq!(snapshot.detail.stage, "");
    assert_eq!((snapshot.total, snapshot.done, snapshot.speed), (1_339_713_126, 6_364_856, 1_328_036));

    fake.state.lock().unwrap().queue.clear();
    fake.state.lock().unwrap().history = vec![history("Verifying", "Verifying: 3/10", "")];
    until(&ctx, |s| s.detail.stage == "tg_nzb.stage.verifying" && s.done == 6_000_000 && s.total == 20_000_000).await;

    fake.state.lock().unwrap().history = vec![history("Completed", "", "")];
    let done = answered(watching).await;
    assert_eq!(done.status, "Completed");
}

#[tokio::test]
async fn a_slot_with_nothing_moved_shows_the_queue_stage_and_names_nothing_but_a_downloading_one_names_it() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    fake.state.lock().unwrap().queue = vec![slot("Paused", 1277.65, 1277.65, "TV.Show.S04E12.720p.HDTV.x264", &[])];
    let watching = watching(&fake, &ctx);

    until(&ctx, |s| s.detail.stage == "tg_nzb.stage.queuedl").await;
    let snapshot = ctx.progress.snapshot();
    assert_eq!(snapshot.detail.name, "");
    assert_eq!(snapshot.done, 0);

    fake.state.lock().unwrap().queue =
        vec![slot("Downloading", 1277.65, 1277.65, "TV.Show.S04E12.720p.HDTV.x264", &[])];
    until(&ctx, |s| s.detail.name == "TV.Show.S04E12.720p.HDTV.x264").await;
    let snapshot = ctx.progress.snapshot();
    assert_eq!(snapshot.detail.stage, "tg_nzb.stage.queuedl");

    fake.state.lock().unwrap().queue.clear();
    fake.state.lock().unwrap().history = vec![history("Completed", "", "")];
    answered(watching).await;
}

#[tokio::test]
async fn a_history_slot_that_failed_gives_sabnzbd_s_message() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    fake.state.lock().unwrap().history = vec![history("Failed", "", "Aborted, cannot be completed")];
    let error = run(&api(&fake), JOB, &ctx, POLL).await.unwrap_err();
    let TaskError::Failed { key, args, detail, .. } = error else { panic!("not a failure: {error:?}") };
    assert_eq!((key.as_str(), detail.as_str()), ("tg_nzb.failed", "Aborted, cannot be completed"));
    assert_eq!(args, &[("error".to_owned(), "Aborted, cannot be completed".to_owned())]);
}

#[tokio::test]
async fn an_alternative_job_is_a_duplicate() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    fake.state.lock().unwrap().queue = vec![slot("Downloading", 1277.65, 1271.58, "TV.Show.S04E13", &["ALTERNATIVE"])];
    let error = run(&api(&fake), JOB, &ctx, POLL).await.unwrap_err();
    let TaskError::Failed { key, detail, .. } = error else { panic!("not a failure: {error:?}") };
    assert_eq!((key.as_str(), detail.as_str()), ("tg_nzb.duplicate", "duplicated job"));
}

#[tokio::test]
async fn a_job_no_server_can_serve_fails_with_the_servers_error() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    {
        let mut state = fake.state.lock().unwrap();
        state.queue = vec![slot("Downloading", 100.0, 100.0, "movie", &[])];
        state.servers = vec![json!({"name": "main", "serveractive": false, "servererror": "481 refused"})];
    }
    let error = tokio::time::timeout(Duration::from_secs(10), watching(&fake, &env.ctx())).await.unwrap();
    assert!(format!("{:?}", error.unwrap().unwrap_err()).contains("481 refused"));
}
