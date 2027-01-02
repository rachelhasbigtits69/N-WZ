//! The Usenet Servers pages over `USENET_SERVERS`, a Python literal list; `password` is write-only, masked and never
//! in a callback, and values must not break out of their ini line or section. `stored`, `store`: read and save the
//! list; `page`, `keys`: server list and key pages; `view`, `edit`, `changed`, `add`, `added`, `empty`, `remove`: view
//! and change servers; `name_ok`, `writable`: check names and values.

use rmlx_engine::core::CoreError;
use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{OptionValue, Secret, Settings};

use self::repr::repr;
use super::super::{PER_PAGE, View, answer, blue, footer, held, key, keyed, pager, red, reveal, time_left};
use super::{py_text, t};
use crate::client::transport::Message;
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::input::{self, Input, Wanted, wait};
use crate::ui::render::Rendered;

mod repr;

const SETTING: &str = "USENET_SERVERS";
const BRACES: &[(&str, &str)] = &[("lb", "{"), ("rb", "}")];
const FIELDS: &[&str] = &[
    "name",
    "displayname",
    "host",
    "port",
    "timeout",
    "username",
    "password",
    "connections",
    "ssl",
    "ssl_verify",
    "ssl_ciphers",
    "enable",
    "required",
    "optional",
    "retention",
    "send_group",
    "priority",
];

fn ta(v: &View<'_>, key: &str, args: &[(&str, &str)]) -> String {
    v.tr.get(&format!("tg_nzb.{key}"), args)
}

fn stored(v: &View<'_>) -> Vec<Vec<(String, PyValue)>> {
    let Some(OptionValue::Str(text)) = v.ctx.config.get(SETTING) else { return Vec::new() };
    let Ok(PyValue::List(items)) = py_literal::parse(&text) else { return Vec::new() };
    items.iter().filter_map(one).collect()
}

fn one(item: &PyValue) -> Option<Vec<(String, PyValue)>> {
    let PyValue::Dict(pairs) = item else { return None };
    Some(pairs.iter().filter_map(|(k, v)| k.as_str().map(|k| (k.to_owned(), v.clone()))).collect())
}

fn field<'a>(server: &'a [(String, PyValue)], key: &str) -> Option<&'a str> {
    server.iter().find(|(k, _)| k == key).and_then(|(_, value)| value.as_str())
}

fn name_of(v: &View<'_>, server: &[(String, PyValue)]) -> String {
    server.iter().find(|(k, _)| k == "name").map_or_else(|| v.t("not_set"), |(_, value)| py_text(value))
}

fn shown(key: &str, value: &PyValue) -> String {
    let text = py_text(value);
    if key == "password" && !text.is_empty() { Secret::new(text).masked() } else { text }
}

fn int(value: &PyValue) -> Option<i64> {
    match value {
        PyValue::Int(n) => Some(*n),
        PyValue::Bool(on) => Some(i64::from(*on)),
        _ => None,
    }
}

fn truthy(value: &PyValue) -> bool {
    match value {
        PyValue::None | PyValue::Bool(false) => false,
        PyValue::Int(0) => false,
        PyValue::Float(n) => *n != 0.0,
        PyValue::Str(text) => !text.is_empty(),
        PyValue::Bool(true) | PyValue::Int(_) => true,
        PyValue::List(items) => !items.is_empty(),
        PyValue::Dict(pairs) => !pairs.is_empty(),
    }
}

fn name_ok(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '))
}

fn writable(text: &str) -> bool {
    !text.contains(['\r', '\n', '\0']) && !(text.contains('"') && text.contains('\''))
}

async fn store(v: &View<'_>, servers: &[Vec<(String, PyValue)>]) -> Result<(), CoreError> {
    let text = repr(servers);
    v.ctx.core.set_bot_setting(&v.actor, Some(v.chat), SETTING, Some(OptionValue::Str(text))).await
}

