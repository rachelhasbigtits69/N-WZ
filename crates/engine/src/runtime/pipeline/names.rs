//! The hook letting an advisor rename files once, after the last step and before upload, with a time limit. `rename`:
//! applies each safe name unless `-n`; `clean`: keeps a name in its folder, with the same extension, at most 255
//! bytes, never replacing another file.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use rmlx_types::{Advisor, FileSet, TaskCtx, TaskView};
use tracing::warn;

const WAIT: Duration = Duration::from_secs(10);

pub(super) async fn rename(advisor: &dyn Advisor, task: TaskView<'_>, ctx: &TaskCtx, mut files: FileSet) -> FileSet {
    if task.spec.opts.name.is_some() || files.files.is_empty() {
        return files;
    }
    let Ok(names) = tokio::time::timeout(WAIT, advisor.names(task, &files)).await else {
        warn!(task = ctx.id.0, "the names advisor took too long");
        return files;
    };
    for (index, name) in names {
        let Some(from) = files.files.get(index).filter(|e| e.part.is_none()).map(|e| e.path.clone()) else { continue };
        let Some(to) = clean(&from, &name) else { continue };
        if files.files.iter().any(|e| e.path == to) || tokio::fs::try_exists(ctx.folder.join(&to)).await.unwrap_or(true)
        {
            continue;
        }
        match tokio::fs::rename(ctx.folder.join(&from), ctx.folder.join(&to)).await {
            Ok(()) => files.files[index].path = to,
            Err(error) => warn!(%error, task = ctx.id.0, "a name from the advisor"),
        }
    }
    files
}

fn clean(path: &Path, name: &str) -> Option<PathBuf> {
    let name = name.rsplit(['/', '\\']).next()?.trim();
    let plain = matches!(Path::new(name).components().collect::<Vec<_>>()[..], [Component::Normal(_)]);
    if !plain || name.contains(':') || name.chars().any(char::is_control) || name.len() > 255 {
        return None;
    }
    (Path::new(name).extension() == path.extension()).then(|| path.with_file_name(name))
}
