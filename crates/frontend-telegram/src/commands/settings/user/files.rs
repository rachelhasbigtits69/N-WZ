//! The file settings: thumbnail, rclone config, token pickle and cookie file. `ask`: prompts for the file and deletes
//! the user's message; `store`: downloads it and stores it through the core's checks; `remove`: drops it; `view`: sends
//! the thumbnail back. A thumbnail must be an image, and is kept as a JPEG.

use rmlx_engine::core::CoreError;
use rmlx_types::StoredFile;
use tracing::warn;

use super::{Values, View, edit, not_saved};
use crate::client::transport::Message;
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::input::Wanted;
use crate::ui::render::{self, Rendered};

const LIMIT: u64 = 20 << 20;

pub(super) async fn ask(v: &View<'_>, press: &Press, key: &str) -> Result<(), HandlerError> {
    v.answer(press, "", false).await?;
    let wanted = if key == "THUMBNAIL" { Wanted::Photo } else { Wanted::Document };
    let Some(message) = edit::prompt(v, press, key, &format!("ask.{key}"), &format!("example.{key}"), wanted).await?
    else {
        return Ok(());
    };
    let stored = store(v, key, &message).await;
    if let Err(error) = v.ctx.transport.delete(message.at).await {
        warn!(%error, "the user's file wasn't deleted");
    }
    if let Err(why) = stored {
        v.ctx.transport.send(press.callback.message.chat, None, &not_saved(v, why)).await?;
    }
    v.show(press, &edit::screen(v, &v.values().await?, key)).await
}

pub(super) async fn store(v: &View<'_>, key: &str, message: &Message) -> Result<(), Rendered> {
    let Some(file) = Values::file(key) else { return Ok(()) };
    let size = message.document.as_ref().map(|d| d.size).or(message.photo.as_ref().map(|p| p.size));
    let bytes = if size.is_some_and(|size| size > LIMIT) {
        Err(v.t("bad.too_big"))
    } else {
        let bytes = v.ctx.transport.download(message.at, LIMIT).await;
        bytes.map_err(|e| v.ta("bad.download", &[("why", &render::untold(v.tr, &e))]))
    };
    let bytes = bytes?;
    match v.ctx.core.put_user_file(&v.actor, Some(v.chat), file, Some(&bytes)).await {
        Ok(()) => Ok(()),
        Err(CoreError::Refused(r)) if file == StoredFile::Thumbnail && r.key == "core.bad_file" => {
            Err(v.t("bad.thumbnail").into())
        }
        Err(e) => Err(render::error(v.tr, &e)),
    }
}

pub(super) async fn remove(v: &View<'_>, press: &Press, key: &str) -> Result<(), HandlerError> {
    if let Some(file) = Values::file(key) {
        v.ctx.core.put_user_file(&v.actor, Some(v.chat), file, None).await?;
    }
    v.answer(press, &v.t("removed"), true).await?;
    v.show(press, &edit::screen(v, &v.values().await?, key)).await
}

pub(super) async fn view(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    v.answer(press, "", false).await?;
    let Some(path) = v.ctx.core.user_file(&v.actor, Some(v.chat), StoredFile::Thumbnail).await? else {
        return Ok(());
    };
    let bytes = tokio::fs::read(path).await?;
    let sent = Rendered::new().mention(v.user.name.as_str(), v.user.id).document(format!("{}.jpg", v.user.id), bytes);
    let menu = press.callback.message;
    v.ctx.transport.send(menu.chat, Some(menu.id), &sent).await?;
    Ok(())
}
