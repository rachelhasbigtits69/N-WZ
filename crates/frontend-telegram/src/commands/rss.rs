//! `/rss`: the menu and its buttons. `rss`, `rss_press`: handle command and buttons; `back_row`, `close_button`: the
//! last row; `prompt`: a page that waits for the user's next message, with an example; `any_subs`: whether there are
//! subscriptions, answering the press.

use std::sync::Arc;

use rmlx_engine::core::rss::ops::Change;
use rmlx_types::Role;

use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::ui::menu::{button, close, send_menu};
use crate::ui::render::{Button, Rendered, Tr};

mod admin;
mod ask;
mod edit;
mod get;
mod item;
mod list;
mod menu;
mod posted;
mod subscribe;
mod text;
mod update;

pub use item::run;
pub use posted::Posted;

pub fn rss(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let Some(id) = call.message.sender.as_ref().map(|from| from.id) else { return Ok(()) };
        let page = menu::menu(&ctx, &call.tr, &call.actor, id, call.message.at.chat).await?;
        send_menu(&ctx, &call, "rss", None, &page).await?;
        Ok(())
    })
}

pub fn rss_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let (tr, id, chat) = (&press.tr, press.callback.id, press.callback.message.chat);
        let theirs = press.data.args().split(':').next().and_then(|id| id.parse::<i64>().ok());
        if theirs != Some(press.callback.from.id) && !ctx.core.has_role(&press.actor, Some(chat), Role::Sudo).await {
            ctx.transport.answer(id, &Rendered::from(tr.get("tg_rss.perm", &[])), true).await?;
            return Ok(());
        }
        let action = press.data.action().to_owned();
        match action.as_str() {
            "close" => {
                ctx.transport.answer(id, &Rendered::new(), false).await?;
                close(&ctx, &press).await?;
            }
            "back" => {
                ctx.transport.answer(id, &Rendered::new(), false).await?;
                menu::update(&ctx, &press).await?;
            }
            "admin" => menu::admin(&ctx, &press).await?,
            "sub" => subscribe::sub(&ctx, &press).await?,
            "list" => list::list(&ctx, &press, false).await?,
            "listall" => list::list(&ctx, &press, true).await?,
            "pause" => update::update(&ctx, &press, Change::Pause).await?,
            "resume" => update::update(&ctx, &press, Change::Resume).await?,
            "unsubscribe" => update::update(&ctx, &press, Change::Unsubscribe).await?,
            "uallpause" => update::all(&ctx, &press, Change::Pause, false).await?,
            "uallresume" => update::all(&ctx, &press, Change::Resume, false).await?,
            "uallunsub" => update::all(&ctx, &press, Change::Unsubscribe, false).await?,
            "allpause" => update::all(&ctx, &press, Change::Pause, true).await?,
            "allresume" => update::all(&ctx, &press, Change::Resume, true).await?,
            "allunsub" => admin::sure(&ctx, &press).await?,
            "allunsubyes" => update::all(&ctx, &press, Change::Unsubscribe, true).await?,
            "deluser" => admin::delete_users(&ctx, &press).await?,
            "shutdown" => admin::scheduler(&ctx, &press, false).await?,
            "start" => admin::scheduler(&ctx, &press, true).await?,
            "setchat" => admin::set_chat(&ctx, &press).await?,
            "get" => get::get(&ctx, &press).await?,
            "edit" => edit::edit(&ctx, &press).await?,
            _ => {}
        }
        Ok(())
    })
}

pub(crate) fn back_row(tr: &Tr, id: i64) -> Vec<Button> {
    [button(tr.get("menu.back", &[]), "rss", "back", &id.to_string()), close_button(tr, id)]
        .into_iter()
        .flatten()
        .collect()
}

pub(crate) fn close_button(tr: &Tr, id: i64) -> Option<Button> {
    button(tr.get("menu.close", &[]), "rss", "close", &id.to_string())
}

pub(crate) fn prompt(tr: &Tr, name: &str) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_rss.prompt.{name}.{key}"), &[]);
    let page = Rendered::title(t("title")).note(t("how")).note(tr.get("tg_rss.prompt.wait", &[]));
    page.example(t("example"))
}

#[cfg(test)]
mod tests;

async fn any_subs(ctx: &Ctx, press: &Press, all: bool) -> Result<bool, HandlerError> {
    let any = ctx.core.rss_count(&press.actor, Some(press.callback.message.chat), all).await? > 0;
    let answer = if any { Rendered::new() } else { Rendered::from(press.tr.get("tg_rss.no_subs", &[])) };
    ctx.transport.answer(press.callback.id, &answer, !any).await?;
    Ok(any)
}
