//! Tests downloads and cancel against real MEGA with the SDK built in, using test links from the environment.

use std::time::{Duration, Instant};

use rmlx_testkit::Env;
use rmlx_types::{DownloadJob, Downloader, Secret, Source, TaskError};

use super::Mega;

fn job(var: &str) -> Option<DownloadJob> {
    let link = std::env::var(var).ok().filter(|link| !link.is_empty())?;
    Some(DownloadJob::owner(Source::MegaLink(Secret::new(link))))
}

#[tokio::test]
#[ignore = "network: MEGA_TEST_BIG_LINK"]
async fn a_download_cancelled_at_10_percent_ends_within_5_s_and_leaves_no_cache() {
    let Some(job) = job("MEGA_TEST_BIG_LINK") else { return };
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    let (mega, progress, cancel) = (Mega::default(), ctx.progress.clone(), ctx.cancel.clone());
    let watch = async {
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            let seen = progress.snapshot();
            if (seen.total > 0 && seen.done >= seen.total / 10) || Instant::now() > deadline {
                break seen;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    let download = mega.download(&job, &ctx);
    tokio::pin!(download);
    let seen = tokio::select! {
        out = &mut download => panic!("ended before 10 %: {out:?}"),
        seen = watch => seen,
    };
    assert!(seen.total >= 10 << 20 && seen.done < seen.total, "{seen:?}");
    assert!(seen.detail.engine.starts_with("MegaSDK v"), "{seen:?}");
    cancel.cancel();
    let started = Instant::now();
    assert_eq!(download.await.unwrap_err(), TaskError::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert!(!env.folder().join(".mega_sdk").exists());
}

#[tokio::test]
#[ignore = "network: MEGA_TEST_SUBFOLDER_LINK"]
async fn a_subfolder_link_downloads_its_files() {
    let Some(job) = job("MEGA_TEST_SUBFOLDER_LINK") else { return };
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    let mega = Mega::default();
    let files = mega.download(&job, &ctx).await.unwrap().files;
    assert!(!files.files.is_empty());
    for file in &files.files {
        assert_eq!(std::fs::metadata(env.folder().join(&file.path)).unwrap().len(), file.size, "{file:?}");
    }
    assert_eq!(files.total_size(), ctx.progress.snapshot().total);
    assert!(!env.folder().join(".mega_sdk").exists());
    let _held = mega.active.reserve(std::env::var("MEGA_TEST_SUBFOLDER_LINK").unwrap().as_str()).unwrap();
    let again = mega.download(&job, &env.ctx()).await.unwrap_err();
    assert!(matches!(&again, TaskError::Failed { key, .. } if key == "tg_mega.already"), "{again:?}");
}
