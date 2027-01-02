//! `count`: the tree and name under a Drive id before any byte, with `failure` messages.

use rmlx_types::TaskError;

use crate::api::{Drive, DriveError};
use crate::download::walk::{self, Tree};

pub(crate) async fn count(drive: &mut Drive, id: &str, name: Option<&str>) -> Result<(String, Tree), DriveError> {
    let meta = drive.metadata(id).await?;
    let name = name.filter(|n| !n.is_empty()).map_or_else(|| meta.name.clone(), str::to_owned);
    tracing::info!(%name, "counting");
    let tree = walk::tree(drive, meta, name.clone()).await?;
    Ok((name, tree))
}

pub(crate) fn failure(error: &DriveError) -> TaskError {
    if error.not_found() {
        return TaskError::failed("dl_gdrive.not_found", error.to_string());
    }
    let text = error.to_string();
    TaskError::with_args("dl_gdrive.count_failed", &[("error", &text)], text.clone())
}
