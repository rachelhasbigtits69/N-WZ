//! `/plugins`: installed list, marketplace, install and owner actions through `Core`; with `DISABLE_PLUGINS` the menu
//! opens but refuses every change. `Viewer`: who is looking, with translation helpers; `view`, `answer`, `show`: the
//! press views; `key`, `keyed`, `footer`, `marked`: buttons; `dead`, `after`, `rejected`, `why`: ended pages and
//! refusals; `plugins`, `plugins_press`: handle command and buttons.

mod install;
mod list;
mod manage;
mod market;
mod settings;

use std::sync::Arc;

use rmlx_engine::core::CoreError;
use rmlx_types::{Actor, ChatRef, InstalledPlugin, Marketplace, OptionValue, Role, Settings};

use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::ui::menu::{self, button, close, keyed, send_menu};
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

const AREA: &str = "plugins";

const MUTATING: [&str; 15] = [
    "on", "off", "approve", "rm", "rmask", "get", "update", "cfge", "cfgr", "install", "upload", "github", "url",
    "pick", "dup",
];

struct Viewer<'a> {
    ctx: &'a Ctx,
    tr: &'a Tr,
    actor: Actor,
    chat: ChatRef,
    telegram: i64,
    owner: bool,
}

impl<'a> Viewer<'a> {
    async fn new(ctx: &'a Ctx, tr: &'a Tr, actor: Actor, chat: ChatRef, telegram: i64) -> Self {
        let owner = ctx.core.has_role(&actor, Some(chat), Role::Owner).await;
        Self { ctx, tr, actor, chat, telegram, owner }
    }

    fn t(&self, key: &str) -> String {
        self.tr.get(&format!("tg_plugins.{key}"), &[])
    }

    fn ta(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.tr.get(&format!("tg_plugins.{key}"), args)
    }

    async fn list(&self) -> Result<Vec<InstalledPlugin>, CoreError> {
        match self.ctx.core.plugins_list(&self.actor, Some(self.chat)).await {
            Err(CoreError::NoPlugins) if switched_off(self.ctx) => Ok(vec![]),
            listed => listed,
        }
    }

    async fn market(&self, refresh: bool) -> Result<Marketplace, CoreError> {
        match self.ctx.core.plugins_marketplace(&self.actor, Some(self.chat), refresh).await {
            Err(CoreError::NoPlugins) if switched_off(self.ctx) => Ok(Marketplace::default()),
            market => market,
        }
    }
}

fn switched_off(ctx: &Ctx) -> bool {
    ctx.config.get("DISABLE_PLUGINS") == Some(OptionValue::Bool(true))
}

fn key(text: String, action: &str, args: &str) -> Option<Button> {
    button(text, AREA, action, args)
}

fn colour(button: Option<Button>, style: ButtonStyle) -> Option<Button> {
    button.map(|b| b.styled(style))
}

fn marked(name: &str, on: bool, action: &str, args: &str) -> Option<Button> {
    key(name.to_owned(), action, args).map(|b| b.chosen(on))
}

fn footer(v: &Viewer<'_>, r: Rendered, action: &str, args: &str) -> Rendered {
    menu::footer(v.tr, r, AREA, action, args)
}

fn dead(v: &Viewer<'_>, why: &str, action: &str, args: &str) -> Rendered {
    footer(v, Rendered::title(v.t("rejected")).note(v.t(why)), action, args)
}

fn after(head: Rendered, body: Rendered) -> Rendered {
    let rows = body.keyboard().to_vec();
    rows.into_iter().fold(head.plain(body), |r, row| r.row(row))
}

fn rejected(v: &Viewer<'_>, why: &str, body: Rendered) -> Rendered {
    after(Rendered::title(v.t("rejected")).note(why).plain("\n\n"), body)
}

fn why(v: &Viewer<'_>, error: &CoreError) -> String {
    crate::ui::render::error(v.tr, error).text()
}

fn code(text: impl Into<Rendered>) -> Rendered {
    Rendered::new().code(text)
}

async fn view(v: &Viewer<'_>, action: &str, args: &str) -> Result<Rendered, HandlerError> {
    Ok(match action {
        "main" => list::main(v).await?,
        "list" => list::list(v).await?,
        "view" => list::plugin(v, args).await?,
        "mkt" => market::page(v, args.parse().unwrap_or(0)).await?,
        "show" => market::show_entry(v, args).await?,
        "install" => install::view(v),
        "card" => install::card(v, &v.ctx.core.plugins_card(&v.actor, Some(v.chat), args).await?),
        "rmask" => manage::confirm(v, args),
        "cfg" => settings::view(v, args).await?,
        _ => dead(v, "unknown", "main", ""),
    })
}

async fn answer(v: &Viewer<'_>, press: &Press, text: &str, alert: bool) -> Result<(), HandlerError> {
    v.ctx.transport.answer(press.callback.id, &Rendered::from(text), alert).await?;
    Ok(())
}

async fn show(v: &Viewer<'_>, press: &Press, rendered: &Rendered) -> Result<(), HandlerError> {
    v.ctx.transport.edit(press.callback.message, rendered).await?;
    Ok(())
}

pub fn plugins(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let telegram = call.message.sender.as_ref().map_or(0, |u| u.id);
        let v = Viewer::new(&ctx, &call.tr, call.actor, call.message.at.chat, telegram).await;
        let main = list::main(&v).await?;
        send_menu(&ctx, &call, AREA, Some(call.actor.user), &main).await?;
        Ok(())
    })
}

pub fn plugins_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let at = press.callback.message;
        let v = Viewer::new(&ctx, &press.tr, press.actor, at.chat, press.callback.from.id).await;
        let (action, args) = (press.data.action(), press.data.args());
        if MUTATING.contains(&action) && switched_off(&ctx) {
            return answer(&v, &press, &v.t("switched_off"), true).await;
        }
        match action {
            "close" => {
                install::forget(v.telegram);
                answer(&v, &press, "", false).await?;
                close(&ctx, &press).await
            }
            "stop" => install::stop(&v, &press).await,
            "upload" | "github" | "url" | "get" | "pick" | "dup" => install::press(&v, &press).await,
            "refresh" => market::refresh(&v, &press).await,
            "on" | "off" | "approve" | "rm" | "update" => manage::press(&v, &press).await,
            "cfge" | "cfgr" => settings::press(&v, &press).await,
            _ => {
                let rendered = view(&v, action, args).await?;
                answer(&v, &press, "", false).await?;
                show(&v, &press, &rendered).await
            }
        }
    })
}

#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
