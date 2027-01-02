//! Tests that the engine names the locked VaeGram version that a cancelled download frees its file, and that
//! the bot takes over from a helper that can't read it.

use std::future::poll_fn;
use std::pin::pin;

use rmlx_testkit::{Env, downloader_contract};
use rmlx_types::{ChatRef, DownloadJob, Downloader, TaskError};

use super::testing::{SIZE, broken, pool, source};
use super::{Busy, Loads, TgDownloader};

fn downloader() -> TgDownloader {
    TgDownloader { pool: Some(pool()), busy: Busy::default(), loads: Loads::default() }
}

downloader_contract!(|_| downloader(), |_| source());

#[test]
fn the_engine_names_the_locked_vaegram() {
    let version = super::ENGINE.trim_start_matches("VaeGram v");
    let lock = include_str!("../../../../../Cargo.lock");
    assert!(
        lock.contains(&format!(
            "name = \"vaegram\"
version = \"{version}\"
"
        )),
        "update ENGINE to the locked vaegram"
    );
}

#[tokio::test]
async fn a_cancel_mid_transfer_frees_the_file_for_the_next_download() {
    let env = Env::start().await.unwrap();
    let on = downloader();
    let ctx = env.ctx();
    let job = DownloadJob::owner(source());
    let mut call = pin!(on.download(&job, &ctx));
    let done = poll_fn(|cx| {
        let poll = call.as_mut().poll(cx);
        if poll.is_pending() && ctx.progress.snapshot().done > 0 {
            ctx.cancel.cancel();
        }
        poll
    })
    .await;
    assert!(matches!(done, Err(TaskError::Cancelled)), "cancel ended in something else");

    let again = env.ctx();
    on.download(&DownloadJob::owner(source()), &again).await.unwrap();
    assert_eq!(again.progress.snapshot().done, SIZE as u64);
}

#[tokio::test]
async fn the_bot_downloads_the_file_when_every_hyperdl_helper_fails() {
    let env = Env::start().await.unwrap();
    let on = TgDownloader { pool: Some(broken()), busy: Busy::default(), loads: Loads::default() };
    let ctx = env.ctx();
    let job = DownloadJob { upload_chat: Some(ChatRef { chat: -5, thread: None }), ..DownloadJob::owner(source()) };
    on.download(&job, &ctx).await.unwrap();
    assert_eq!(std::fs::read(env.folder().join("movie.mkv")).unwrap(), rmlx_testkit::fixture_bytes(SIZE));
    let seen = ctx.progress.snapshot();
    assert_eq!((seen.done, seen.detail.engine.as_str()), (SIZE as u64, super::ENGINE));
}
