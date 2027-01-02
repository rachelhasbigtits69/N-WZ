//! The last items of the presser's own feed. `get`: handles the Get button; `fetch`: progress reply, then the items,
//! as a document when too long.

use rmlx_engine::core::rss::ops::Got;

use crate::client::transport::Message;
use crate::dispatch::handler::{Ctx, HandlerError, Press};
use crate::ui::render::{Rendered, Tr};

use super::{any_subs, ask, back_row, menu, prompt};

const INLINE: usize = 4000;

pub(crate) async fn get(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    let (tr, id, chat) = (&press.tr, press.callback.from.id, press.callback.message.chat);
    if !any_subs(ctx, press, false).await? {
        return Ok(());
    }
    ctx.transport.edit(press.callback.message, &prompt(tr, "get").row(back_row(tr, id))).await?;
    let Some(message) = ask::ask(ctx, press).await? else { return Ok(()) };
    let mut words = message.text.split_whitespace();
    let (title, count) = (words.next().unwrap_or_default(), words.next().and_then(|n| n.parse::<usize>().ok()));
    match count.filter(|count| *count > 0) {
        None => {
            ctx.reply(&message, &Rendered::title(tr.get("tg_rss.get_usage", &[]))).await?;
        }
        Some(count) if ctx.core.rss_has(&press.actor, Some(chat), title).await? => {
            fetch(ctx, press, &message, tr, title, count).await?;
        }
        Some(_) => {
            ctx.reply(&message, &Rendered::title(tr.get("tg_rss.get_title", &[]))).await?;
        }
    }
    menu::update(ctx, press).await?;
    Ok(())
}

async fn fetch(
    ctx: &Ctx,
    press: &Press,
    message: &Message,
    tr: &Tr,
    title: &str,
    count: usize,
) -> Result<(), HandlerError> {
    let at = ctx.reply(message, &Rendered::title(tr.get("tg_rss.getting", &[])).plain("\n").code(title)).await?;
    let chat = press.callback.message.chat;
    let failed = |why: String| Rendered::title(tr.get("tg_rss.get_failed", &[])).note(why);
    match ctx.core.rss_get(&press.actor, Some(chat), title, count).await? {
        Got::Items(items) => {
            let head = Rendered::title(tr.get("tg_rss.latest_posts", &[])).about(title);
            let list = items
                .into_iter()
                .fold(head, |list, item| list.plain("\n\n").code(item.title).plain("\n").code(item.link));
            let text = list.text();
            if text.encode_utf16().count() > INLINE {
                let name = format!("{title} {count}.txt");
                ctx.reply(message, &Rendered::new().document(name, text.into_bytes())).await?;
                ctx.transport.delete(at).await?;
            } else {
                ctx.transport.edit(at, &list).await?;
            }
        }
        Got::Depth => ctx.transport.edit(at, &failed(tr.get("tg_rss.get_depth", &[]))).await?,
        Got::Failed(error) => {
            let why = if error.is_empty() { tr.get("tg_rss.get_unknown", &[]) } else { error };
            ctx.transport.edit(at, &failed(why)).await?;
        }
        Got::NoTitle => {}
    }
    Ok(())
}
