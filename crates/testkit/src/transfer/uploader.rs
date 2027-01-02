//! Contract suite for `Uploader`. `uploader_contract!`: destination, progress, cancel and confinement rules;
//! `FakeUploader`: stages a part file and returns a fake link.

use async_trait::async_trait;
use rmlx_types::{
    Accept, Destination, FileSet, Link, LinkKind, Provider, TaskCtx, TaskError, UploadJob, Uploaded, Uploader,
};

use crate::fake::{Flaw, accept, write_file};
use crate::{Check, Env, rules};

#[macro_export]
macro_rules! uploader_contract {
    ($new:expr, $upload:expr) => {
        $crate::__contract!(uploader_contract, transfer::uploader, $new, $upload;
            accepts_its_destination, progress_never_goes_backwards, stops_within_2s_of_cancel,
            writes_only_inside_its_folder);
    };
}

type Upload = (FileSet, Destination);

pub async fn accepts_its_destination(u: &dyn Uploader, _: &Env, (_, dest): &Upload) -> Check {
    match u.accepts(dest) {
        Accept::No => Err(format!("{} refuses the destination its suite runs on", u.id())),
        Accept::Yes(_) => Ok(()),
    }
}

pub async fn progress_never_goes_backwards(u: &dyn Uploader, env: &Env, (files, dest): &Upload) -> Check {
    let ctx = env.ctx();
    rules::monotonic(&ctx, u.upload(&UploadJob::owner(files.clone(), dest.clone()), &ctx))
        .await?
        .map(drop)
        .map_err(|e| e.to_string())
}

pub async fn stops_within_2s_of_cancel(u: &dyn Uploader, env: &Env, (files, dest): &Upload) -> Check {
    let ctx = env.ctx();
    rules::stops_on_cancel(&ctx, u.upload(&UploadJob::owner(files.clone(), dest.clone()), &ctx)).await
}

pub async fn writes_only_inside_its_folder(u: &dyn Uploader, env: &Env, (files, dest): &Upload) -> Check {
    let ctx = env.ctx();
    u.upload(&UploadJob::owner(files.clone(), dest.clone()), &ctx).await.map_err(|e| e.to_string())?;
    rules::stays_in_folder(env, [])
}

#[derive(Debug, Default)]
pub struct FakeUploader {
    flaw: Flaw,
}

impl Provider for FakeUploader {
    fn id(&self) -> &str {
        "fake-uploader"
    }
}

#[async_trait]
impl Uploader for FakeUploader {
    fn accepts(&self, _: &Destination) -> Accept {
        accept(self.flaw)
    }

    async fn upload(&self, _: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let part = write_file(ctx, "upload.part", self.flaw).await?;
        let link = Link {
            name: part.path.display().to_string(),
            url: "fake://uploaded".into(),
            kind: LinkKind::Cloud,
            size: Some(part.size),
        };
        Ok(Uploaded { links: vec![link], file_count: 1, ..Uploaded::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn check_flawed(flaw: Flaw, rule: impl AsyncFnOnce(&dyn Uploader, &Env, &Upload) -> Check) -> String {
        let env = Env::start().await.unwrap();
        let upload = (FileSet::from(vec![env.file("a.bin", 64).unwrap()]), Destination::Mega);
        rule(&FakeUploader { flaw }, &env, &upload).await.unwrap_err()
    }

    #[tokio::test]
    async fn the_suite_catches_each_broken_uploader() {
        assert!(check_flawed(Flaw::ProgressBackwards, progress_never_goes_backwards).await.contains("backwards"));
        assert!(check_flawed(Flaw::WritesOutside, writes_only_inside_its_folder).await.contains("outside"));
        assert!(check_flawed(Flaw::IgnoresCancel, stops_within_2s_of_cancel).await.contains("2 s"));
        assert!(check_flawed(Flaw::LeavesWorker, stops_within_2s_of_cancel).await.contains("still working"));
        assert!(check_flawed(Flaw::RefusesInput, accepts_its_destination).await.contains("refuses"));
    }
}
