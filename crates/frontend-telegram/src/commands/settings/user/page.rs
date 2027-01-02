//! Draws the `/usetting` pages, in the groups and order of `USER_PAGES`; a key or page shows only once declared. `find`,
//! `of`: a page by id, or by a key on it; `render`, `draw`: a page, with `extra` rows below its own; `main`: the first
//! page, with who the user is; `named`: a page's button; `daily`: today's use; `actions`: a page's extra buttons;
//! `key_button`: a key's button, a switch with its state; `toggle`, `swap`: flip a switch, the main cloud.

use rmlx_types::OptionValue;
use rmlx_types::pages::{Page, USER_PAGES};

use super::value::{dict, pm_forced, text, value};
use super::{Values, View, mega, seedr};
use crate::commands::settings::session;
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::format::size;
use crate::ui::menu::grid;
use crate::ui::render::{Button, ButtonStyle, Rendered};

type Rows = Vec<(String, Rendered)>;

fn find(id: &str) -> Option<&'static Page> {
    USER_PAGES.iter().find(|p| p.id == id)
}

pub(super) fn of(key: &str) -> &'static str {
    USER_PAGES.iter().find(|p| p.keys.contains(&key)).map_or("main", |p| p.id)
}

fn shown(v: &View<'_>, values: &Values, page: &Page) -> bool {
    if page.id == "seedr" && v.bot_on("DISABLE_SEEDR") {
        return false;
    }
    page.keys.iter().any(|k| values.has(k)) || page.links.iter().filter_map(|l| find(l)).any(|p| shown(v, values, p))
}

pub(super) fn render(v: &View<'_>, values: &Values, id: &str) -> Rendered {
    draw(v, values, id, Vec::new())
}

pub(super) fn draw(v: &View<'_>, values: &Values, id: &str, extra: Rows) -> Rendered {
    if id == "main" {
        return main(v, values);
    }
    let Some(page) = find(id).filter(|p| shown(v, values, p)) else {
        let r = Rendered::title(v.t("unknown")).note(Rendered::new().code(id));
        return v.foot(r, "page", "main");
    };
    let keys: Vec<&str> = page.keys.iter().copied().filter(|k| values.has(k)).collect();
    let mut rows: Rows = keys.iter().map(|k| (v.name(k), value(v, values, k, false))).collect();
    rows.extend(daily(v, values, id));
    let (buttons, state) = actions(v, values, id);
    rows.extend(state);
    for (label, value) in extra {
        if !rows.iter().any(|(known, _)| *known == label) {
            rows.push((label, value));
        }
    }
    let back = page.back.unwrap_or("main");
    let above = if back == "main" { v.t("settings") } else { v.t(&format!("page.{back}")) };
    let r = Rendered::title(above).about(v.t(&format!("page.{id}"))).fields(rows);
    let links = links(v, values, page).into_iter().filter_map(|l| named(v, l));
    let r = grid(r, links.map(|b| b.styled(ButtonStyle::Primary)).collect(), 2);
    let switch = |k: &&&str| matches!(values.shown(k), Some(OptionValue::Bool(_))) && ***k != *"USER_TOKENS";
    let (switches, plain): (Vec<&str>, Vec<&str>) = keys.iter().partition(|k| switch(k));
    let r = grid(r, plain.iter().filter_map(|k| key_button(v, values, k)).collect(), 2);
    let r = grid(r, switches.iter().filter_map(|k| key_button(v, values, k)).collect(), 2);
    v.foot(grid(r, buttons, 2), "page", back)
}

fn named(v: &View<'_>, id: &str) -> Option<Button> {
    let name = v.t(&format!("page.{id}"));
    let text = match find(id)?.back {
        Some("main") => v.ta("of_settings", &[("name", &name)]),
        Some("mirror") => v.ta("of_tools", &[("name", &name)]),
        _ => name,
    };
    v.button(text, "page", id)
}

