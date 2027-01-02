//! Contract suite for `Compressor`. `compressor_contract!`: format listing, progress, cancel, folder confinement and
//! unwritable-folder rules; `FakeCompressor`: writes a small archive.

use async_trait::async_trait;
use rmlx_types::{ArchiveFormat, CompressJob, Compressor, FileSet, Provider, TaskCtx, TaskError};

use crate::fake::{Flaw, write_file};
use crate::{Check, Env, rules};

#[macro_export]
macro_rules! compressor_contract {
    ($new:expr, $job:expr) => {
        $crate::__contract!(compressor_contract, media::compressor, $new, $job;
            lists_its_format, progress_never_goes_backwards, stops_within_2s_of_cancel, writes_only_inside_its_folder,
            an_unwritable_folder_is_an_error);
    };
}

pub async fn lists_its_format(c: &dyn Compressor, _: &Env, job: &CompressJob) -> Check {
    if c.formats().contains(&job.format) {
        return Ok(());
    }
    Err(format!("{} does not list {:?}, the format its suite runs on", c.id(), job.format))
}

pub async fn progress_never_goes_backwards(c: &dyn Compressor, env: &Env, job: &CompressJob) -> Check {
    let ctx = env.ctx();
    rules::monotonic(&ctx, c.compress(job.clone(), &ctx)).await?.map(drop).map_err(|e| e.to_string())
}

pub async fn stops_within_2s_of_cancel(c: &dyn Compressor, env: &Env, job: &CompressJob) -> Check {
    let ctx = env.ctx();
    rules::stops_on_cancel(&ctx, c.compress(job.clone(), &ctx)).await
}

pub async fn writes_only_inside_its_folder(c: &dyn Compressor, env: &Env, job: &CompressJob) -> Check {
    let ctx = env.ctx();
    let files = c.compress(job.clone(), &ctx).await.map_err(|e| e.to_string())?;
    rules::stays_in_folder(env, files.files.iter().map(|f| f.path.as_path()))
}

pub async fn an_unwritable_folder_is_an_error(c: &dyn Compressor, env: &Env, job: &CompressJob) -> Check {
    let ctx = env.ctx();
    rules::break_folder(env)?;
    rules::fails_cleanly("compressing into an unwritable folder", c.compress(job.clone(), &ctx)).await
}

#[derive(Debug, Default)]
pub struct FakeCompressor {
    flaw: Flaw,
}

impl Provider for FakeCompressor {
    fn id(&self) -> &str {
        "fake-compressor"
    }
}

#[async_trait]
impl Compressor for FakeCompressor {
    fn formats(&self) -> &[ArchiveFormat] {
        use ArchiveFormat::*;
        if self.flaw == Flaw::RefusesInput { &[] } else { &[Zip, SevenZ, Tar, TarGz, TarXz, TarZst] }
    }

    async fn compress(&self, _: CompressJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        Ok(FileSet::from(vec![write_file(ctx, "archive.bin", self.flaw).await?]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn check_flawed(flaw: Flaw, rule: impl AsyncFnOnce(&dyn Compressor, &Env, &CompressJob) -> Check) -> String {
        let env = Env::start().await.unwrap();
        let files = FileSet::from(vec![env.file("a.bin", 64).unwrap()]);
        let (source, output) = ("a.bin".into(), "a.bin.zip".into());
        let job = CompressJob { files, source, output, format: ArchiveFormat::Zip, password: None, volume_size: None };
        rule(&FakeCompressor { flaw }, &env, &job).await.unwrap_err()
    }

    #[tokio::test]
    async fn the_suite_catches_each_broken_compressor() {
        assert!(check_flawed(Flaw::ProgressBackwards, progress_never_goes_backwards).await.contains("backwards"));
        assert!(check_flawed(Flaw::WritesOutside, writes_only_inside_its_folder).await.contains("outside"));
        assert!(check_flawed(Flaw::IgnoresCancel, stops_within_2s_of_cancel).await.contains("2 s"));
        assert!(check_flawed(Flaw::PanicsOnError, an_unwritable_folder_is_an_error).await.contains("panicked"));
        assert!(check_flawed(Flaw::LeavesWorker, stops_within_2s_of_cancel).await.contains("still working"));
        assert!(check_flawed(Flaw::RefusesInput, lists_its_format).await.contains("does not list"));
    }
}