async fn refused(
    v: &View<'_>,
    message: &Message,
    why: &str,
    page: Result<Rendered, HandlerError>,
) -> Result<Rendered, HandlerError> {
    v.ctx.transport.send(message.at.chat, Some(message.at.id), &Rendered::from(why)).await?;
    page
}

async fn page(v: &View<'_>, start: usize, editing: bool) -> Result<Rendered, HandlerError> {
    let all = stored(v);
    let state = if editing { "e" } else { "v" };
    let hint = t(v, if all.is_empty() { "no_servers_yet" } else { "servers_hint" });
    let shown = all.iter().enumerate().skip(start).take(PER_PAGE);
    let shown = shown.map(|(index, server)| key(name_of(v, server), "nzb", &format!("ser:{index}:0:{state}")));
    let r = keyed(Rendered::title(t(v, "servers_title")).note(hint), shown);
    let r = pager(r, start, all.len(), "nzb", &start.to_string(), |to| format!("srv:{to}:{state}"));
    Ok(footer(v, keyed(r, [blue(key(t(v, "add_new"), "nzb", "add"))]), "nzb", "p:0:v"))
}

async fn keys(v: &View<'_>, index: usize, start: usize, editing: bool) -> Result<Rendered, HandlerError> {
    let all = stored(v);
    let Some(server) = all.get(index) else { return page(v, 0, editing).await };
    let state = if editing { "e" } else { "v" };
    let hint = v.t(if editing { "options_edit" } else { "options_view" });
    let shown = server.iter().skip(start).take(PER_PAGE);
    let shown = shown.map(|(name, _)| key(name.replace('_', " "), "nzb", &format!("sev:{index}:{state}:{name}")));
    let r = keyed(Rendered::title(name_of(v, server)).about(t(v, "servers_title")).note(hint), shown);
    let r = pager(r, start, server.len(), "nzb", &start.to_string(), |to| format!("ser:{index}:{to}:{state}"));
    let other = if editing {
        key(v.t("view_state"), "nzb", &format!("ser:{index}:{start}:v"))
    } else {
        blue(key(v.t("edit_state"), "nzb", &format!("ser:{index}:{start}:e")))
    };
    let remove = red(key(t(v, "remove_server"), "nzb", &format!("rem:{index}")));
    Ok(footer(v, keyed(r, [other, remove]), "nzb", "srv:0:v"))
}

async fn view(v: &View<'_>, press: &Press, index: usize, key: &str) -> Result<(), HandlerError> {
    let all = stored(v);
    match all.get(index).and_then(|server| server.iter().find(|(k, _)| k == key)) {
        Some((_, value)) => reveal(v, press, key, shown(key, value)).await,
        None => answer(v, press, &t(v, "invalid_server_or_key"), true).await,
    }
}

async fn edit(v: &View<'_>, press: &Press, index: usize, field: &str) -> Result<(), HandlerError> {
    if input::refused(v.ctx, press).await? {
        return Ok(());
    }
    answer(v, press, "", false).await?;
    let all = stored(v);
    let server = all.get(index).filter(|s| s.iter().any(|(k, _)| k == field));
    let Some(server) = server else { return answer(v, press, &t(v, "invalid_server_or_key"), true).await };
    let now = server.iter().find(|(k, _)| k == field).map_or_else(String::new, |(_, value)| shown(field, value));
    let prompt = Rendered::title(field).about(name_of(v, server)).fields([(v.t("now"), held(v, &now))]);
    let prompt = keyed(prompt.note(v.t("send_value")), [key(v.t("empty"), "nzb", &format!("sem:{index}:{field}"))]);
    let prompt = footer(v, prompt, "nzb", &format!("ser:{index}:0:e"));
    v.show(press, &time_left(v, prompt.clone())).await?;
    let rendered = match wait(v.ctx, press, Wanted::Text, &prompt).await {
        Input::Ended => return Ok(()),
        Input::TimedOut => keys(v, index, 0, true).await?,
        Input::Got(message) => changed(v, &message, index, field).await?,
    };
    v.show(press, &rendered).await
}

