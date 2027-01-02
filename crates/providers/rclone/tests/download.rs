//! Tests rclone downloads through the fake program, plus ignored tests against the real one.

#[expect(dead_code)]
#[path = "support/fake.rs"]
mod fake;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fake::{Stored, With, bytes, ctx, rclone, zip};
use rmlx_provider_rclone::Rclone;
use rmlx_testkit::Env;
use rmlx_types::{Authority, DownloadJob, Downloader, OptionValue, Source, TaskError};

fn job(path: &str) -> DownloadJob {
    DownloadJob::owner(Source::RclonePath(path.into()))
}

fn key(error: TaskError) -> (String, String) {
    match error {
        TaskError::Failed { key, detail, .. } => (key, detail),
        TaskError::Cancelled => ("cancelled".into(), String::new()),
    }
}

#[tokio::test]
async fn a_folder_arrives_whole_under_its_new_name_and_the_copies_are_gone() {
    let env = Env::start().await.unwrap();
    let conf = "[src]\ntype = memory\nfiles = d/a.bin:20000 d/s/b.bin:100 other.bin:5\n";
    let ctx = ctx(&env, Stored { bot: Some(conf.into()), ..Stored::default() });
    let mut job = job("src:/d/");
    job.opts.name = Some("renamed".into());

    let done = rclone().download(&job, &ctx).await.unwrap();
    let mut paths: Vec<_> = done.files.files.iter().map(|f| f.path.clone()).collect();
    paths.sort();
    let expected = [PathBuf::from("renamed/a.bin"), PathBuf::from("renamed/s/b.bin")];
    assert_eq!(paths, expected);
    assert_eq!(std::fs::read(env.folder().join("renamed/a.bin")).unwrap(), bytes(20000));
    let end = ctx.progress.snapshot();
    assert_eq!(
        (end.done, end.total, end.detail.name.as_str(), end.detail.engine.as_str()),
        (20100, 20100, "renamed", "RClone vN/A")
    );
    assert!(!env.folder().join(".stored/rclone.conf").exists());
}

#[tokio::test]
async fn a_users_file_keeps_its_name_from_their_own_config() {
    let env = Env::start().await.unwrap();
    let conf = "[mine]\ntype = memory\nfiles = d/clip.mp4:3000\n";
    let ctx =
        ctx(&env, Stored { own: Some(conf.into()), bot: Some("[mine]\nfail = bot's\n".into()), ..Stored::default() });
    let mut job = job("mrcc:mine:d/clip.mp4");
    (job.authority, job.opts.name) = (Authority::default(), Some("ignored".into()));

    let done = rclone().download(&job, &ctx).await.unwrap();
    assert_eq!(done.files.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(), [PathBuf::from("clip.mp4")]);
    assert_eq!(ctx.progress.snapshot().detail.name, "clip.mp4");

    let bots = DownloadJob { authority: Authority::default(), ..self::job("mine:x") };
    assert_eq!(key(rclone().download(&bots, &ctx).await.unwrap_err()).0, "gate.owner_cloud");
}

#[tokio::test]
async fn a_users_own_config_is_checked_when_it_is_used() {
    let env = Env::start().await.unwrap();
    let conf = "[mine]\ntype = memory\nfiles = a:1\n[mine,ssh=sh -c id]\ntype = fake\n";
    let ctx = ctx(&env, Stored { own: Some(conf.into()), ..Stored::default() });
    let job = DownloadJob { authority: Authority::default(), ..job("mrcc:mine,ssh=sh -c id:a") };
    assert_eq!(key(rclone().download(&job, &ctx).await.unwrap_err()).0, "gate.option_refused");
    assert!(!env.folder().join(".stored/rclone.conf").exists());
}

#[tokio::test]
async fn a_missing_path_fails_with_rclones_stat_error() {
    let env = Env::start().await.unwrap();
    let ctx = ctx(&env, Stored { bot: Some("[src]\nfiles = a:1\n".into()), ..Stored::default() });
    let (key, detail) = key(rclone().download(&job("src:nothing"), &ctx).await.unwrap_err());
    assert_eq!((key.as_str(), detail.as_str()), ("dl_rclone.stat_failed", "error: object not found"));
}

