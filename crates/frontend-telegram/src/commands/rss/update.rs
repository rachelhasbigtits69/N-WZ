//! Pause, resume and unsubscribe, for the presser's own feeds or all of them for a sudo. `update`: changes the titles
//! the presser names; `all`: every own or every user's feed, answering how many changed; `word`: the state word.

use rmlx_engine::core::rss::ops::Change;

use crate::dispatch::handler::{Ctx, HandlerError, Press};
use crate::ui::menu::button;
use crate::ui::render::{ButtonStyle, Rendered};

use super::{any_subs, ask, back_row, menu, prompt};

fn word(change: Change) -> &'static str {
    match change {
        Change::Pause => "pause",
        Change::Resume => "resume",
        Change::Unsubscribe => "unsubscribe",
    }
}

pub(crate) async fn update(ctx: &Ctx, press: &Press, change: Change) -> Result<(), HandlerError> {
    let (tr, id, chat) = (&press.tr, press.callback.from.id, press.callback.message.chat);
    if !any_subs(ctx, press, false).await? {
        return Ok(());
    }
    let (mine, style) = match change {
        Change::Pause => ("uallpause", ButtonStyle::Default),
        Change::Resume => ("uallresume", ButtonStyle::Default),
        Change::Unsubscribe => ("uallunsub", ButtonStyle::Danger),
    };
    let state = word(change);
    let t = |key: &str, title: &str| tr.get(&format!("tg_rss.{key}_{state}"), &[("title", title)]);
    let mine = button(t("mine", ""), "rss", mine, &id.to_string()).map(|b| b.styled(style));
    let page = prompt(tr, state).row(mine).row(back_row(tr, id));
    ctx.transport.edit(press.callback.message, &page).await?;
    let Some(message) = ask::ask(ctx, press).await? else { return Ok(()) };
    let titles: Vec<String> = message.text.split_whitespace().map(str::to_owned).collect();
    let updated = ctx.core.rss_update(&press.actor, Some(chat), &titles, change).await?;
    for title in &updated.missing {
        let missing = tr.get("tg_rss.not_found", &[("title", title)]);
        ctx.reply(&message, &Rendered::title(missing)).await?;
    }
    for title in &updated.already {
        ctx.reply(&message, &Rendered::title(t("already", title))).await?;
    }
    if !updated.done.is_empty() {
        ctx.reply(&message, &Rendered::title(t("done", "")).about(updated.done.join(", "))).await?;
    }
    menu::update(ctx, press).await?;
    Ok(())
}

pub(crate) async fn all(ctx: &Ctx, press: &Press, change: Change, everyone: bool) -> Result<(), HandlerError> {
    let (tr, id, chat) = (&press.tr, press.callback.id, press.callback.message.chat);
    let theirs = press.data.args().parse::<i64>().ok().filter(|id| *id != press.callback.from.id);
    let changed = if let (false, Some(theirs)) = (everyone, theirs) {
        ctx.core.rss_theirs(&press.actor, Some(chat), theirs, change).await?
    } else if ctx.core.rss_count(&press.actor, Some(chat), everyone).await? == 0 {
        ctx.transport.answer(id, &Rendered::from(tr.get("tg_rss.no_subs", &[])), true).await?;
        return Ok(());
    } else if everyone {
        ctx.core.rss_everyone(&press.actor, Some(chat), change).await?
    } else {
        ctx.core.rss_mine(&press.actor, Some(chat), change).await?
    };
    let said = tr.get(&format!("tg_rss.changed_{}", word(change)), &[("count", &changed.to_string())]);
    ctx.transport.answer(id, &Rendered::from(said), false).await?;
    menu::update(ctx, press).await
}
