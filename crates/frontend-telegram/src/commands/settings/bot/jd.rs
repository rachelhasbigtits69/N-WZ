//! The JDownloader Sync button. `press`: answers the callback first, then syncs, since syncing outlasts the callback
//! wait; a sync that fails is told in a message of its own.

use super::{View, answer};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::render::{self, Rendered};

pub(super) async fn press(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    answer(v, press, &v.tr.get("tg_jd.sync_started", &[]), true).await?;
    if let Err(error) = v.ctx.core.sync_daemon(&v.actor, Some(v.chat), "jdownloader").await {
        tracing::warn!(%error, "JDownloader Sync failed");
        let failed = Rendered::title(v.tr.get("tg_jd.sync_failed", &[])).note(render::error(v.tr, &error));
        v.ctx.transport.send(v.chat, Some(press.callback.message.id), &failed).await?;
    }
    Ok(())
}