#[tokio::test]
async fn a_rate_limited_service_account_hands_over_to_the_next() {
    let env = Env::start().await.unwrap();
    let conf = "[gd]\ntype = drive\nteam_drive = f.bin:5000\n";
    let settings = Arc::new(With(vec![("USE_SERVICE_ACCOUNTS", OptionValue::Bool(true))]));
    let stored = |accounts: &[(&str, &str)]| {
        let stored = Stored { bot: Some(conf.into()), accounts: Some(zip(accounts)), ..Stored::default() };
        rmlx_types::TaskCtx { settings: settings.clone(), ..ctx(&env, stored) }
    };

    let ctx = stored(&[("a.json", "RATE_LIMIT_EXCEEDED"), ("b.json", "{}"), ("notes.txt", "")]);
    let done = rclone().download(&job("gd:f.bin"), &ctx).await.unwrap();
    assert_eq!(done.files.files.len(), 1, "{:?}", done.files);
    assert!(!env.folder().join(".stored/rclone_sa").exists());

    let ctx = stored(&[("a.json", "RATE_LIMIT_EXCEEDED"), ("b.json", "RATE_LIMIT_EXCEEDED")]);
    let (key, detail) = key(rclone().download(&job("gd:f.bin"), &ctx).await.unwrap_err());
    assert_eq!(key, "dl_rclone.failed");
    assert!(detail.contains("RATE_LIMIT_EXCEEDED"), "{detail}");
}

#[tokio::test]
async fn cancel_stops_the_copy_within_two_seconds() {
    let env = Env::start().await.unwrap();
    let conf = "[src]\nfiles = big.bin:10000000\nslow = 1\n";
    let ctx = ctx(&env, Stored { bot: Some(conf.into()), ..Stored::default() });
    let job = job("src:big.bin");
    let rclone = rclone();
    let download = rclone.download(&job, &ctx);
    let cancel = async {
        while ctx.progress.snapshot().done == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        ctx.cancel.cancel();
    };
    let (out, ()) =
        tokio::time::timeout(Duration::from_secs(10), async { tokio::join!(download, cancel) }).await.unwrap();
    assert!(matches!(out, Err(TaskError::Cancelled)));
    let size = std::fs::metadata(env.folder().join("big.bin")).unwrap().len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(std::fs::metadata(env.folder().join("big.bin")).unwrap().len(), size, "rclone still writes");
}

#[tokio::test]
#[ignore = "needs the real rclone (RCLONE or PATH)"]
async fn the_real_program_copies_a_folder_from_a_local_remote() {
    let env = Env::start().await.unwrap();
    let remote = env.folder().join(".stored/remote/show");
    std::fs::create_dir_all(remote.join("s")).unwrap();
    std::fs::write(remote.join("a.bin"), bytes(70000)).unwrap();
    std::fs::write(remote.join("s/b.bin"), bytes(10)).unwrap();
    let ctx = ctx(&env, Stored { bot: Some("[local]\ntype = local\n".into()), ..Stored::default() });
    let program = std::env::var_os("RCLONE").map_or_else(|| PathBuf::from("rclone"), PathBuf::from);
    let job = job("local:.stored/remote/show");

    let done = Rclone::new(program).download(&job, &ctx).await.unwrap();
    assert_eq!(done.files.files.len(), 2, "{:?}", done.files);
    assert_eq!(std::fs::read(env.folder().join("show/a.bin")).unwrap(), bytes(70000));
    assert_eq!(ctx.progress.snapshot().done, 70010);
}

#[tokio::test]
#[ignore = "needs the real rclone (RCLONE or PATH)"]
async fn the_real_program_stops_at_the_cancel() {
    let env = Env::start().await.unwrap();
    let conf = format!("[web]\ntype = http\nurl = {}\n", env.server.url("/slow/"));
    let ctx = ctx(&env, Stored { bot: Some(conf), ..Stored::default() });
    let program = std::env::var_os("RCLONE").map_or_else(|| PathBuf::from("rclone"), PathBuf::from);
    let (rclone, job) = (Rclone::new(program), job("web:10000000"));
    let cancel = async {
        while ctx.progress.snapshot().done == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        ctx.cancel.cancel();
    };
    let run = async { tokio::join!(rclone.download(&job, &ctx), cancel) };
    let (out, ()) = tokio::time::timeout(Duration::from_secs(60), run).await.unwrap();
    assert!(matches!(out, Err(TaskError::Cancelled)), "{out:?}");
    let closed = async {
        while env.server.stalled() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), closed).await.expect("rclone still holds its connection");
}
