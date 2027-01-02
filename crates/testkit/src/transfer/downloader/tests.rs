//! Tests that the downloader suite catches flawed and specifically broken downloaders, and that the fake saves HTTP
//! sources as fetched.

use std::path::PathBuf;

#[cfg(unix)]
use std::os::unix::fs::symlink;
#[cfg(windows)]
use std::os::windows::fs::symlink_file as symlink;

use rmlx_types::{FileEntry, FileKind};

use super::*;

async fn check_flawed(flaw: Flaw, rule: impl AsyncFnOnce(&dyn Downloader, &Env, &Source) -> Check) -> Check {
    check_flawed_on(fixture_source, flaw, rule).await
}

async fn check_flawed_on(
    source: fn(&Env) -> Source,
    flaw: Flaw,
    rule: impl AsyncFnOnce(&dyn Downloader, &Env, &Source) -> Check,
) -> Check {
    let env = Env::start().await.unwrap();
    let source = source(&env);
    rule(&FakeDownloader { flaw }, &env, &source).await
}

#[tokio::test]
async fn an_http_source_is_saved_as_fetched() {
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    let job = DownloadJob::owner(fixture_source(&env));
    let files = FakeDownloader::default().download(&job, &ctx).await.unwrap().files;
    assert_eq!(std::fs::read(ctx.folder.join(&files.files[0].path)).unwrap(), crate::fixture_bytes(65536));
}

#[tokio::test]
async fn the_suite_catches_each_broken_downloader() {
    let backwards = check_flawed(Flaw::ProgressBackwards, progress_never_goes_backwards).await;
    assert!(backwards.unwrap_err().contains("backwards"));
    let outside = check_flawed(Flaw::WritesOutside, writes_only_inside_its_folder).await;
    assert!(outside.unwrap_err().contains("outside"));
    let deaf = check_flawed_on(stalled_source, Flaw::IgnoresCancel, stops_within_2s_of_cancel).await;
    assert!(deaf.unwrap_err().contains("2 s"));
    let short = check_flawed(Flaw::Incomplete, progress_never_goes_backwards).await;
    assert_eq!(short.unwrap_err(), "progress ended at 65536 of 66560");
    let picky = check_flawed(Flaw::RefusesInput, accepts_its_source).await;
    assert!(picky.unwrap_err().contains("refuses"));
    let panics = check_flawed(Flaw::PanicsOnError, an_unwritable_folder_is_an_error).await;
    assert!(panics.unwrap_err().contains("panicked"));
    let panics = check_flawed(Flaw::PanicsOnError, a_dead_link_is_an_error).await;
    assert!(panics.unwrap_err().contains("panicked"));
    let blind = check_flawed(Flaw::SwallowsErrors, a_dead_link_is_an_error).await;
    assert!(blind.unwrap_err().contains("succeeded"));
    let panics = check_flawed(Flaw::PanicsOnError, a_refused_connection_is_an_error).await;
    assert!(panics.unwrap_err().contains("panicked"));
    let eager = check_flawed(Flaw::ConnectsEarly, holds_nothing_before_it_runs).await;
    assert!(eager.unwrap_err().contains("opened 1"));
    let lingering = check_flawed_on(stalled_source, Flaw::LeavesWorker, stops_within_2s_of_cancel).await;
    assert!(lingering.unwrap_err().contains("still working"));
}

enum Broken {
    FinishesAnyway,
    BlocksAfterCancel,
    WritesTwoUp,
    LinksTo(PathBuf),
    CountsTwice,
    Overcounts,
}

impl Provider for Broken {
    fn id(&self) -> &str {
        "broken"
    }
}

#[async_trait]
impl Downloader for Broken {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        match self {
            Self::FinishesAnyway => {
                let Source::Url(url) = &job.source else { unreachable!() };
                let body = get(url.expose()).await?;
                std::fs::write(ctx.folder.join("d.bin"), &body).unwrap();
                let size = body.len() as u64;
                Ok(FileSet::from(vec![FileEntry::new("d.bin", size, FileKind::Other)]).into())
            }
            Self::BlocksAfterCancel => {
                tokio::task::yield_now().await;
                std::thread::sleep(Duration::from_millis(2500));
                Err(TaskError::Cancelled)
            }
            Self::WritesTwoUp => {
                std::fs::write(ctx.folder.join("../../escaped"), "x").unwrap();
                Ok(FileSet::from(vec![write_file(ctx, "d.bin", Flaw::None).await?]).into())
            }
            Self::CountsTwice => {
                let file = write_file(ctx, "d.bin", Flaw::None).await?;
                ctx.progress.set_total(2 * file.size);
                ctx.progress.advance(file.size);
                Ok(FileSet::from(vec![file]).into())
            }
            Self::Overcounts => {
                let file = write_file(ctx, "d.bin", Flaw::None).await?;
                ctx.progress.set_total(file.size);
                ctx.progress.advance(file.size);
                Ok(FileSet::from(vec![file]).into())
            }
            Self::LinksTo(target) => {
                symlink(target, ctx.folder.join("d.bin")).unwrap();
                Ok(FileSet::from(vec![FileEntry::new("d.bin", 6, FileKind::Other)]).into())
            }
        }
    }
}

#[tokio::test]
async fn the_cancel_rule_wants_cancelled_within_2s() {
    let env = Env::start().await.unwrap();
    let check = async |d: Broken, source: Source| stops_within_2s_of_cancel(&d, &env, &source).await.unwrap_err();
    assert!(check(Broken::FinishesAnyway, fixture_source(&env)).await.contains("not Cancelled"));
    assert!(check(Broken::FinishesAnyway, stalled_source(&env)).await.contains("2 s"));
    assert!(check(Broken::BlocksAfterCancel, stalled_source(&env)).await.contains("2 s"));
}

#[tokio::test]
async fn the_progress_rule_sees_double_counting() {
    let env = Env::start().await.unwrap();
    let check = progress_never_goes_backwards(&Broken::CountsTwice, &env, &fixture_source(&env)).await;
    assert_eq!(check.unwrap_err(), "progress counted 8192 bytes for 4096 bytes of files");
    let check = progress_never_goes_backwards(&Broken::Overcounts, &env, &fixture_source(&env)).await;
    assert_eq!(check.unwrap_err(), "progress counted past its total of 4096");
}

#[tokio::test]
async fn the_folder_rule_sees_a_write_two_levels_up() {
    let env = Env::start().await.unwrap();
    let check = writes_only_inside_its_folder(&Broken::WritesTwoUp, &env, &fixture_source(&env)).await;
    assert!(check.unwrap_err().contains("outside"));
}

#[tokio::test]
async fn the_folder_rule_refuses_a_symlink_out() {
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("secret");
    std::fs::write(&target, "secret").unwrap();
    if symlink(&target, outside.path().join("probe")).is_err() {
        return;
    }
    let env = Env::start().await.unwrap();
    let check = writes_only_inside_its_folder(&Broken::LinksTo(target), &env, &fixture_source(&env)).await;
    assert!(check.unwrap_err().contains("not a file inside"));
}
