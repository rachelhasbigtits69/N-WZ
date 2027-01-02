//! Sends a plugin's reply. `pending`: the interim text; `deliver`: edits it into the reply, or replaces it for a photo
//! or file; `send`: falls back to text if the photo is refused.

use tracing::warn;

use crate::client::transport::{MessageRef, TransportError};
use crate::dispatch::handler::Ctx;
use crate::ui::render::Rendered;

pub(super) async fn pending(ctx: &Ctx, at: MessageRef, text: Option<&str>) -> Option<MessageRef> {
    let text = rmlx_telegram::markup::read::<Rendered>(text?);
    ctx.transport.send(at.chat, Some(at.id), &text).await.inspect_err(|error| warn!(%error, "plugin pending")).ok()
}

pub(super) async fn deliver(
    ctx: &Ctx,
    at: MessageRef,
    pending: Option<MessageRef>,
    rendered: &Rendered,
) -> Result<MessageRef, TransportError> {
    match pending {
        Some(pending) if rendered.media().is_none() => {
            ctx.transport.edit(pending, rendered).await?;
            Ok(pending)
        }
        Some(pending) => {
            ctx.transport.delete(pending).await?;
            send(ctx, at, rendered).await
        }
        None => send(ctx, at, rendered).await,
    }
}

pub(super) async fn send(ctx: &Ctx, at: MessageRef, rendered: &Rendered) -> Result<MessageRef, TransportError> {
    match ctx.transport.send(at.chat, Some(at.id), rendered).await {
        Err(error @ TransportError::BadPhoto) => {
            warn!(%error, "plugin photo refused");
            ctx.transport.send(at.chat, Some(at.id), &rendered.clone().without_media()).await
        }
        sent => sent,
    }
}
