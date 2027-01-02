//! Tests that cancelling mid-transfer stops requests at once; removing the task folder is the core's job.

#[allow(dead_code)]
#[path = "support/drive.rs"]
mod drive;

use std::future::poll_fn;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use drive::{FakeDrive, OnFake, Stored, file, pickle};
use rmlx_testkit::Env;
use rmlx_types::{DownloadJob, Downloader, Source, TaskError};

#[tokio::test]
async fn a_cancel_mid_transfer_serves_no_further_request() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([("stall", file("movie.mkv", None, &[7; 2000]))]);
    let stored =
        Stored { bot_token: Some(pickle("bot", &drive.token_uri())), folder: env.folder(), ..Stored::default() };
    let on = OnFake { stored: Arc::new(stored), drive };
    let ctx = env.ctx();
    let job = DownloadJob::owner(Source::GDriveId("https://drive.google.com/file/d/stall/view".into()));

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

    let seen = on.drive.seen().len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(on.drive.seen().len(), seen, "the fake still got requests after the cancel");
}
