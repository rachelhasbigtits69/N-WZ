//! Translated strings embedded from `engine/i18n`, keys global across area files, falling back to English.
//! `I18n::embedded`: loads and rejects duplicates; `text`: fills `{name}` placeholders, erroring on a missing value;
//! `{{` writes a `{`, and a brace not around one word stays as it is.

use std::collections::HashMap;

use thiserror::Error;
use toml::{Table, Value};

const FALLBACK: &str = "en";

macro_rules! files {
    ($($area:literal),*) => {
        &[$(
            ("en", $area, include_str!(concat!("../../i18n/en/", $area, ".toml"))),
            ("bn", $area, include_str!(concat!("../../i18n/bn/", $area, ".toml"))),
        )*]
    };
}

const FILES: &[(&str, &str, &str)] = files!(
    "core",
    "registry",
    "queue",
    "gates",
    "prompts",
    "pipeline",
    "auth",
    "settings",
    "tg",
    "tg_router",
    "tg_tasks",
    "tg_status",
    "tg_access",
    "tg_admin",
    "tg_audit",
    "tg_system",
    "tg_help",
    "tg_plugins",
    "dl_http",
    "dl_torrent",
    "dl_aria2",
    "dl_qbit",
    "dl_jd",
    "dl_tg",
    "dl_ytdlp",
    "dl_gdrive",
    "dl_rclone",
    "proc_archive",
    "proc_probe",
    "proc_transcode",
    "ul_tg",
    "ul_dump",
    "ul_gdrive",
    "ul_rclone",
    "tg_done",
    "tg_uset",
    "tg_bset",
    "tg_session",
    "tg_images",
    "tg_select",
    "tg_portal",
    "tg_keys",
    "vault",
    "portal",
    "web",
    "web_api",
    "web_auth",
    "tg_web",
    "tg_stream",
    "tg_mega",
    "tg_jd",
    "tg_nzb",
    "tg_seedr",
    "tg_uphoster",
    "tg_youtube",
    "tg_clone",
    "tg_drive",
    "tg_rss",
    "tg_search",
    "ai",
    "tg_ai",
    "web_ai",
    "update"
);

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum I18nError {
    #[error("{lang}/{area}.toml: {reason}")]
    Parse { lang: String, area: String, reason: String },
    #[error("{lang}: key `{key}` is defined twice")]
    Duplicate { lang: String, key: String },
    #[error("no text for `{0}`")]
    UnknownKey(String),
    #[error("`{key}` needs a value for `{{{name}}}`")]
    MissingArg { key: String, name: String },
}

#[derive(Debug, Default)]
pub struct I18n {
    langs: HashMap<String, HashMap<String, String>>,
}

impl I18n {
    pub fn embedded() -> Result<Self, I18nError> {
        Self::from_files(FILES)
    }

    fn from_files(files: &[(&str, &str, &str)]) -> Result<Self, I18nError> {
        let mut i18n = Self::default();
        for &(lang, area, source) in files {
            let parse_error = |reason: String| I18nError::Parse { lang: lang.into(), area: area.into(), reason };
            let table: Table = source.parse().map_err(|e: toml::de::Error| parse_error(e.message().into()))?;
            let mut flat = Vec::new();
            flatten("", table, &mut flat).map_err(parse_error)?;
            let strings = i18n.langs.entry(lang.into()).or_default();
            for (key, text) in flat {
                if strings.insert(key.clone(), text).is_some() {
                    return Err(I18nError::Duplicate { lang: lang.into(), key });
                }
            }
        }
        Ok(i18n)
    }

    pub fn text(&self, lang: &str, key: &str, args: &[(&str, &str)]) -> Result<String, I18nError> {
        let template = [lang, FALLBACK]
            .iter()
            .find_map(|l| self.langs.get(*l)?.get(key))
            .ok_or_else(|| I18nError::UnknownKey(key.into()))?;
        fill(template, args).map_err(|name| I18nError::MissingArg { key: key.into(), name })
    }
}

