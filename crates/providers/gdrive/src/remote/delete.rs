//! `delete`: removes a Drive file, retrying with the bot's token when `unpermitted` or missing.

use rmlx_net::{Method, Request};
use rmlx_types::{TaskCtx, TaskError};

use crate::api::DriveError;
use crate::auth::{self, Route};
use crate::remote::DriveRemote;

pub(super) async fn delete(remote: &DriveRemote, link: &str, ctx: &TaskCtx) -> Result<(), TaskError> {
    let bad_link = || TaskError::failed("dl_gdrive.bad_link", "no Drive id in the link");
    let (mut route, rest) = auth::route(link);
    let id = auth::file_id(rest).ok_or_else(bad_link)?;
    loop {
        let mut drive = remote.drive(route, ctx).await?;
        let answer = match drive.url(&format!("/drive/v3/files/{id}"), &[("supportsAllDrives", "true")]) {
            Ok(url) => drive.send(|| Request::new(Method::DELETE, url.clone())).await,
            Err(error) => Err(error),
        };
        match answer {
            Ok(_) => return Ok(()),
            Err(error) if unpermitted(&error) => {
                if drive.auth.uses_accounts() && route != Route::Own {
                    tracing::error!("File not found. Trying with token.pickle...");
                    route = Route::Token;
                } else {
                    return Err(TaskError::failed("dl_gdrive.delete_not_found", error.to_string()));
                }
            }
            Err(error) => {
                let text = error.to_string();
                return Err(TaskError::with_args("dl_gdrive.failed", &[("error", &text)], text.clone()));
            }
        }
    }
}

fn unpermitted(error: &DriveError) -> bool {
    error.message.contains("File not found") || error.reason == "insufficientFilePermissions"
}