async fn changed(v: &View<'_>, message: &Message, index: usize, key: &str) -> Result<Rendered, HandlerError> {
    let mut all = stored(v);
    let invalid = t(v, "invalid_server_or_key");
    if !all.get(index).is_some_and(|s| s.iter().any(|(k, _)| k == key)) {
        return refused(v, message, &invalid, page(v, 0, false).await).await;
    }
    let typed = message.text.trim();
    let value = if !typed.is_empty() && typed.chars().all(|c| c.is_ascii_digit()) {
        PyValue::Int(typed.parse().unwrap_or_default())
    } else {
        PyValue::Str(typed.to_owned())
    };
    if matches!(key, "port" | "connections") && !matches!(value, PyValue::Int(n) if n > 0) {
        let keys = keys(v, index, 0, true).await;
        return refused(v, message, &ta(v, "positive_int", &[("key", key)]), keys).await;
    }
    if matches!(key, "timeout" | "retention" | "priority") && !matches!(value, PyValue::Int(_)) {
        let keys = keys(v, index, 0, true).await;
        return refused(v, message, &ta(v, "must_be_int", &[("key", key)]), keys).await;
    }
    let refused_value = match &value {
        PyValue::Str(text) if key == "name" => {
            !name_ok(text)
                || all.iter().enumerate().any(|(at, s)| at != index && field(s, "name") == Some(text.as_str()))
        }
        PyValue::Str(text) => !writable(text),
        _ => key == "name",
    };
    if refused_value {
        return refused(v, message, &t(v, "invalid_value"), page(v, 0, false).await).await;
    }
    if let Some(slot) = all.get_mut(index).and_then(|s| s.iter_mut().find(|(k, _)| k == key)) {
        slot.1 = value;
    }
    let keys = keys(v, index, 0, true).await;
    match store(v, &all).await {
        Ok(()) => keys,
        Err(error) => refused(v, message, &crate::ui::render::error(v.tr, &error).text(), keys).await,
    }
}

async fn add(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    if input::refused(v.ctx, press).await? {
        return Ok(());
    }
    answer(v, press, "", false).await?;
    let prompt = Rendered::title(t(v, "add_title")).note(t(v, "add_prompt")).example(ta(v, "add_example", BRACES));
    let prompt = footer(v, prompt, "nzb", "srv:0:v");
    v.show(press, &time_left(v, prompt.clone())).await?;
    let rendered = match wait(v.ctx, press, Wanted::Text, &prompt).await {
        Input::Ended => return Ok(()),
        Input::TimedOut => page(v, 0, false).await?,
        Input::Got(message) => added(v, &message).await?,
    };
    v.show(press, &rendered).await
}

async fn added(v: &View<'_>, message: &Message) -> Result<Rendered, HandlerError> {
    let typed = message.text.trim();
    if !typed.starts_with('{') || !typed.ends_with('}') {
        return refused(v, message, &ta(v, "invalid_dict", BRACES), page(v, 0, false).await).await;
    }
    let server = match py_literal::parse(typed) {
        Err(_) => return refused(v, message, &ta(v, "invalid_dict", BRACES), page(v, 0, false).await).await,
        Ok(value) => match one(&value) {
            Some(server) => server,
            None => return refused(v, message, &ta(v, "invalid_dict", BRACES), page(v, 0, false).await).await,
        },
    };
    let get = |key: &str| server.iter().find(|(k, _)| k == key).map(|(_, value)| value);
    let missing: Vec<&str> = ["name", "host", "username", "password"]
        .into_iter()
        .filter(|key| get(key).is_none_or(|value| !truthy(value)))
        .collect();
    if !missing.is_empty() {
        let why = ta(v, "missing_fields", &[("fields", &missing.join(", "))]);
        return refused(v, message, &why, page(v, 0, false).await).await;
    }
    for key in ["port", "connections"] {
        if !get(key).is_some_and(|value| int(value).is_some_and(|n| n > 0)) {
            return refused(v, message, &ta(v, "positive_int", &[("key", key)]), page(v, 0, false).await).await;
        }
    }
    let invalid = t(v, "invalid_server");
    let mut all = stored(v);
    let name = get("name").and_then(PyValue::as_str);
    if !name.is_some_and(name_ok) || all.iter().any(|s| field(s, "name") == name) {
        return refused(v, message, &invalid, page(v, 0, false).await).await;
    }
    let mut kept = Vec::new();
    for (key, value) in &server {
        if !FIELDS.contains(&key.as_str()) {
            continue;
        }
        let plain = matches!(value, PyValue::None | PyValue::Bool(_) | PyValue::Int(_) | PyValue::Float(_))
            || matches!(value, PyValue::Str(text) if writable(text));
        if !plain {
            return refused(v, message, &invalid, page(v, 0, false).await).await;
        }
        kept.push((key.clone(), value.clone()));
    }
    all.push(kept);
    match store(v, &all).await {
        Ok(()) => page(v, 0, false).await,
        Err(error) => {
            refused(v, message, &crate::ui::render::error(v.tr, &error).text(), page(v, 0, false).await).await
        }
    }
}

