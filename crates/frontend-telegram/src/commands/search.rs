//! `/search` and its menus. `search`: the first screen; `key`: the search words; `search_press`: handles the menu
//! buttons; `site_list`: a method's sites; `head`: a card with the words and the site; `key_of`: the key from the
//! original command.

mod menu;
mod pages;
mod results;

use std::sync::Arc;

use rmlx_types::SearchKind;

use crate::client::transport::MessageRef;
use crate::commands::drive::card;
use crate::dispatch::callback::CallbackError;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::ui::menu::{button, send_menu};
use crate::ui::render::{Rendered, Tr};

pub fn search(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let sites = ctx.core.search_sites(&call.actor, Some(call.message.at.chat), SearchKind::Torrent).await?;
        let page = menu::first(&ctx, &call.tr, key(&call.args), &sites);
        send_menu(&ctx, &call, "torser", Some(call.actor.user), &page).await?;
        Ok(())
    })
}

fn key(args: &str) -> Option<&str> {
    let key = args.trim();
    (!key.is_empty()).then_some(key)
}

pub fn search_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let (tr, at) = (&press.tr, press.callback.message);
        let id = press.callback.id;
        let key = key_of(&ctx, at).await?;
        let action = press.data.action().to_owned();
        match action.as_str() {
            "apisearch" | "apitrend" | "apirecent" | "plugin" => {
                ctx.transport.answer(id, &Rendered::new(), false).await?;
                site_list(&ctx, &press, &action, key.as_deref()).await?;
            }
            "cancel" => {
                ctx.transport.answer(id, &Rendered::new(), false).await?;
                ctx.menus.close(at.chat.chat, at.id);
                ctx.transport.edit(at, &Rendered::title(tr.get("tg_search.canceled", &[]))).await?;
            }
            "back" => {
                ctx.transport.answer(id, &Rendered::new(), false).await?;
                let sites = ctx.core.search_sites(&press.actor, Some(at.chat), SearchKind::Torrent).await?;
                ctx.transport.edit(at, &menu::first(&ctx, tr, key.as_deref(), &sites)).await?;
            }
            "site" => {
                ctx.transport.answer(id, &Rendered::new(), false).await?;
                let mut args = press.data.args().split_whitespace();
                let (Some(provider), Some(site), Some(method)) = (args.next(), args.next(), args.next()) else {
                    return Err(CallbackError::Malformed.into());
                };
                if matches!(method, "apisearch" | "plugin") && key.is_none() {
                    ctx.transport.edit(at, &card(&ctx, tr, "search", "tg_search")).await?;
                    return Ok(());
                }
                let title = if matches!(method, "apitrend" | "apirecent") {
                    "tg_search.listing"
                } else {
                    "tg_search.searching"
                };
                ctx.transport.edit(at, &head(tr, &tr.get(title, &[]), site, method, key.as_deref())).await?;
                results::show(&ctx, &press, provider, site, method, key.as_deref()).await?;
            }
            _ => return Err(CallbackError::Malformed.into()),
        }
        Ok(())
    })
}

async fn site_list(ctx: &Ctx, press: &Press, action: &str, key: Option<&str>) -> Result<(), HandlerError> {
    let at = press.callback.message;
    let sites = ctx.core.search_sites(&press.actor, Some(at.chat), SearchKind::Torrent).await?;
    let api: Vec<_> = sites.iter().filter(|(id, _)| id == menu::API).collect();
    let plugins: Vec<_> = sites.iter().filter(|(id, _)| id != menu::API).collect();
    let (providers, method) = if action == "plugin" { (&plugins, "plugin") } else { (&api, action) };
    let page = menu::sites_page(&press.tr, key.filter(|_| matches!(action, "apisearch" | "plugin")), providers, method);
    let back = button(press.tr.get("menu.back", &[]), "torser", "back", "");
    ctx.transport.edit(at, &page.row(back.into_iter().chain(menu::cancel(&press.tr)))).await?;
    Ok(())
}

fn head(tr: &Tr, title: &str, site: &str, method: &str, key: Option<&str>) -> Rendered {
    let t = |name: &str| tr.get(&format!("tg_search.{name}"), &[]);
    let site = if site == "all" { t("all") } else { menu::capitalize(site) };
    let list = match method {
        "apitrend" => Some(t("heading_trending")),
        "apirecent" => Some(t("heading_recent")),
        _ => None,
    };
    let words = list.map(Rendered::from).or_else(|| key.map(|key| Rendered::new().code(key)));
    Rendered::title(title).fields(words.map(|words| (t("words"), words)).into_iter().chain([(t("site"), site.into())]))
}

async fn key_of(ctx: &Ctx, at: MessageRef) -> Result<Option<String>, HandlerError> {
    let command = ctx.transport.messages(at.chat.chat, &[at.id]).await?.pop().flatten().and_then(|m| m.reply);
    let key = command.map_or_else(String::new, |m| {
        m.text.split_once(char::is_whitespace).map_or(String::new(), |(_, rest)| rest.trim().to_owned())
    });
    Ok((!key.is_empty()).then_some(key))
}

#[cfg(test)]
mod tests;