fn flatten(prefix: &str, table: Table, out: &mut Vec<(String, String)>) -> Result<(), String> {
    for (name, value) in table {
        let key = if prefix.is_empty() { name } else { format!("{prefix}.{name}") };
        match value {
            Value::String(text) => out.push((key, text)),
            Value::Table(inner) => flatten(&key, inner, out)?,
            _ => return Err(format!("`{key}` isn't a string")),
        }
    }
    Ok(())
}

fn fill(template: &str, args: &[(&str, &str)]) -> Result<String, String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let inner = &rest[open + 1..];
        if let Some(literal) = inner.strip_prefix('{') {
            out.push_str(&rest[..=open]);
            rest = literal;
            continue;
        }
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let name = &inner[..inner.find(|c| !word(c)).unwrap_or(inner.len())];
        let close = open + 1 + name.len();
        if name.is_empty() || !rest[close..].starts_with('}') {
            out.push_str(&rest[..=open]);
            rest = inner;
            continue;
        }
        let value = args.iter().find(|(n, _)| *n == name).ok_or_else(|| name.to_owned())?.1;
        out.push_str(&rest[..open]);
        out.push_str(value);
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{FALLBACK, I18n, I18nError};

    #[test]
    fn every_key_in_another_language_exists_in_english() {
        let i18n = I18n::embedded().expect("embedded files load");
        let en = &i18n.langs[FALLBACK];
        for (lang, strings) in &i18n.langs {
            let extra: Vec<_> = strings.keys().filter(|k| !en.contains_key(*k)).collect();
            assert!(extra.is_empty(), "{lang} has keys en lacks: {extra:?}");
        }
    }

    #[test]
    fn every_error_a_plugin_may_name_has_a_text() {
        let i18n = I18n::embedded().expect("embedded files load");
        for key in ["plugin_failed", "plugin_refused", "plugin_kv_full", "plugin_tool_missing"] {
            assert!(i18n.text(FALLBACK, key, &[]).is_ok(), "{key}");
        }
    }

    fn sample() -> I18n {
        I18n::from_files(&[
            ("en", "a", "[task]\nfailed = \"{name} failed: {reason}\"\nonly_en = \"x\""),
            ("bn", "a", "task.failed = \"{name} ব্যর্থ: {reason}\""),
        ])
        .expect("loads")
    }

    #[test]
    fn placeholders_are_filled_and_missing_keys_fall_back_to_english() {
        let i18n = sample();
        let args = [("name", "a.mkv"), ("reason", "timeout")];
        assert_eq!(i18n.text("bn", "task.failed", &args).as_deref(), Ok("a.mkv ব্যর্থ: timeout"));
        assert_eq!(i18n.text("bn", "task.only_en", &[]).as_deref(), Ok("x"));
        assert_eq!(i18n.text("xx", "task.only_en", &[]).as_deref(), Ok("x"));
        assert_eq!(i18n.text("en", "nope", &[]), Err(I18nError::UnknownKey("nope".into())));
    }

    #[test]
    fn braces_that_are_no_placeholder_are_shown() {
        for (text, shown) in
            [("()[]{}-", "()[]{}-"), ("{{year}|{a}", "{year}|1"), ("{\"a\": {\"b\": 0}} {a}", "{\"a\": {\"b\": 0}} 1")]
        {
            assert_eq!(super::fill(text, &[("a", "1")]).as_deref(), Ok(shown));
        }
    }

    #[test]
    fn a_missing_placeholder_value_is_an_error_not_a_blank() {
        assert_eq!(
            sample().text("en", "task.failed", &[("name", "a")]),
            Err(I18nError::MissingArg { key: "task.failed".into(), name: "reason".into() })
        );
    }

    #[test]
    fn a_key_defined_twice_is_refused() {
        let result = I18n::from_files(&[("en", "a", "k = \"1\""), ("en", "b", "k = \"2\"")]);
        assert_eq!(result.err(), Some(I18nError::Duplicate { lang: "en".into(), key: "k".into() }));
    }
}
