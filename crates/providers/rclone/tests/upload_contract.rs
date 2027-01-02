//! Runs the uploader contract suite for `rclone` against the fake program.

#[expect(dead_code)]
#[path = "support/fake.rs"]
mod fake;

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use fake::{Stored, With};
use rmlx_provider_rclone::RcloneUpload;
use rmlx_testkit::uploader_contract;
use rmlx_types::{Accept, Destination, FileSet, Provider, TaskCtx, TaskError, UploadJob, Uploaded, Uploader};

struct OnFake;

impl Provider for OnFake {
    fn id(&self) -> &str {
        "rclone"
    }
}

#[async_trait]
impl Uploader for OnFake {
    fn accepts(&self, dest: &Destination) -> Accept {
        upload().accepts(dest)
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let stored = Stored { folder: ctx.folder.clone(), bot: Some("[dst]\ntype = s3\n".into()), ..Stored::default() };
        upload().upload(job, &TaskCtx { files: Arc::new(stored), ..ctx.clone() }).await
    }
}

fn upload() -> RcloneUpload {
    RcloneUpload::new(PathBuf::from(env!("CARGO_BIN_EXE_fake-rclone")), Arc::new(With(vec![])))
}

uploader_contract!(|_| OnFake, |env| (
    FileSet::from(vec![env.file("a.bin", 65536).unwrap()]),
    Destination::Rclone { path: Some("dst:up".into()) }
));
