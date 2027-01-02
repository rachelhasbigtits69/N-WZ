//! A seeding task: the seeder runs beside the steps and upload. `Seeding`: stops the seeder on drop, and its failure
//! still leaves the task done; `seed_copy`: linked copies for the steps so seeded files stay unchanged, never through
//! a link.

use std::path::Path;

use rmlx_types::{FileEntry, FileSet, TaskCtx, TaskError};
use tokio::task::JoinHandle;
use tracing::warn;

use crate::runtime::files::copy_into;

pub(super) struct Seeding(pub(super) JoinHandle<Result<(), TaskError>>);

impl Seeding {
    pub(super) async fn wait(mut self) {
        match (&mut self.0).await {
            Ok(Ok(()) | Err(TaskError::Cancelled)) => {}
            Ok(Err(error)) => warn!(%error, "seeding ended early"),
            Err(error) => warn!(%error, "the seeder panicked"),
        }
    }
}

impl Drop for Seeding {
    fn drop(&mut self) {
        self.0.abort();
    }
}

const SEED_COPY: &str = ".seed-copy";

pub(super) async fn seed_copy(ctx: &TaskCtx, files: FileSet) -> Result<FileSet, TaskError> {
    let folder = ctx.folder.clone();
    let copy = move || -> std::io::Result<FileSet> {
        let mut copied = Vec::with_capacity(files.files.len());
        for entry in files.files {
            let to = Path::new(SEED_COPY).join(&entry.path);
            if rmlx_tools::files::link(&folder, &entry.path, &to).is_err() {
                copy_into(&folder, rmlx_tools::files::beneath(&folder, &entry.path)?, &to)?;
            }
            copied.push(FileEntry { path: to, ..entry });
        }
        Ok(FileSet { files: copied, base: Path::new(SEED_COPY).join(&files.base), source: files.source })
    };
    let failed = |e: &dyn std::fmt::Display| TaskError::failed("core.unavailable", e.to_string());
    tokio::task::spawn_blocking(copy).await.map_err(|e| failed(&e))?.map_err(|e| failed(&e))
}
