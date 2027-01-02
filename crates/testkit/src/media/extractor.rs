//! Contract suite for `Extractor`. `extractor_contract!`: handling, progress, cancel, folder confinement and
//! unwritable-folder rules; `FakeExtractor`: extracts one small file.

use async_trait::async_trait;
use rmlx_types::{Accept, ExtractJob, Extractor, FileEntry, FileSet, Provider, TaskCtx, TaskError};

use crate::fake::{Flaw, accept, write_file};
use crate::{Check, Env, rules};

#[macro_export]
macro_rules! extractor_contract {
    ($new:expr, $archive:expr) => {
        $crate::__contract!(extractor_contract, media::extractor, $new, $archive;
            handles_its_archive, progress_never_goes_backwards, stops_within_2s_of_cancel,
            writes_only_inside_its_folder, an_unwritable_folder_is_an_error);
    };
}

pub async fn handles_its_archive(x: &dyn Extractor, _: &Env, archive: &FileEntry) -> Check {
    match x.handles(archive) {
        Accept::No => Err(format!("{} refuses the archive its suite runs on", x.id())),
        Accept::Yes(_) => Ok(()),
    }
}

pub async fn progress_never_goes_backwards(x: &dyn Extractor, env: &Env, archive: &FileEntry) -> Check {
    let ctx = env.ctx();
    rules::monotonic(&ctx, x.extract(&job(archive), &ctx)).await?.map(drop).map_err(|e| e.to_string())
}

pub async fn stops_within_2s_of_cancel(x: &dyn Extractor, env: &Env, archive: &FileEntry) -> Check {
    let ctx = env.ctx();
    rules::stops_on_cancel(&ctx, x.extract(&job(archive), &ctx)).await
}

pub async fn writes_only_inside_its_folder(x: &dyn Extractor, env: &Env, archive: &FileEntry) -> Check {
    let ctx = env.ctx();
    let files = x.extract(&job(archive), &ctx).await.map_err(|e| e.to_string())?;
    rules::stays_in_folder(env, files.files.iter().map(|f| f.path.as_path()))
}

pub async fn an_unwritable_folder_is_an_error(x: &dyn Extractor, env: &Env, archive: &FileEntry) -> Check {
    let ctx = env.ctx();
    rules::break_folder(env)?;
    rules::fails_cleanly("extracting into an unwritable folder", x.extract(&job(archive), &ctx)).await
}

fn job(archive: &FileEntry) -> ExtractJob {
    ExtractJob { archive: archive.clone(), into: "extracted".into(), password: None, limit: None }
}

#[derive(Debug, Default)]
pub struct FakeExtractor {
    flaw: Flaw,
}

impl Provider for FakeExtractor {
    fn id(&self) -> &str {
        "fake-extractor"
    }
}

#[async_trait]
impl Extractor for FakeExtractor {
    fn handles(&self, _: &FileEntry) -> Accept {
        accept(self.flaw)
    }

    async fn extract(&self, _: &ExtractJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        Ok(FileSet::from(vec![write_file(ctx, "extracted.bin", self.flaw).await?]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn check_flawed(flaw: Flaw, rule: impl AsyncFnOnce(&dyn Extractor, &Env, &FileEntry) -> Check) -> String {
        let env = Env::start().await.unwrap();
        let archive = env.file("a.zip", 64).unwrap();
        rule(&FakeExtractor { flaw }, &env, &archive).await.unwrap_err()
    }

    #[tokio::test]
    async fn the_suite_catches_each_broken_extractor() {
        assert!(check_flawed(Flaw::ProgressBackwards, progress_never_goes_backwards).await.contains("backwards"));
        assert!(check_flawed(Flaw::WritesOutside, writes_only_inside_its_folder).await.contains("outside"));
        assert!(check_flawed(Flaw::IgnoresCancel, stops_within_2s_of_cancel).await.contains("2 s"));
        assert!(check_flawed(Flaw::PanicsOnError, an_unwritable_folder_is_an_error).await.contains("panicked"));
        assert!(check_flawed(Flaw::LeavesWorker, stops_within_2s_of_cancel).await.contains("still working"));
        assert!(check_flawed(Flaw::RefusesInput, handles_its_archive).await.contains("refuses"));
    }
}
