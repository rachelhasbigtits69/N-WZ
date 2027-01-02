//! Tests ranged downloads and resume, cancel cleanup, private-address refusal and header precedence.

use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use rmlx_testkit::{Env, fixture_bytes};
use rmlx_types::{BasicAuth, DownloadJob, Downloader, Role, Secret, Source, TaskError};

use crate::Http;
use crate::testing::{Behaviour, serve};

fn http() -> Http {
    Http { min_split: 8 << 10, ..Http::new(false).retries(3, Duration::from_millis(10)) }
}

fn job(url: &str) -> DownloadJob {
    DownloadJob::owner(Source::Url(Secret::new(url)))
}

#[tokio::test]
async fn splits_into_ranges_resumes_a_dropped_one_and_takes_the_disposition_name() {
    let (env, len) = (Env::start().await.unwrap(), 64 << 10);
    let disposition = Some("attachment; filename*=UTF-8''%E2%82%AC%20rates.bin");
    let server = serve(len, Behaviour { ranges: true, drop_once: true, disposition, ..Behaviour::default() }).await;
    let ctx = env.ctx();
    let done = http().download(&job(&server.url), &ctx).await.unwrap();
    assert_eq!(done.files.files[0].path.to_str(), Some("€ rates.bin"));
    assert_eq!(std::fs::read(env.folder().join("€ rates.bin")).unwrap(), fixture_bytes(len));
    assert_eq!(server.connections.load(SeqCst), 9);
    let end = ctx.progress.snapshot();
    assert!(end.done == len as u64 && end.total == len as u64 && !ctx.progress.overcounted());

    let plain = serve(len, Behaviour::default()).await;
    let done = http().download(&job(&plain.url), &env.ctx()).await.unwrap();
    assert_eq!((done.files.files[0].path.to_str(), plain.connections.load(SeqCst)), (Some("file.bin"), 1));
}

#[tokio::test]
async fn cancel_stops_and_deletes_the_partial_file() {
    let env = Env::start().await.unwrap();
    let server = serve(64 << 10, Behaviour { stall: true, ..Behaviour::default() }).await;
    let ctx = env.ctx();
    let (cancel, progress) = (ctx.cancel.clone(), ctx.progress.clone());
    let watch = async move {
        while progress.snapshot().done == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        cancel.cancel();
    };
    let (http, job) = (http(), job(&server.url));
    let (out, ()) = tokio::join!(http.download(&job, &ctx), watch);
    assert!(matches!(out, Err(TaskError::Cancelled)));
    assert!(!env.folder().join("file.bin").exists());
}

#[tokio::test]
async fn a_user_cannot_reach_a_private_address() {
    let env = Env::start().await.unwrap();
    let server = serve(16, Behaviour::default()).await;
    let job = DownloadJob { role: Role::User, ..job(&server.url) };
    match http().download(&job, &env.ctx()).await {
        Err(TaskError::Failed { key, .. }) => assert_eq!(key, "dl_http.refused"),
        other => panic!("{other:?}"),
    }
    assert_eq!(server.connections.load(SeqCst), 0);
}

#[tokio::test]
async fn au_ap_win_over_the_link_login_and_h_can_replace_the_agent() {
    let env = Env::start().await.unwrap();
    let mut job = job("http://x:y@h/f");
    job.opts.auth = Some(BasicAuth { user: Some("u".into()), password: Some(Secret::new("p")) });
    job.opts.headers = vec![("User-Agent".into(), Secret::new("Mine/1"))];
    let mut url = rmlx_net::Url::parse("http://x:y@h/f").unwrap();
    let headers = crate::auth::headers(&job, &mut url, &env.ctx()).await.unwrap();
    assert_eq!(headers["authorization"], "Basic dTpw");
    assert_eq!(headers["user-agent"], "Mine/1");
    assert_eq!(url.as_str(), "http://h/f");
}
