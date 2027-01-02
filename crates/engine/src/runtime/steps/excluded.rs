//! The step removing downloaded files with an excluded extension, except yt-dlp's thumbnails.

use std::path::Component;

use async_trait::async_trait;
use rmlx_types::names::{excluded_extensions, has_extension};
use rmlx_types::{FileSet, Step, StepId, TaskCtx, TaskError, TaskView};
use tracing::warn;

pub(super) struct Excluded;

#[async_trait]
impl Step for Excluded {
    fn id(&self) -> StepId {
        StepId::RemoveExcluded
    }

    fn wanted(&self, _task: TaskView<'_>) -> bool {
        true
    }

    async fn run(&self, task: TaskView<'_>, ctx: &TaskCtx, mut files: FileSet) -> Result<FileSet, TaskError> {
        let excluded = excluded_extensions(task.settings);
        let excluded: Vec<&str> = excluded.iter().map(String::as_str).collect();
        let mut kept = Vec::with_capacity(files.files.len());
        for entry in files.files {
            let thumb = entry.path.components().any(|c| c == Component::Normal("yt-dlp-thumb".as_ref()));
            let name = entry.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if entry.part.is_some() || thumb || !has_extension(&name, &excluded) {
                kept.push(entry);
                continue;
            }
            if let Err(error) = tokio::fs::remove_file(ctx.folder.join(&entry.path)).await {
                warn!(%error, file = %entry.path.display(), "an excluded file wasn't removed");
            }
        }
        files.files = kept;
        Ok(files)
    }
}
