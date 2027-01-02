//! Subscriptions, five a page. `list`: the presser's feeds, or every user's for a sudo.

use crate::dispatch::handler::{Ctx, HandlerError, Press};
use crate::ui::menu::button;
use crate::ui::render::Rendered;
use rmlx_telegram::markup;

use super::{any_subs, back_row, text};

const PAGE: usize = 5;

pub(crate) async fn list(ctx: &Ctx, press: &Press, all: bool) -> Result<(), HandlerError> {
    let (tr, id, chat) = (&press.tr, press.callback.from.id, press.callback.message.chat);
    if !any_subs(ctx, press, all).await? {
        return Ok(());
    }
    let start = press.data.args().split(':').nth(1).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    let listing = ctx.core.rss_list(&press.actor, Some(chat), all, start).await?;
    let title = tr.get(if all { "tg_rss.listall" } else { "tg_rss.list" }, &[]);
    let mut shown = Rendered::title(title).about(listing.total.to_string());
    for feed in &listing.feeds {
        shown = shown.plain("\n\n").bold(feed.title.clone());
        if feed.paused {
            shown = shown.about(tr.get("tg_rss.paused", &[]));
        }
        let mut rows = text::rows(tr, feed);
        if let Some(tag) = feed.tag.as_deref().filter(|_| all) {
            let who = if tag.starts_with("<a href=") {
                markup::read::<Rendered>(tag)
            } else {
                Rendered::from(tag.strip_prefix('@').unwrap_or(tag))
            };
            rows.push((tr.get("tg_rss.for_user", &[]), who));
        }
        shown = shown.fields(rows);
    }
    if listing.total > PAGE {
        let (action, last) = (if all { "listall" } else { "list" }, (listing.total - 1) / PAGE * PAGE);
        let to = |text: String, start: usize| button(text, "rss", action, &format!("{id}:{start}"));
        let here = format!("{}/{}", start / PAGE + 1, last / PAGE + 1);
        let left = to("←".into(), if start == 0 { last } else { start.saturating_sub(PAGE) });
        let right = to("→".into(), if start >= last { 0 } else { start + PAGE });
        shown = shown.row([left, to(here, start), right].into_iter().flatten());
    }
    ctx.transport.edit(press.callback.message, &shown.row(back_row(tr, id))).await?;
    Ok(())
}
