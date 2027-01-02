//! `count`: name, size, type, file and subfolder counts for a Drive link; `answer`: shapes them.

use rmlx_types::{Count, TaskCtx, TaskError};

use crate::auth::{self, Route};
use crate::download::count::{count as tally, failure};
use crate::download::walk::Tree;
use crate::remote::DriveRemote;

pub(super) async fn count(remote: &DriveRemote, link: &str, ctx: &TaskCtx) -> Result<Count, TaskError> {
    let bad_link = || TaskError::failed("dl_gdrive.bad_link", "no Drive id in the link");
    let (mut route, rest) = auth::route(link);
    let id = auth::file_id(rest).ok_or_else(bad_link)?;
    loop {
        let mut drive = remote.drive(route, ctx).await?;
        match tally(&mut drive, &id, None).await {
            Ok((name, tree)) => return Ok(answer(name, &tree)),
            Err(error) if error.not_found() && drive.auth.uses_accounts() && route != Route::Own => {
                tracing::error!("File not found. Trying with token.pickle...");
                route = Route::Token;
            }
            Err(error) => return Err(failure(&error)),
        }
    }
}

fn answer(name: String, tree: &Tree) -> Count {
    let (mime, folders) = if tree.folders.is_empty() {
        let mime = tree.files.first().map_or("File", |f| if f.mime.is_empty() { "File" } else { f.mime.as_str() });
        (Some(mime.to_owned()), 0)
    } else {
        (None, u64::try_from(tree.folders.len() - 1).unwrap_or(0))
    };
    Count { name, size: tree.size(), mime, files: u64::try_from(tree.files.len()).unwrap_or(u64::MAX), folders }
}
