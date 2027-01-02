//! `/del`: deletes a Drive link or id's file or folder, then removes the command and reply after a wait.

use std::sync::Arc;

use rmlx_engine::args::link::classify;
use rmlx_engine::core::CoreError;
use rmlx_types::{RemoteRef, Source};

use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError};
use crate::ui::render::{self, Rendered};

const AUTO_DELETE: u64 = 90;

pub fn delete(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { run(ctx, call).await })
}

async fn run(ctx: Arc<Ctx>, call: Call) -> Result<(), HandlerError> {
    let rendered = match super::count::link(&call).filter(|l| matches!(classify(l), Some(Source::GDriveId(_)))) {
        Some(link) => {
            match ctx.core.remote_delete(&call.actor, Some(call.message.at.chat), RemoteRef::Drive(link)).await {
                Ok(()) => Rendered::title(call.tr.get("tg_drive.del.deleted", &[])),
                Err(error @ CoreError::Upload(_)) => {
                    Rendered::title(call.tr.get("tg_drive.del.failed", &[])).note(render::error(&call.tr, &error))
                }
                Err(error) => return Err(error.into()),
            }
        }
        None => super::how(&ctx, &call, "tg_drive.del"),
    };
    let reply = ctx.reply(&call.message, &rendered).await?;
    ctx.fade([call.message.at, reply], AUTO_DELETE);
    Ok(())
}
