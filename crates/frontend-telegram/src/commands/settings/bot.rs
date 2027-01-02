//! `/bsetting`'s root and shared helpers; page and view or edit state ride in each button, so menus stay independent;
//! any sudo may press, each change goes through `Core`'s door. `View`: who is looking; `answer`, `reveal`: an alert, or
//! a long value as a file; `key`, `keyed`, `footer`, `pager`, `jump`: buttons, pages and the list of pages; `refusal`,
//! `time_left`, `shown`, `held`, `text`: parts of a page; `root`: the first page; `bsetting`, `botset_press`: handle
//! command and buttons; `stored`: a daemon's stored options.

mod daemons;
mod files;
mod jd;
mod modules;
mod nzb;
mod vars;

use std::sync::Arc;

use rmlx_types::{Actor, ChatRef, OptionValue, Role, Settings};

use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::ui::menu::{self, button, close, keyed, send_menu};
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

const AREA: &str = "botset";
const PER_PAGE: usize = 10;
const ALERT: usize = 200;
const LONG: usize = 300;

struct View<'a> {
    ctx: &'a Ctx,
    tr: &'a Tr,
    actor: Actor,
    chat: ChatRef,
    role: Role,
}

impl<'a> View<'a> {
    async fn new(ctx: &'a Ctx, tr: &'a Tr, actor: Actor, chat: ChatRef) -> Result<Self, HandlerError> {
        let role = ctx.core.allow_ops(&actor, Some(chat), &["set_bot_setting"]).await?;
        Ok(Self { ctx, tr, actor, chat, role })
    }

    fn t(&self, key: &str) -> String {
        self.tr.get(&format!("tg_bset.{key}"), &[])
    }

    fn ta(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.tr.get(&format!("tg_bset.{key}"), args)
    }

    async fn show(&self, press: &Press, rendered: &Rendered) -> Result<(), HandlerError> {
        self.ctx.transport.edit(press.callback.message, rendered).await?;
        Ok(())
    }
}

async fn answer(v: &View<'_>, press: &Press, text: &str, alert: bool) -> Result<(), HandlerError> {
    v.ctx.transport.answer(press.callback.id, &Rendered::from(text), alert).await?;
    Ok(())
}

async fn reveal(v: &View<'_>, press: &Press, name: &str, value: String) -> Result<(), HandlerError> {
    let value = if value.is_empty() { v.t("not_set") } else { value };
    if value.chars().count() <= ALERT {
        return answer(v, press, &value, true).await;
    }
    answer(v, press, "", false).await?;
    let at = press.callback.message;
    let file = Rendered::new().document(format!("{name}.txt"), value.into_bytes());
    v.ctx.transport.send(at.chat, Some(at.id), &file).await?;
    Ok(())
}

fn key(text: String, action: &str, args: &str) -> Option<Button> {
    button(text, AREA, action, args)
}

fn red(button: Option<Button>) -> Option<Button> {
    button.map(|b| b.styled(ButtonStyle::Danger))
}

fn blue(button: Option<Button>) -> Option<Button> {
    button.map(|b| b.styled(ButtonStyle::Primary))
}

fn footer(v: &View<'_>, r: Rendered, action: &str, args: &str) -> Rendered {
    menu::footer(v.tr, r, AREA, action, args)
}

fn pager(r: Rendered, start: usize, len: usize, action: &str, middle: &str, data: impl Fn(&str) -> String) -> Rendered {
    if len <= PER_PAGE {
        return r;
    }
    let (last, next) = ((len - 1) / PER_PAGE * PER_PAGE, start.saturating_add(PER_PAGE));
    let before = if start == 0 { last } else { start.saturating_sub(PER_PAGE) };
    let next = if next >= len { 0 } else { next };
    let here = format!("{}/{}", start / PER_PAGE + 1, len.div_ceil(PER_PAGE));
    let row = [("←".to_owned(), before.to_string()), (here, middle.to_owned()), ("→".to_owned(), next.to_string())];
    r.row(row.into_iter().filter_map(|(text, to)| key(text, action, &data(&to))))
}

