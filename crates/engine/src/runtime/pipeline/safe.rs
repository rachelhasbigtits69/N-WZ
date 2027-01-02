//! Only regular files inside the task folder go on, so a tool's link to `config.toml` is never uploaded. `regular`:
//! opens each file beneath the folder without following links, failing the task otherwise.

use rmlx_tools::files::beneath;
use rmlx_types::{FileSet, TaskCtx, TaskError};

pub(super) async fn regular(ctx: &TaskCtx, files: &FileSet) -> Result<(), TaskError> {
    let folder = ctx.folder.clone();
    let paths: Vec<_> = files.files.iter().map(|f| f.part.as_ref().map_or(&f.path, |p| &p.source).clone()).collect();
    let check = move || {
        paths.into_iter().find_map(|path| beneath(&folder, &path).err().map(|e| format!("{}: {e}", path.display())))
    };
    match tokio::task::spawn_blocking(check).await {
        Ok(None) => Ok(()),
        Ok(Some(detail)) => Err(TaskError::failed("pipeline.unsafe_file", detail)),
        Err(error) => Err(TaskError::failed("pipeline.panicked", error.to_string())),
    }
}
