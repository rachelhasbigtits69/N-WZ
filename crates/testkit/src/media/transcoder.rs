//! Contract suite for `Transcoder`. `transcoder_contract!`: progress, cancel, confinement and unwritable-folder rules;
//! `FakeTranscoder`: writes one output file.

use async_trait::async_trait;
use rmlx_types::{FileEntry, FileSet, MediaJob, Provider, TaskCtx, TaskError, Transcoder};

use crate::fake::{Flaw, write_file};
use crate::{Check, Env, rules};

#[macro_export]
macro_rules! transcoder_contract {
    ($new:expr, $job:expr) => {
        $crate::__contract!(transcoder_contract, media::transcoder, $new, $job;
            progress_never_goes_backwards, stops_within_2s_of_cancel, writes_only_inside_its_folder,
            an_unwritable_folder_is_an_error);
    };
}

type Job = (MediaJob, FileEntry);

pub async fn progress_never_goes_backwards(t: &dyn Transcoder, env: &Env, (job, file): &Job) -> Check {
    let ctx = env.ctx();
    rules::monotonic(&ctx, t.run(job, file, &ctx)).await?.map(drop).map_err(|e| e.to_string())
}

pub async fn stops_within_2s_of_cancel(t: &dyn Transcoder, env: &Env, (job, file): &Job) -> Check {
    let ctx = env.ctx();
    rules::stops_on_cancel(&ctx, t.run(job, file, &ctx)).await
}

pub async fn writes_only_inside_its_folder(t: &dyn Transcoder, env: &Env, (job, file): &Job) -> Check {
    let ctx = env.ctx();
    let files = t.run(job, file, &ctx).await.map_err(|e| e.to_string())?;
    rules::stays_in_folder(env, files.files.iter().map(|f| f.path.as_path()))
}

pub async fn an_unwritable_folder_is_an_error(t: &dyn Transcoder, env: &Env, (job, file): &Job) -> Check {
    let ctx = env.ctx();
    rules::break_folder(env)?;
    rules::fails_cleanly("transcoding into an unwritable folder", t.run(job, file, &ctx)).await
}

#[derive(Debug, Default)]
pub struct FakeTranscoder {
    flaw: Flaw,
}

impl Provider for FakeTranscoder {
    fn id(&self) -> &str {
        "fake-transcoder"
    }
}

#[async_trait]
impl Transcoder for FakeTranscoder {
    async fn run(&self, _: &MediaJob, _: &FileEntry, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        Ok(FileSet::from(vec![write_file(ctx, "output.mkv", self.flaw).await?]))
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::FileKind;

    use super::*;

    async fn check_flawed(flaw: Flaw, rule: impl AsyncFnOnce(&dyn Transcoder, &Env, &Job) -> Check) -> String {
        let env = Env::start().await.unwrap();
        let job = (MediaJob::Convert { kind: FileKind::Video, ext: "mkv".into() }, env.file("in.mp4", 64).unwrap());
        rule(&FakeTranscoder { flaw }, &env, &job).await.unwrap_err()
    }

    #[tokio::test]
    async fn the_suite_catches_each_broken_transcoder() {
        assert!(check_flawed(Flaw::ProgressBackwards, progress_never_goes_backwards).await.contains("backwards"));
        assert!(check_flawed(Flaw::WritesOutside, writes_only_inside_its_folder).await.contains("outside"));
        assert!(check_flawed(Flaw::IgnoresCancel, stops_within_2s_of_cancel).await.contains("2 s"));
        assert!(check_flawed(Flaw::PanicsOnError, an_unwritable_folder_is_an_error).await.contains("panicked"));
        assert!(check_flawed(Flaw::LeavesWorker, stops_within_2s_of_cancel).await.contains("still working"));
    }
}