fn jump<'n>(
    v: &View<'_>,
    title: &str,
    names: impl Iterator<Item = &'n str>,
    action: &str,
    data: impl Fn(&str) -> String,
) -> Rendered {
    let pages = names.enumerate().step_by(PER_PAGE);
    let pages = pages.map(|(at, name)| key(name.replace('_', " "), action, &data(&at.to_string())));
    footer(v, keyed(Rendered::title(title), pages), action, &data("0"))
}

fn refusal(what: &str, why: &str, page: Rendered) -> Rendered {
    let rows = page.keyboard().to_vec();
    let head = Rendered::title(what).note(why).plain("\n\n");
    rows.into_iter().fold(head.plain(page), Rendered::row)
}

fn time_left(v: &View<'_>, page: Rendered) -> Rendered {
    page.rows([(v.tr.get("tg.input.time_left", &[]), v.tr.get("tg.input.seconds", &[("seconds", "60")]))])
}

fn shown(v: &View<'_>, value: Option<&OptionValue>) -> String {
    match value {
        Some(OptionValue::Bool(on)) => v.t(if *on { "on" } else { "off" }),
        value => value.map(text).unwrap_or_default(),
    }
}

fn held(v: &View<'_>, value: &str) -> Rendered {
    if value.is_empty() {
        return v.t("not_set").into();
    }
    let short: String = value.chars().take(LONG).collect();
    Rendered::new().code(if short.len() < value.len() { format!("{short}…") } else { short })
}

fn text(value: &OptionValue) -> String {
    match value {
        OptionValue::Bool(on) => on.to_string(),
        OptionValue::Int(n) => n.to_string(),
        OptionValue::Float(n) => n.to_string(),
        OptionValue::Str(s) => s.clone(),
        OptionValue::List(items) => items.iter().map(text).collect::<Vec<_>>().join(" "),
    }
}

fn root(v: &View<'_>) -> Rendered {
    let off = |key| v.ctx.core.setting(key) == Some(OptionValue::Bool(true));
    let mut keys = vec![
        key(v.t("vars"), "var", "0"),
        key(v.t("features"), "onoff", ""),
        key(v.t("limits"), "lim", "0"),
        key(v.t("files"), "priv", ""),
    ];
    if v.role >= Role::Owner {
        if !off("DISABLE_QBIT") && !off("DISABLE_TORRENTS") {
            keys.push(key(v.t("qbit"), "qbit", "0:v"));
        }
        if !off("DISABLE_ARIA2") {
            keys.push(key(v.t("aria"), "aria", "0:v"));
        }
        if !off("DISABLE_NZB") {
            keys.push(key(v.t("nzb"), "nzb", ""));
        }
        if !off("DISABLE_JD") {
            keys.push(key(v.t("jd_sync"), "syncjd", ""));
        }
    }
    let r = Rendered::title(v.t("title")).fields(modules::counts(v));
    keyed(keyed(r, keys), [key(v.tr.get("menu.close", &[]), "close", "")])
}

pub fn bsetting(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let v = View::new(&ctx, &call.tr, call.actor, call.message.at.chat).await?;
        send_menu(&ctx, &call, AREA, None, &root(&v)).await?;
        Ok(())
    })
}

pub fn botset_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let v = View::new(&ctx, &press.tr, press.actor, press.callback.message.chat).await?;
        match press.data.action() {
            "close" => {
                answer(&v, &press, "", false).await?;
                close(&ctx, &press).await
            }
            "root" | "mods" => {
                answer(&v, &press, "", false).await?;
                v.show(&press, &root(&v)).await
            }
            "onoff" | "lim" | "tog" => modules::press(&v, &press).await,
            "priv" | "pnew" | "pedit" => files::press(&v, &press).await,
            "aria" | "qbit" | "opt" | "empty" => daemons::press(&v, &press).await,
            "nzb" => nzb::press(&v, &press).await,
            "syncjd" => jd::press(&v, &press).await,
            _ => vars::press(&v, &press).await,
        }
    })
}

fn stored(v: &View<'_>, setting: &str) -> Vec<(String, String)> {
    let Some(OptionValue::List(items)) = v.ctx.config.get(setting) else { return Vec::new() };
    items
        .iter()
        .filter_map(|i| match i {
            OptionValue::Str(pair) => pair.split_once('=').map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests;
