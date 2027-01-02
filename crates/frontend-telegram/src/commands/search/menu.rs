//! `/search`'s screens. `first`: the opening screen; `sites_page`: a button per site, then All sites, which asks every
//! search plugin when there are several; `cancel`: the Cancel button; `capitalize`: Python's capitalisation rule.

use crate::commands::drive::card;
use crate::dispatch::handler::Ctx;
use crate::ui::menu::{button, grid, run_button};
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

pub(super) const API: &str = "torrent-api";
pub(super) const PLUGINS: &str = "*";

pub(super) fn first(ctx: &Ctx, tr: &Tr, key: Option<&str>, sites: &[(String, Vec<String>)]) -> Rendered {
    let t = |name: &str| tr.get(&format!("tg_search.{name}"), &[]);
    let words = |names: [(&str, &str); 2]| -> Vec<Button> {
        names.into_iter().filter_map(|(name, action)| button(t(name), "torser", action, "")).collect()
    };
    let (api, plugins): (Vec<_>, Vec<_>) = sites.iter().partition(|(id, _)| id == API);
    if sites.is_empty() {
        return Rendered::title(t("none")).note(t("none_help"));
    }
    let Some(key) = key else {
        let page = card(ctx, tr, "search", "tg_search");
        let page = if api.is_empty() {
            page
        } else {
            page.plain("\n").note(t("popular")).row(words([("trend", "apitrend"), ("recent", "apirecent")]))
        };
        return page.row(run_button(tr.get("help.all", &[]), "help"));
    };
    let page = if !api.is_empty() && !plugins.is_empty() {
        let page = Rendered::title(t("title")).plain("\n").code(key).note(t("choose_tool"));
        page.row(words([("api", "apisearch"), ("plugins", "plugin")]))
    } else if plugins.is_empty() {
        sites_page(tr, Some(key), &api, "apisearch")
    } else {
        sites_page(tr, Some(key), &plugins, "plugin")
    };
    page.row(cancel(tr))
}

pub(super) fn sites_page(tr: &Tr, key: Option<&str>, providers: &[&(String, Vec<String>)], method: &str) -> Rendered {
    let mut buttons = Vec::new();
    for (id, sites) in providers {
        let names: Vec<&str> =
            if sites.is_empty() { vec![id.as_str()] } else { sites.iter().map(String::as_str).collect() };
        for site in names {
            buttons.extend(button(capitalize(site), "torser", "site", &format!("{id} {site} {method}")));
        }
    }
    let title = match method {
        "apitrend" => "heading_trending",
        "apirecent" => "heading_recent",
        _ => "title",
    };
    let mut page = Rendered::title(tr.get(&format!("tg_search.{title}"), &[]));
    if let Some(key) = key {
        page = page.plain("\n").code(key);
    }
    let page = grid(page.note(tr.get("tg_search.choose_site", &[])), buttons, 2);
    let id = match providers {
        [] => return page,
        [(id, _)] => id.as_str(),
        _ => PLUGINS,
    };
    let all = button(tr.get("tg_search.all", &[]), "torser", "site", &format!("{id} all {method}"));
    page.row(all.map(|all| all.styled(ButtonStyle::Primary)))
}

pub(super) fn cancel(tr: &Tr) -> Option<Button> {
    button(tr.get("tg_search.cancel", &[]), "torser", "cancel", "").map(|b| b.styled(ButtonStyle::Danger))
}

pub(super) fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect(),
        None => String::new(),
    }
}
