//! The SABnzbd `[misc]` options editor and sync; only allowlisted names are set and password names are write-only.
//! `options`, `page`: list the live options; `set`, `default`, `store`: save or drop an option; `typed`, `py_text`:
//! WZML-X's value parsing; `edit`, `sync`, `press`: handle buttons, prompts and sync.

mod servers;

use rmlx_engine::core::CoreError;
use rmlx_types::options::sabnzbd;
use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{OptionValue, Secret, Settings};

use super::{
    PER_PAGE, View, answer, blue, footer, held, jump, key, keyed, pager, red, refusal, reveal, stored, time_left,
};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::input::{self, Input, Wanted, wait};
use crate::ui::render::Rendered;

const SETTING: &str = "SABNZBD_OPTIONS";

fn t(v: &View<'_>, key: &str) -> String {
    v.tr.get(&format!("tg_nzb.{key}"), &[])
}

async fn options(v: &View<'_>) -> Result<Vec<(String, String)>, HandlerError> {
    let mut all = v.ctx.core.daemon_options(&v.actor, Some(v.chat), "sabnzbd").await?;
    for (key, value) in stored(v, SETTING) {
        match all.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => all.push((key, value)),
        }
    }
    for (key, value) in &mut all {
        if (key.contains("passw") || key.contains("secret")) && !value.is_empty() {
            *value = Secret::new(std::mem::take(value)).masked();
        }
    }
    Ok(all)
}

async fn page(v: &View<'_>, start: &str, editing: bool) -> Result<Rendered, HandlerError> {
    let all = options(v).await?;
    let state = if editing { "e" } else { "v" };
    let title = v.ta("options", &[("name", &v.t("nzb"))]);
    let data = |to: &str| format!("p:{to}:{state}");
    if start == "all" {
        return Ok(jump(v, &title, all.iter().map(|(name, _)| name.as_str()), "nzb", data));
    }
    let start = start.parse().unwrap_or(0);
    let shown = all.iter().skip(start).take(PER_PAGE);
    let shown = shown.map(|(name, _)| key(name.replace('_', " "), "nzb", &format!("o{state}:{name}")));
    let hint = v.t(if editing { "options_edit" } else { "options_view" });
    let r = pager(keyed(Rendered::title(title).note(hint), shown), start, all.len(), "nzb", "all", data);
    let other = if editing {
        key(v.t("view_state"), "nzb", &format!("p:{start}:v"))
    } else {
        blue(key(v.t("edit_state"), "nzb", &format!("p:{start}:e")))
    };
    let r = keyed(r, [other, key(t(v, "servers"), "nzb", "srv:0:v"), key(v.t("sync"), "nzb", "sync")]);
    Ok(footer(v, r, "root", ""))
}

async fn refused(v: &View<'_>, what: &str, why: String) -> Result<Rendered, HandlerError> {
    Ok(refusal(what, &why, page(v, "0", true).await?))
}

async fn set(v: &View<'_>, key: &str, value: &str) -> Result<Rendered, HandlerError> {
    if let Err(name) = sabnzbd::check(key) {
        return refused(v, key, v.ta("refused_option", &[("name", &name)])).await;
    }
    let mut pairs = stored(v, SETTING);
    match pairs.iter_mut().find(|(k, _)| k == key) {
        Some(slot) => value.clone_into(&mut slot.1),
        None => pairs.push((key.to_owned(), value.to_owned())),
    }
    match store(v, pairs).await {
        Ok(()) => page(v, "0", true).await,
        Err(error) => refused(v, key, crate::ui::render::error(v.tr, &error).text()).await,
    }
}

async fn default(v: &View<'_>, key: &str) -> Result<Rendered, HandlerError> {
    let mut pairs = stored(v, SETTING);
    pairs.retain(|(k, _)| k != key);
    match store(v, pairs).await {
        Ok(()) => page(v, "0", true).await,
        Err(error) => refused(v, key, crate::ui::render::error(v.tr, &error).text()).await,
    }
}

async fn store(v: &View<'_>, pairs: Vec<(String, String)>) -> Result<(), CoreError> {
    let list = pairs.into_iter().map(|(k, v)| OptionValue::Str(format!("{k}={v}"))).collect();
    v.ctx.core.set_bot_setting(&v.actor, Some(v.chat), SETTING, Some(OptionValue::List(list))).await
}

