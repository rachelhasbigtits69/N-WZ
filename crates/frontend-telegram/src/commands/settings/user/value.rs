//! Shows the values of `/usetting`. `value`: a key's value, short for a page or `full` for its own screen; `borrowed`:
//! whether it is the bot's default, which `hidden` keys never show; `text`, `dict`, `metadata`: read stored
//! forms; `entries`: a named list's entries, `names` only their names.

use rmlx_types::OptionValue;
use rmlx_types::py_literal::{self, PyValue};

use super::parse::{DICTS, cat_lines, repr};
use super::{Values, View, uphoster};
use crate::ui::format::size;
use crate::ui::render::Rendered;

const SHORT: usize = 40;
const LONG: usize = 1500;

const UNSHOWN: &[&str] = &[
    "INDEX_URL",
    "NAME_SWAP",
    "METADATA",
    "AUDIO_METADATA",
    "VIDEO_METADATA",
    "SUBTITLE_METADATA",
    "CLONE_DUMP_CHATS",
    "CLONE_EXCLUDED_EXTENSIONS",
    "CLONE_FILTERS",
];

const OWN_ONLY: &[&str] = &["BUZZHEAVIER_FOLDER_ID", "MEGA_EMAIL", "MEGA_PASSWORD", "SEEDR_EMAIL", "SEEDR_PASSWORD"];

fn hidden(key: &str) -> bool {
    UNSHOWN.contains(&key) || OWN_ONLY.contains(&key)
}

pub(super) fn pm_forced(v: &View<'_>) -> bool {
    v.bot_on("BOT_PM") || v.bot_on("SAFE_MODE")
}

pub(super) fn borrowed(values: &Values, key: &str) -> bool {
    values.own(key).is_none() && !hidden(key) && key != "LEECH_DUMP_CHATS" && !text(values.shown(key)).trim().is_empty()
}

pub(super) fn value(v: &View<'_>, values: &Values, key: &str, full: bool) -> Rendered {
    let none = || Rendered::new().italic(v.t("not_set"));
    let set = |set: bool| if set { Rendered::new().bold(v.t("is_set")) } else { none() };
    if Values::file(key).is_some() {
        return set(values.stored(key));
    }
    let own = values.own(key);
    let shown = if hidden(key) { own } else { values.shown(key) };
    let own_folder = key == "INDEX_URL" && values.own("GDRIVE_ID").is_some();
    if own.is_none() && UNSHOWN.contains(&key) && !own_folder && !text(values.shown(key)).trim().is_empty() {
        return Rendered::new().italic(v.t("bot_default"));
    }
    let words = text(shown);
    match key {
        "USER_SESSION" => return set(own.is_some()),
        "BOT_PM" if pm_forced(v) => return Rendered::switched(v.t("force_enabled"), true),
        "DRIVE_CAT_MODE" if !v.bot_on("DRIVE_CATEGORY_MODE") => {
            return Rendered::switched(v.t("force_disabled"), false);
        }
        "LEECH_SPLIT_SIZE" => return Rendered::new().bold(size(words.parse().unwrap_or(0))),
        "UPHOSTER_SERVICE" => return Rendered::new().bold(uphoster::current(v, shown)),
        "LEECH_DUMP_CHATS" if !full || own.is_none() => return dumps(v, own),
        "LEECH_DUMP_CHATS" | "DRIVE_CAT" | "CLONE_DUMP_CHATS" | "UPLOAD_PATHS" if full && own.is_some() => {
            return entries(v, values, key);
        }
        _ if values.hidden(key) && !hidden(key) => return set(true),
        _ => {}
    }
    if let Some(OptionValue::Bool(on)) = shown {
        let state = if *on { "on" } else { "off" };
        return match v.maybe(&format!("state.{key}.{state}")) {
            Some(words) => Rendered::new().bold(words),
            None => Rendered::switched(v.t(&format!("state.{state}")), *on),
        };
    }
    if words.trim().is_empty() {
        return Rendered::new().italic(v.maybe(&format!("empty.{key}")).unwrap_or_else(|| v.t("not_set")));
    }
    if let Some(named) = v.maybe(&format!("choice.{key}.{words}")) {
        return Rendered::new().bold(named);
    }
    let names = if full && own.is_some() { Vec::new() } else { names(key, shown) };
    let words = match key {
        _ if !names.is_empty() => names.join(", "),
        "EXCLUDED_EXTENSIONS" | "CLONE_EXCLUDED_EXTENSIONS" => {
            words.split([' ', ',']).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(", ")
        }
        k if k.ends_with("METADATA") => metadata(&words).join(", "),
        _ if full => words,
        _ => words.split_whitespace().collect::<Vec<_>>().join(" "),
    };
    Rendered::new().code(clip(words, if full { LONG } else { SHORT }))
}

