//! Contract suite for `Thumbnailer`. `thumbnailer_contract!`: progress, cancel, confinement, screenshot count and
//! unwritable-folder rules; `FakeThumbnailer`: writes small images.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use rmlx_types::{
    FileEntry, LeechKind, LeechMedia, Provider, TaskCtx, TaskError, ThumbKind, ThumbRequest, Thumbnailer,
};

use crate::fake::{Flaw, write_file};
use crate::{Check, Env, rules};

const SHOTS: u32 = 3;

#[macro_export]
macro_rules! thumbnailer_contract {
    ($new:expr, $file:expr) => {
        $crate::__contract!(thumbnailer_contract, media::thumbnailer, $new, $file;
            progress_never_goes_backwards, stops_within_2s_of_cancel, writes_only_inside_its_folder,
            an_unwritable_folder_is_an_error, at_most_the_screenshots_asked);
    };
}

pub async fn progress_never_goes_backwards(t: &dyn Thumbnailer, env: &Env, file: &Path) -> Check {
    let ctx = env.ctx();
    rules::monotonic(&ctx, t.screenshots(file, SHOTS, &ctx)).await?.map(drop).map_err(|e| e.to_string())
}

pub async fn stops_within_2s_of_cancel(t: &dyn Thumbnailer, env: &Env, file: &Path) -> Check {
    let ctx = env.ctx();
    rules::stops_on_cancel(&ctx, t.screenshots(file, SHOTS, &ctx)).await
}

pub async fn writes_only_inside_its_folder(t: &dyn Thumbnailer, env: &Env, file: &Path) -> Check {
    let ctx = env.ctx();
    let thumbnail = t.thumbnail(file, ThumbKind::MidFrame, &ctx).await.map_err(|e| e.to_string())?;
    let shots = t.screenshots(file, SHOTS, &ctx).await.map_err(|e| e.to_string())?;
    rules::stays_in_folder(env, shots.iter().chain([&thumbnail]).map(PathBuf::as_path))
}

pub async fn at_most_the_screenshots_asked(t: &dyn Thumbnailer, env: &Env, file: &Path) -> Check {
    let shots = t.screenshots(file, SHOTS, &env.ctx()).await.map_err(|e| e.to_string())?;
    if shots.len() > SHOTS as usize {
        return Err(format!("asked for {SHOTS} screenshots, got {}", shots.len()));
    }
    Ok(())
}

pub async fn an_unwritable_folder_is_an_error(t: &dyn Thumbnailer, env: &Env, file: &Path) -> Check {
    let ctx = env.ctx();
    rules::break_folder(env)?;
    rules::fails_cleanly("making a thumbnail into an unwritable folder", t.thumbnail(file, ThumbKind::MidFrame, &ctx))
        .await
}

#[derive(Debug, Default)]
pub struct FakeThumbnailer {
    flaw: Flaw,
}

impl Provider for FakeThumbnailer {
    fn id(&self) -> &str {
        "fake-thumbnailer"
    }
}

#[async_trait]
impl Thumbnailer for FakeThumbnailer {
    async fn thumbnail(&self, _: &Path, _: ThumbKind, ctx: &TaskCtx) -> Result<PathBuf, TaskError> {
        Ok(ctx.folder.join(write_file(ctx, "thumb.jpg", self.flaw).await?.path))
    }

    async fn leech_thumb(&self, _: &FileEntry, _: &ThumbRequest, ctx: &TaskCtx) -> Result<LeechMedia, TaskError> {
        let thumbnail = Some(write_file(ctx, "thumb.jpg", self.flaw).await?.path);
        let (duration, width, height, performer, title) = (None, None, None, None, None);
        Ok(LeechMedia { kind: LeechKind::Document, duration, width, height, performer, title, thumbnail })
    }

    async fn screenshots(&self, _: &Path, count: u32, ctx: &TaskCtx) -> Result<Vec<PathBuf>, TaskError> {
        let count = count + u32::from(self.flaw == Flaw::OverLimit);
        let mut shots = Vec::new();
        for i in 0..count {
            shots.push(write_file(ctx, &format!("shot-{i}.jpg"), self.flaw).await?.path);
        }
        Ok(shots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn check_flawed(flaw: Flaw, rule: impl AsyncFnOnce(&dyn Thumbnailer, &Env, &Path) -> Check) -> String {
        let env = Env::start().await.unwrap();
        let file = env.folder().join(env.file("a.mkv", 64).unwrap().path);
        rule(&FakeThumbnailer { flaw }, &env, &file).await.unwrap_err()
    }

    #[tokio::test]
    async fn the_suite_catches_each_broken_thumbnailer() {
        assert!(check_flawed(Flaw::ProgressBackwards, progress_never_goes_backwards).await.contains("backwards"));
        assert!(check_flawed(Flaw::WritesOutside, writes_only_inside_its_folder).await.contains("outside"));
        assert!(check_flawed(Flaw::IgnoresCancel, stops_within_2s_of_cancel).await.contains("2 s"));
        assert!(check_flawed(Flaw::PanicsOnError, an_unwritable_folder_is_an_error).await.contains("panicked"));
        assert!(check_flawed(Flaw::LeavesWorker, stops_within_2s_of_cancel).await.contains("still working"));
        assert!(check_flawed(Flaw::OverLimit, at_most_the_screenshots_asked).await.contains("got 4"));
    }
}
