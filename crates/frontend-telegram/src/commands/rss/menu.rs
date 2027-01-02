//! The `/rss` pages. `menu`: the main page for the command and every redraw; `admin`: a sudo's page for everyone's
//! feeds, others getting the main page; `row`: buttons side by side; `update`: redraws the main page.

use rmlx_engine::core::rss::{Target, target};
use rmlx_types::{Actor, ChatRef, Role};

use crate::dispatch::handler::{Ctx, HandlerError, Press};
use crate::ui::menu::button;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

use super::{back_row, text};

pub(crate) async fn menu(ctx: &Ctx, tr: &Tr, actor: &Actor, id: i64, chat: ChatRef) -> Result<Rendered, HandlerError> {
    let info = ctx.core.rss_menu(actor, Some(chat)).await?;
    let t = |key: &str| tr.get(&format!("tg_rss.{key}"), &[]);
    let shown = match info.chat {
        None => t("chat_unset").into(),
        Some(_) if matches!(target(&*ctx.config), Some(Target::Id(at)) if at.chat == chat.chat) => {
            t("chat_here").into()
        }
        Some(raw) => Rendered::new().code(raw),
    };
    let pages = Rendered::title(t("title"))
        .fields([
            (t("running"), text::on(tr, info.running)),
            (t("chat"), shown),
            (t("users"), info.users.to_string().into()),
        ])
        .row(row(tr, id, [("sub", "sub", ButtonStyle::Primary), ("list", "list", ButtonStyle::Default)]))
        .row(row(tr, id, [("get", "get", ButtonStyle::Default), ("edit", "edit", ButtonStyle::Default)]))
        .row(row(tr, id, [("pause", "pause", ButtonStyle::Default), ("resume", "resume", ButtonStyle::Default)]));
    let unsub = row(tr, id, [("unsub", "unsubscribe", ButtonStyle::Danger)]);
    let sudo = ctx.core.has_role(actor, Some(chat), Role::Sudo).await;
    let more = if sudo { row(tr, id, [("admin", "admin", ButtonStyle::Default)]) } else { Vec::new() };
    Ok(pages.row(unsub.into_iter().chain(more)).row(super::close_button(tr, id)))
}

pub(crate) async fn admin(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    let (tr, id, chat) = (&press.tr, press.callback.from.id, press.callback.message.chat);
    ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
    if !ctx.core.has_role(&press.actor, Some(chat), Role::Sudo).await {
        return update(ctx, press).await;
    }
    let running = ctx.core.rss_menu(&press.actor, Some(chat)).await?.running;
    let switch =
        if running { ("shutdown", "shutdown", ButtonStyle::Danger) } else { ("start", "start", ButtonStyle::Success) };
    let plain = ButtonStyle::Default;
    let page = Rendered::title(tr.get("tg_rss.admin", &[]))
        .row(row(tr, id, [("listall", "listall", plain), ("setchat", "setchat", plain)]))
        .row(row(tr, id, [("allpause", "allpause", plain), ("allresume", "allresume", plain)]))
        .row(row(tr, id, [("deluser", "deluser", ButtonStyle::Danger), ("allunsub", "allunsub", ButtonStyle::Danger)]))
        .row(row(tr, id, [switch]))
        .row(back_row(tr, id));
    ctx.transport.edit(press.callback.message, &page).await?;
    Ok(())
}

fn row<const N: usize>(tr: &Tr, id: i64, buttons: [(&str, &str, ButtonStyle); N]) -> Vec<Button> {
    let one = |(key, action, style): (&str, &str, ButtonStyle)| {
        let args = if action.starts_with("list") { format!("{id}:0") } else { id.to_string() };
        Some(button(tr.get(&format!("tg_rss.{key}"), &[]), "rss", action, &args)?.styled(style))
    };
    buttons.into_iter().filter_map(one).collect()
}

pub(crate) async fn update(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    let page = menu(ctx, &press.tr, &press.actor, press.callback.from.id, press.callback.message.chat).await?;
    ctx.transport.edit(press.callback.message, &page).await?;
    Ok(())
}