fn clip(text: String, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text,
    }
}

pub(super) fn text(value: Option<&OptionValue>) -> String {
    match value {
        None => String::new(),
        Some(OptionValue::Str(s)) => s.clone(),
        Some(OptionValue::Int(n)) => n.to_string(),
        Some(OptionValue::Float(n)) => n.to_string(),
        Some(OptionValue::Bool(b)) => b.to_string(),
        Some(OptionValue::List(items)) => items.iter().map(|i| text(Some(i))).collect::<Vec<_>>().join(", "),
    }
}

pub(super) fn dict(value: Option<&OptionValue>) -> Vec<(String, PyValue)> {
    let Some(OptionValue::Str(text)) = value else { return Vec::new() };
    let Ok(PyValue::Dict(pairs)) = py_literal::parse(text) else { return Vec::new() };
    pairs.into_iter().filter_map(|(k, v)| Some((k.as_str()?.to_owned(), v))).collect()
}

fn names(key: &str, value: Option<&OptionValue>) -> Vec<String> {
    match key {
        "DRIVE_CAT" => cat_lines(&text(value)).into_iter().map(|(name, _, _)| name).collect(),
        _ if DICTS.contains(&key) || key.starts_with("CLONE_") => {
            dict(value).into_iter().map(|(name, _)| name).collect()
        }
        _ => Vec::new(),
    }
}

fn dumps(v: &View<'_>, own: Option<&OptionValue>) -> Rendered {
    let own = names("LEECH_DUMP_CHATS", own);
    let extra = dict(v.bot("LEECH_DUMP_CHATS").as_ref()).iter().filter(|(k, _)| !own.contains(k)).count();
    let r = if own.is_empty() {
        Rendered::new().italic(v.t("not_set"))
    } else {
        Rendered::new().code(clip(own.join(", "), SHORT))
    };
    if extra == 0 { r } else { r.plain(v.ta("owner_named", &[("count", &extra.to_string())])) }
}

fn entries(v: &View<'_>, values: &Values, key: &str) -> Rendered {
    let own = values.own(key);
    let lines: Vec<(String, String)> = if key == "DRIVE_CAT" {
        let main = (v.t("default_cat"), text(values.shown("GDRIVE_ID")), text(values.own("INDEX_URL")));
        let cats = std::iter::once(main).filter(|(_, id, _)| !id.is_empty()).chain(cat_lines(&text(own)));
        cats.map(|(name, id, index)| (name, if index.is_empty() { id } else { format!("{id} | {index}") })).collect()
    } else {
        let shown = |value: PyValue| match value {
            PyValue::Str(s) => s,
            other => repr(&other),
        };
        dict(own).into_iter().map(|(name, value)| (name, shown(value))).collect()
    };
    if lines.is_empty() {
        return Rendered::new().italic(v.t("not_set"));
    }
    lines.into_iter().fold(Rendered::new(), |r, (name, to)| r.plain("\n").plain(name).plain("  ").code(to))
}

pub(super) fn metadata(text: &str) -> Vec<String> {
    super::parse::metadata(text).unwrap_or_default().into_iter().map(|(k, v)| format!("{k}={v}")).collect()
}