fn links(v: &View<'_>, values: &Values, page: &Page) -> Vec<&'static str> {
    let shown = |l: &&str| find(l).is_some_and(|p| shown(v, values, p)) && (*l != "ai" || v.ctx.assistant.is_some());
    page.links.iter().copied().filter(shown).collect()
}

fn main(v: &View<'_>, values: &Values) -> Rendered {
    let none = || Rendered::new().italic(v.t("not_set"));
    let lang = v.maybe(&format!("choice.DEFAULT_LANG.{}", v.tr.lang())).unwrap_or_else(|| v.tr.lang().to_owned());
    let rows = [
        (v.t("user_name"), Rendered::new().bold(Rendered::new().mention(v.user.name.as_str(), v.user.id))),
        (v.t("id"), Rendered::new().code(v.user.id.to_string())),
        (v.t("username"), v.user.username.as_ref().map_or_else(none, |name| format!("@{name}").into())),
        (v.t("dc"), v.user.dc_id.map_or_else(none, |dc| dc.to_string().into())),
        (v.name("DEFAULT_LANG"), lang.into()),
    ];
    let tasks = values.today.tasks.to_string();
    let today = daily(v, values, "main").or_else(|| (!values.sudo).then(|| (v.t("tasks_today"), tasks.into())));
    let r = Rendered::title(v.t("settings")).fields(rows.into_iter().chain(today));
    let blue = |id: &str, b: Button| if matches!(id, "mirror" | "leech") { b.styled(ButtonStyle::Primary) } else { b };
    let links = find("main").map(|page| links(v, values, page)).unwrap_or_default();
    let mut links = links.into_iter().filter_map(|l| Some(blue(l, named(v, l)?)));
    let r = r.row(links.next());
    let r = grid(r, links.collect(), 2);
    let green = |key: &str| Some(v.button(v.t(key), key, "")?.styled(ButtonStyle::Success));
    let r = r.row(green("export").into_iter().chain(green("import")));
    let reset = values.any_own().then(|| v.button(v.t("reset_all"), "ask_reset", "")).flatten();
    let close = v.button(v.tr.get("menu.close", &[]), "close", "");
    r.row(reset.map(|b| b.styled(ButtonStyle::Danger)).into_iter().chain(close))
}

fn daily(v: &View<'_>, values: &Values, page: &str) -> Option<(String, Rendered)> {
    let (key, used) = match page {
        "main" => ("DAILY_TASK_LIMIT", values.today.tasks.to_string()),
        "mirror" => ("DAILY_MIRROR_LIMIT", size(values.today.mirrored)),
        "leech" => ("DAILY_LEECH_LIMIT", size(values.today.leeched)),
        _ => return None,
    };
    let limit = match v.bot(key) {
        Some(OptionValue::Int(n)) if n > 0 => n.to_string(),
        Some(OptionValue::Float(gb)) if gb > 0.0 => size((gb * f64::from(1 << 30)) as u64),
        _ => return None,
    };
    let day = if values.sudo { v.t("no_limit") } else { v.ta("per_day", &[("used", &used), ("limit", &limit)]) };
    Some((v.name("used_today"), day.into()))
}

fn actions(v: &View<'_>, values: &Values, id: &str) -> (Vec<Button>, Option<(String, Rendered)>) {
    let mut state = None;
    let buttons = match id {
        "thumb" if values.stored("THUMBNAIL") => vec![v.button(v.t("view_thumb"), "view", "")],
        "mega" => mega::buttons(v, values),
        "seedr" => seedr::buttons(v, values),
        "clone" if values.own("USER_SESSION").is_some() => {
            let (lock, open) = session::status(v.ctx, v.tr, v.actor.user, true);
            state = Some((v.name("session"), lock.into()));
            vec![open.then(|| v.button(v.tr.get("tg_session.lock_now", &[]), "sesslock", "")).flatten()]
        }
        _ => Vec::new(),
    };
    (buttons.into_iter().flatten().collect(), state)
}

fn key_button(v: &View<'_>, values: &Values, key: &str) -> Option<Button> {
    match key {
        "DEFAULT_UPLOAD" => v.button(v.name(key), "swap", ""),
        "USER_TOKENS" => v.button(v.name(key), "tog", key),
        "DRIVE_CAT_MODE" if !v.bot_on("DRIVE_CATEGORY_MODE") => None,
        "BOT_PM" if pm_forced(v) => None,
        "UPHOSTER_SERVICE" => v.button(v.tr.get("tg_uphoster.change", &[]), "uph", ""),
        "MEGA_PASSWORD" | "SEEDR_PASSWORD" if values.own(&key.replace("PASSWORD", "EMAIL")).is_none() => None,
        _ if matches!(values.shown(key), Some(OptionValue::Bool(_))) => {
            Some(v.button(v.name(key), "tog", key)?.toggle(values.on(key)))
        }
        _ => v.button(v.name(key), "menu", key),
    }
}

pub(super) async fn toggle(v: &View<'_>, press: &Press, key: &str) -> Result<(), HandlerError> {
    let values = v.values().await?;
    let on = values.on(key);
    if key == "SAVE_MODE" && !on && dict(values.own("LEECH_DUMP_CHATS")).is_empty() {
        return v.answer(press, &v.t("save_needs_dump"), true).await;
    }
    v.ctx.core.set_user_setting(&v.actor, Some(v.chat), key, Some(OptionValue::Bool(!on))).await?;
    super::open_page(v, press, of(key)).await
}

pub(super) async fn swap(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    let key = "DEFAULT_UPLOAD";
    let to = if text(v.values().await?.shown(key)) == "gd" { "rc" } else { "gd" };
    v.ctx.core.set_user_setting(&v.actor, Some(v.chat), key, Some(OptionValue::Str(to.into()))).await?;
    super::open_page(v, press, of(key)).await
}
