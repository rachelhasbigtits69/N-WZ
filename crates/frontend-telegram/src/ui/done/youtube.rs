//! YouTube upload completion: `send` to PM, log chat and origin; `render`: the message, with a button to
//! watch it.

use rmlx_types::{ChatRef, Content, Uploaded};
use tracing::warn;

use super::{Head, row};
use crate::dispatch::handler::{Ctx, HandlerError};
use crate::settings::text_setting;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

pub(super) async fn send(
    ctx: &Ctx,
    tr: &Tr,
    (head, public): (&Head, &Head),
    up: &Uploaded,
    (chat, message): (ChatRef, i64),
    (safe, excepted): (bool, bool),
) -> Result<(), HandlerError> {
    let full = render(tr, head, up);
    let pm = head.by.map(|id| ChatRef { chat: id, thread: None });
    let log = text_setting(&*ctx.config, "LEECH_LOG_CHAT").and_then(|text| {
        let (chat, thread) = text.split_once('|').map_or((text.as_str(), None), |(c, t)| (c, t.trim().parse().ok()));
        Some(ChatRef { chat: chat.trim().parse().ok()?, thread })
    });
    for to in pm.filter(|pm| pm.chat != chat.chat).into_iter().chain(log.filter(|_| !excepted)) {
        if let Err(error) = super::late::send(ctx, to, None, &full).await {
            warn!(%error, "a YouTube completion copy wasn't sent");
        }
    }
    let word = tr.get("tg_done.finished", &[]);
    let told = if safe { public.finished(tr, &word, &word, Vec::new()) } else { full };
    super::late::send(ctx, chat, Some(message), &told).await?;
    Ok(())
}

pub(super) fn render(tr: &Tr, head: &Head, up: &Uploaded) -> Rendered {
    let word = tr.get("tg_done.finished", &[]);
    let r = head.finished(tr, &word, &word, vec![row(tr, "videos", up.file_count.to_string())]);
    let list = up.content == Some(Content::Folder);
    let label = tr.get(if list { "tg_youtube.view_playlist" } else { "tg_youtube.view_video" }, &[]);
    r.row(up.links.first().map(|link| Button::url(label, &link.url).styled(ButtonStyle::Success)))
}