fn typed(value: &str) -> Option<String> {
    if !value.starts_with('[') || !value.ends_with(']') {
        return Some(value.to_owned());
    }
    match py_literal::parse(value) {
        Ok(PyValue::List(items)) => Some(items.iter().map(py_text).collect::<Vec<_>>().join(",")),
        _ => None,
    }
}

fn py_text(value: &PyValue) -> String {
    match value {
        PyValue::Str(s) => s.clone(),
        PyValue::Bool(true) => "True".into(),
        PyValue::Bool(false) => "False".into(),
        PyValue::None => "None".into(),
        PyValue::Int(n) => n.to_string(),
        PyValue::Float(n) => n.to_string(),
        PyValue::List(items) => items.iter().map(py_text).collect::<Vec<_>>().join(","),
        PyValue::Dict(pairs) => pairs.iter().map(|(k, v)| format!("{},{}", py_text(k), py_text(v))).collect(),
    }
}

async fn edit(v: &View<'_>, press: &Press, name: &str) -> Result<(), HandlerError> {
    if input::refused(v.ctx, press).await? {
        return Ok(());
    }
    answer(v, press, "", false).await?;
    let now = options(v).await?.into_iter().find(|(k, _)| k == name).map(|(_, v)| v).unwrap_or_default();
    let prompt = Rendered::title(name).fields([(v.t("now"), held(v, &now))]).note(v.t("send_value"));
    let prompt = prompt.note(t(v, "list_hint")).example(t(v, "list_example"));
    let keys = [red(key(t(v, "default"), "nzb", &format!("d:{name}"))), key(v.t("empty"), "nzb", &format!("m:{name}"))];
    let prompt = footer(v, keyed(prompt, keys), "nzb", "p:0:e");
    v.show(press, &time_left(v, prompt.clone())).await?;
    let rendered = match wait(v.ctx, press, Wanted::Text, &prompt).await {
        Input::Ended => return Ok(()),
        Input::TimedOut => page(v, "0", true).await?,
        Input::Got(message) => match typed(message.text.trim()) {
            Some(value) => set(v, name, &value).await?,
            None => page(v, "0", true).await?,
        },
    };
    v.show(press, &rendered).await
}

async fn sync(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    let servers = match v.ctx.config.get("USENET_SERVERS") {
        Some(OptionValue::Str(text)) => {
            matches!(py_literal::parse(&text), Ok(PyValue::List(items)) if !items.is_empty())
        }
        _ => false,
    };
    if !servers {
        return answer(v, press, &t(v, "sync_paused"), false).await;
    }
    answer(v, press, &v.t("sync_started"), true).await?;
    let synced = v.ctx.core.sync_daemon(&v.actor, Some(v.chat), "sabnzbd").await;
    let page = page(v, "0", false).await?;
    let shown = match synced {
        Ok(()) => page,
        Err(error) => refusal(&v.t("nzb"), &crate::ui::render::error(v.tr, &error).text(), page),
    };
    v.show(press, &shown).await
}

pub(super) async fn press(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    let args = press.data.args();
    if ["srv", "ser", "sev", "sem", "add", "rem"].iter().any(|p| args.starts_with(p)) {
        return servers::press(v, press).await;
    }
    let (kind, rest) = args.split_once(':').unwrap_or((args, ""));
    match kind {
        "sync" => sync(v, press).await,
        "ov" => {
            let value = options(v).await?.into_iter().find(|(k, _)| k == rest).map(|(_, v)| v);
            reveal(v, press, rest, value.unwrap_or_default()).await
        }
        "oe" => edit(v, press, rest).await,
        "p" => {
            answer(v, press, "", false).await?;
            let (start, state) = rest.split_once(':').unwrap_or((rest, "v"));
            let page = page(v, start, state == "e").await?;
            v.show(press, &page).await
        }
        "d" => {
            answer(v, press, "", false).await?;
            let page = default(v, rest).await?;
            v.show(press, &page).await
        }
        "m" => {
            answer(v, press, "", false).await?;
            let page = set(v, rest, "").await?;
            v.show(press, &page).await
        }
        _ => {
            answer(v, press, "", false).await?;
            let page = page(v, "0", false).await?;
            v.show(press, &page).await
        }
    }
}

#[cfg(test)]
mod tests;