async fn empty(v: &View<'_>, press: &Press, index: usize, key: &str) -> Result<(), HandlerError> {
    let mut all = stored(v);
    let value = PyValue::Str(String::new());
    let there = match all.get_mut(index) {
        Some(server) => {
            match server.iter_mut().find(|(k, _)| k == key) {
                Some(slot) => slot.1 = value,
                None => server.push((key.to_owned(), value)),
            }
            true
        }
        None => false,
    };
    if there && let Err(error) = store(v, &all).await {
        let at = press.callback.message;
        v.ctx.transport.send(at.chat, None, &crate::ui::render::error(v.tr, &error)).await?;
    }
    v.show(press, &keys(v, index, 0, true).await?).await
}

async fn remove(v: &View<'_>, press: &Press, index: usize) -> Result<(), HandlerError> {
    let mut all = stored(v);
    if all.get(index).is_none() {
        answer(v, press, &t(v, "invalid_server"), true).await?;
    } else {
        answer(v, press, "", false).await?;
        all.remove(index);
        if let Err(error) = store(v, &all).await {
            let at = press.callback.message;
            v.ctx.transport.send(at.chat, None, &crate::ui::render::error(v.tr, &error)).await?;
        }
    }
    v.show(press, &page(v, 0, false).await?).await
}

pub(super) async fn press(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    let args = press.data.args();
    let (kind, rest) = args.split_once(':').unwrap_or((args, ""));
    match kind {
        "srv" => {
            answer(v, press, "", false).await?;
            let (start, state) = rest.split_once(':').unwrap_or((rest, "v"));
            v.show(press, &page(v, start.parse().unwrap_or(0), state == "e").await?).await
        }
        "ser" => {
            answer(v, press, "", false).await?;
            let (index, rest) = rest.split_once(':').unwrap_or((rest, ""));
            let (start, state) = rest.split_once(':').unwrap_or((rest, "v"));
            let index = index.parse().unwrap_or(usize::MAX);
            v.show(press, &keys(v, index, start.parse().unwrap_or(0), state == "e").await?).await
        }
        "sev" => {
            let (index, rest) = rest.split_once(':').unwrap_or((rest, ""));
            let (state, key) = rest.split_once(':').unwrap_or((rest, ""));
            let index = index.parse().unwrap_or(usize::MAX);
            if state == "e" { edit(v, press, index, key).await } else { view(v, press, index, key).await }
        }
        "add" => add(v, press).await,
        "rem" => remove(v, press, rest.parse().unwrap_or(usize::MAX)).await,
        "sem" => {
            answer(v, press, "", false).await?;
            let (index, key) = rest.split_once(':').unwrap_or((rest, ""));
            empty(v, press, index.parse().unwrap_or(usize::MAX), key).await
        }
        _ => {
            answer(v, press, "", false).await?;
            v.show(press, &page(v, 0, false).await?).await
        }
    }
}

#[cfg(test)]
mod tests;
