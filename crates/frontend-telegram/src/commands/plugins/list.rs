//! The plugin menu's main view, installed list and per-plugin view. `state`: load state and failure; `main`, `list`,
//! `plugin`: render the three views, the owner also seeing what it may do; `version`, `newer`: whether the marketplace
//! has a newer version.

use rmlx_types::{InstalledPlugin, OptionValue, PluginState, Settings};

use super::install::asks;
use super::{Viewer, code, colour, dead, footer, key, keyed, switched_off};
use crate::dispatch::handler::HandlerError;
use crate::settings::text_setting;
use crate::ui::card::facts;
use crate::ui::render::{ButtonStyle, Rendered};

const FOLDER: &str = "data/plugins/";

fn state(v: &Viewer<'_>, state: &PluginState) -> String {
    match state {
        PluginState::Enabled => v.t("enabled"),
        PluginState::Disabled => v.t("disabled"),
        PluginState::Unapproved => v.t("awaiting"),
        PluginState::Failed(_) => v.t("not_loaded"),
    }
}

pub(super) async fn main(v: &Viewer<'_>) -> Result<Rendered, HandlerError> {
    let plugins = v.list().await?;
    let count = |f: fn(&PluginState) -> bool| plugins.iter().filter(|p| f(&p.state)).count();
    let (total, on) = (plugins.len(), count(|s| *s == PluginState::Enabled));
    let failed = count(|s| matches!(s, PluginState::Failed(_)));
    let states = [("count_on", on), ("count_off", total - on - failed), ("count_failed", failed)];
    let states = states.into_iter().filter(|(_, n)| *n > 0);
    let states = facts(states.map(|(key, n)| v.ta(key, &[("count", &n.to_string())])));
    let mut rows = vec![(v.t("installed"), Rendered::from(total.to_string()))];
    if !states.is_empty() {
        rows.push((v.t("states"), states.into()));
    }
    rows.push((v.t("folder"), code(FOLDER)));
    let r = Rendered::title(v.t("title")).fields(rows);
    let r = if switched_off(v.ctx) { r.note(v.t("switched_off")) } else { r };
    let r = keyed(r, [colour(key(v.t("marketplace"), "mkt", "0"), ButtonStyle::Primary)]);
    let installed = v.ta("installed_button", &[("count", &total.to_string())]);
    let r = keyed(r, [key(installed, "list", ""), key(v.t("add"), "install", "")]);
    Ok(keyed(r, [key(v.tr.get("menu.close", &[]), "close", "")]))
}

pub(super) async fn list(v: &Viewer<'_>) -> Result<Rendered, HandlerError> {
    let mut plugins = v.list().await?;
    plugins.sort_by(|a, b| a.name.cmp(&b.name));
    let r = Rendered::title(v.t("list_title"));
    if plugins.is_empty() {
        let r = r.note(v.t("none_installed")).fields([(v.t("folder"), code(FOLDER))]);
        return Ok(footer(v, r, "main", ""));
    }
    let rows: Vec<(String, Rendered)> = plugins
        .iter()
        .map(|p| {
            let why = match &p.state {
                PluginState::Failed(why) => why.chars().take(48).collect(),
                _ => String::new(),
            };
            (p.name.clone(), Rendered::switched(facts([state(v, &p.state), why]), p.state == PluginState::Enabled))
        })
        .collect();
    let r = r.fields(rows);
    let on = |p: &InstalledPlugin| p.state == PluginState::Enabled;
    let keys = plugins.iter().map(|p| Some(key(p.name.clone(), "view", &p.name)?.toggle(on(p))));
    Ok(footer(v, keyed(r, keys), "main", ""))
}

fn version(text: &str) -> [u64; 3] {
    let mut parts = text.trim().trim_start_matches(['v', 'V']).split('.').map(|chunk| {
        let digits: String = chunk.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().unwrap_or(0)
    });
    [(); 3].map(|()| parts.next().unwrap_or(0))
}

async fn newer(v: &Viewer<'_>, plugin: &InstalledPlugin) -> Option<String> {
    let entries = v.market(false).await.ok()?.entries;
    let entry = entries.into_iter().find(|e| e.id == plugin.name)?;
    (version(&entry.version) > version(&plugin.version)).then_some(entry.version)
}

pub(super) async fn plugin(v: &Viewer<'_>, name: &str) -> Result<Rendered, HandlerError> {
    let Some(p) = v.list().await?.into_iter().find(|p| p.name == name) else {
        return Ok(dead(v, "gone", "list", ""));
    };
    let newer = if v.owner { newer(v, &p).await } else { None };
    let about = if p.description.is_empty() { v.t("no_description") } else { p.description.clone() };
    let mut rows = vec![(v.t("states"), Rendered::switched(state(v, &p.state), p.state == PluginState::Enabled))];
    if let PluginState::Failed(why) = &p.state {
        rows.push((v.t("error"), why.as_str().into()));
    }
    if !p.commands.is_empty() {
        let suffix = text_setting(&*v.ctx.config, "CMD_SUFFIX").unwrap_or_default();
        let commands: Vec<String> = p.commands.iter().map(|c| format!("/{c}{suffix}")).collect();
        rows.push((v.t("commands"), commands.join(", ").into()));
    }
    let mut more = Vec::new();
    if v.owner
        && let Ok(card) = v.ctx.core.plugins_card(&v.actor, Some(v.chat), name).await
    {
        more.extend(asks(v, &card));
    }
    if !p.author.is_empty() {
        more.push((v.t("author"), p.author.clone().into()));
    }
    more.push((v.t("source"), code(p.source.as_str())));
    if p.commands.is_empty() && !p.kind.is_empty() {
        more.push((v.t("kind"), p.kind.clone().into()));
    }
    if !v.owner {
        let owner = match v.ctx.config.get("OWNER_ID") {
            Some(OptionValue::Int(id)) => id.to_string(),
            _ => String::new(),
        };
        more.push((v.t("your_id"), code(v.telegram.to_string())));
        more.push((v.t("owner_id"), code(owner)));
    }
    let r = Rendered::title(p.name.as_str())
        .about(code(p.version.as_str()))
        .note(about)
        .fields(rows.into_iter().chain(more));
    if !v.owner {
        return Ok(footer(v, r.note(v.t("not_owner")), "list", ""));
    }
    let r = match &newer {
        Some(newer) => {
            let update = key(v.ta("update_to", &[("version", newer)]), "update", name);
            keyed(r, [colour(update, ButtonStyle::Primary)])
        }
        None => r,
    };
    let mut keys = vec![match p.state {
        PluginState::Unapproved => colour(key(v.t("approve"), "card", name), ButtonStyle::Success),
        PluginState::Disabled => colour(key(v.t("enable"), "on", name), ButtonStyle::Success),
        PluginState::Enabled | PluginState::Failed(_) => key(v.t("disable"), "off", name),
    }];
    if !v.ctx.core.plugins_settings(&v.actor, Some(v.chat), name).await.unwrap_or_default().is_empty() {
        keys.push(key(v.t("settings"), "cfg", name));
    }
    keys.push(colour(key(v.t("uninstall"), "rmask", name), ButtonStyle::Danger));
    Ok(footer(v, keyed(r, keys), "list", ""))
}
