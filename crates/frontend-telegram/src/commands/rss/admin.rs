//! The sudo's `/rss` buttons. `delete_users`: removes the feeds of the named users; `sure`: asks once before everyone's
//! are removed; `scheduler`: starts or shuts down RSS; `set_chat`: makes the menu's chat and topic `RSS_CHAT`.

use crate::dispatch::handler::{Ctx, HandlerError, Press};
use crate::ui::menu::button;
use crate::ui::render::{ButtonStyle, Rendered};

use super::{any_subs, ask, back_row, menu, prompt};

pub(crate) async fn delete_users(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    let (tr, id, chat) = (&press.tr, press.callback.from.id, press.callback.message.chat);
    if !any_subs(ctx, press, true).await? {
        return Ok(());
    }
    ctx.transport.edit(press.callback.message, &prompt(tr, "deluser").row(back_row(tr, id))).await?;
    let Some(message) = ask::ask(ctx, press).await? else { return Ok(()) };
    let (mut removed, mut without) = (0, Vec::new());
    for word in message.text.split_whitespace() {
        let feeds = match word.parse::<i64>() {
            Ok(id) => ctx.core.rss_delete_users(&press.actor, Some(chat), &[id]).await?,
            Err(_) => 0,
        };
        removed += feeds;
        if feeds == 0 {
            without.push(word);
        }
    }
    let said = tr.get("tg_rss.changed_unsubscribe", &[("count", &removed.to_string())]);
    let said = Rendered::title(said);
    let said =
        if without.is_empty() { said } else { said.note(tr.get("tg_rss.without", &[("users", &without.join(", "))])) };
    ctx.reply(&message, &said).await?;
    menu::update(ctx, press).await?;
    Ok(())
}

pub(crate) async fn sure(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    let (tr, id) = (&press.tr, press.callback.from.id);
    if !any_subs(ctx, press, true).await? {
        return Ok(());
    }
    let yes = button(tr.get("tg_rss.allunsub", &[]), "rss", "allunsubyes", &id.to_string());
    let page = Rendered::title(tr.get("tg_rss.allunsub", &[]))
        .note(tr.get("tg_rss.sure", &[]))
        .row(yes.map(|b| b.styled(ButtonStyle::Danger)))
        .row(back_row(tr, id));
    ctx.transport.edit(press.callback.message, &page).await?;
    Ok(())
}

pub(crate) async fn scheduler(ctx: &Ctx, press: &Press, on: bool) -> Result<(), HandlerError> {
    let (tr, chat) = (&press.tr, press.callback.message.chat);
    if ctx.core.rss_scheduler(&press.actor, Some(chat), on).await? {
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        menu::update(ctx, press).await?;
    } else {
        let key = if on { "tg_rss.already_running" } else { "tg_rss.already_stopped" };
        ctx.transport.answer(press.callback.id, &Rendered::from(tr.get(key, &[])), true).await?;
    }
    Ok(())
}

pub(crate) async fn set_chat(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    let (tr, at) = (&press.tr, press.callback.message.chat);
    let stored = ctx.core.rss_set_chat(&press.actor, Some(at), at).await?;
    ctx.transport
        .answer(press.callback.id, &Rendered::from(tr.get("tg_rss.chat_stored", &[("chat", &stored)])), true)
        .await?;
    menu::update(ctx, press).await?;
    Ok(())
}
