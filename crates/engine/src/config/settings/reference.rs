//! Generates `docs/config.md` from the declared settings, with a test against drift. `reference`: the document;
//! `kind_text`, `value_text`: how types and defaults print; secret defaults never appear.

use std::fmt::Write as _;

use rmlx_types::{Kind, OptionValue, PyShape, Scope, Sensitivity, SettingSpec};

use crate::config::i18n::{I18n, I18nError};

const HEADER: &str = "# Config reference

Generated from the settings the code declares (`rmlx_types::settings()`), so don't edit it by hand. After changing a
setting, regenerate it with `RMLX_BLESS=1 cargo nextest run -p rmlx-engine config_reference`.

Set a key in `config.toml` or as an environment variable; the environment wins. Keys that aren't `locked` can also be
changed at runtime, which overrides both (architecture §8.7). A list in the environment is separated by spaces.

| Key | Type | Default | Scope | Who may change it at runtime | Description |
|---|---|---|---|---|---|
";

pub fn reference(specs: &[SettingSpec], i18n: &I18n) -> Result<String, I18nError> {
    let mut out = HEADER.to_owned();
    for spec in specs {
        let default = match &spec.default {
            _ if spec.secret => "—".to_owned(),
            Some(value) => format!("`{}`", value_text(value)),
            None => "—".to_owned(),
        };
        let scope = match spec.scope {
            Scope::Bot => "bot",
            Scope::User => "user, falls back to the bot's",
        };
        let editor = match spec.sensitivity {
            Sensitivity::Locked => "nobody (`locked`)",
            Sensitivity::Owner => "owner",
            Sensitivity::Sudo => "sudo",
        };
        let secret = if spec.secret { "; write-only secret" } else { "" };
        let description = i18n.text("en", &spec.description, &[])?.replace('|', "\\|");
        let _ = writeln!(
            out,
            "| `{}` | {} | {default} | {scope} | {editor}{secret} | {description} |",
            spec.key,
            kind_text(&spec.kind)
        );
    }
    Ok(out)
}

fn kind_text(kind: &Kind) -> String {
    let range = |min: Option<String>, max: Option<String>| match (min, max) {
        (Some(min), Some(max)) => format!(", {min} to {max}"),
        (Some(min), None) => format!(", at least {min}"),
        (None, Some(max)) => format!(", at most {max}"),
        (None, None) => String::new(),
    };
    match kind {
        Kind::Bool => "bool".into(),
        Kind::Int { min, max } => format!("integer{}", range(min.map(|n| n.to_string()), max.map(|n| n.to_string()))),
        Kind::Float { min, max } => format!("number{}", range(min.map(|n| n.to_string()), max.map(|n| n.to_string()))),
        Kind::Str { choices } if choices.is_empty() => "text".into(),
        Kind::Str { choices } => {
            format!("one of {}", choices.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", "))
        }
        Kind::List(inner) => format!("list of {}", kind_text(inner)),
        Kind::Pairs => "list of `key=value`".into(),
        Kind::Python(PyShape::Dict) => "Python dict".into(),
        Kind::Python(PyShape::DictOfLists) => "Python dict of lists".into(),
        Kind::Python(PyShape::Servers) => "Python list of server dicts".into(),
        Kind::Any => "any".into(),
    }
}

pub(crate) fn value_text(value: &OptionValue) -> String {
    match value {
        OptionValue::Bool(b) => b.to_string(),
        OptionValue::Int(n) => n.to_string(),
        OptionValue::Float(n) => n.to_string(),
        OptionValue::Str(s) => s.clone(),
        OptionValue::List(items) => items.iter().map(value_text).collect::<Vec<_>>().join(" "),
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::settings;

    use super::*;

    const PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/config.md");

    #[test]
    fn config_reference_is_up_to_date() {
        let generated = reference(&settings(), &I18n::embedded().unwrap()).unwrap();
        if std::env::var_os("RMLX_BLESS").is_some() {
            std::fs::write(PATH, &generated).unwrap();
            return;
        }
        assert!(
            generated == include_str!("../../../../../docs/config.md"),
            "docs/config.md is stale: run `RMLX_BLESS=1 cargo nextest run -p rmlx-engine config_reference`"
        );
    }

    #[test]
    fn every_field_of_a_setting_shows_in_the_reference() {
        let i18n = I18n::embedded().unwrap();
        let before = reference(&settings(), &i18n).unwrap();
        let changes: [fn(&mut SettingSpec); 7] = [
            |s| s.key = "QUEUE_EVERYTHING".into(),
            |s| s.kind = Kind::Int { min: Some(0), max: Some(9) },
            |s| s.default = Some(OptionValue::Int(4)),
            |s| s.scope = Scope::User,
            |s| s.sensitivity = Sensitivity::Owner,
            |s| s.secret = true,
            |s| s.description = "setting.queue_upload".into(),
        ];
        for (i, change) in changes.iter().enumerate() {
            let mut specs = settings();
            change(specs.iter_mut().find(|s| s.key == "QUEUE_ALL").unwrap());
            assert_ne!(reference(&specs, &i18n).unwrap(), before, "change {i}");
        }
    }

    #[test]
    fn a_secret_default_is_never_printed() {
        let mut specs = settings();
        let token = specs.iter_mut().find(|s| s.key == "BOT_TOKEN").unwrap();
        token.default = Some(OptionValue::Str("123456:default-token-value".into()));
        assert!(!reference(&specs, &I18n::embedded().unwrap()).unwrap().contains("default-token-value"));
    }
}
