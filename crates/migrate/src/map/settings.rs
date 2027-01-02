//! Imports the bot's settings. `bot`: what one key becomes, shared with `adopt`; `config_toml`: writes `config.toml`
//! without locked keys; `overrides`: only values changed at runtime; `daemons`: aria2 and qBittorrent options;
//! `deprecations`, `web_password_note`: renames, with the old branch's inverted switches, and report notes; `spaced`:
//! its `\s` for a space.

use bson::{Bson, Document};
use rmlx_engine::config::settings::Config;
use rmlx_types::{Sensitivity, Settings};

use super::value::{Misfit, convert, shown, toml};
use super::{Ctx, Specs};
use crate::keys::{Fate, fate};
use crate::{MigrateError, Report};

#[derive(Debug, PartialEq)]
pub(crate) enum Bot {
    Override(rmlx_types::OptionValue),
    Same,
    Locked,
    Dropped(&'static str),
    Misfit,
    Keep,
}

pub(crate) fn bot(specs: &Specs, config: &Config, key: &str, value: &Bson) -> Bot {
    if let Some(Fate::Dropped(why)) = fate(key) {
        return Bot::Dropped(why);
    }
    let Some(spec) = specs.get(key) else { return Bot::Keep };
    if spec.sensitivity == Sensitivity::Locked {
        return Bot::Locked;
    }
    match convert(spec, value) {
        Err(Misfit) => Bot::Misfit,
        Ok(Some(value)) if config.get(key).as_ref() != Some(&value) => Bot::Override(value),
        Ok(_) => Bot::Same,
    }
}

const RENAMED: &[(&str, &str)] = &[
    ("GOFILE_API", "GOFILE_TOKEN"),
    ("BUZZHEAVIER_API", "BUZZHEAVIER_TOKEN"),
    ("EXTENSION_FILTER", "EXCLUDED_EXTENSIONS"),
    ("FSUB_IDS", "FORCE_SUB_IDS"),
    ("TOKEN_TIMEOUT", "VERIFY_TIMEOUT"),
    ("STORAGE_THRESHOLD", "STORAGE_LIMIT"),
    ("GDRIVE_LIMIT", "GD_DL_LIMIT"),
    ("GD_INFO", "GD_DESP"),
    ("USER_TD_MODE", "DRIVE_CATEGORY_MODE"),
    ("USER_TD_SA", "DRIVE_CATEGORY_SA"),
    ("INCOMPLETE_TASK_NOTIFIER", "INC_TASK_NOTIFY"),
    ("RSS_CHAT_ID", "RSS_CHAT"),
    ("CAP_FONT", "LEECH_FONT"),
    ("LEECH_LOG_ID", "LEECH_LOG_CHAT"),
    ("LEECH_FILENAME_PREFIX", "LEECH_PREFIX"),
    ("LEECH_FILENAME_SUFFIX", "LEECH_SUFFIX"),
    ("LEECH_FILENAME_CAPTION", "LEECH_CAPTION"),
    ("LEECH_FILENAME_REMNAME", "NAME_SWAP"),
    ("MIRROR_FILENAME_PREFIX", "MIRROR_PREFIX"),
    ("MIRROR_FILENAME_SUFFIX", "MIRROR_SUFFIX"),
    ("MIRROR_FILENAME_REMNAME", "MIRROR_NAME_SWAP"),
    ("DISABLE_DRIVE_LINK", "SHOW_CLOUD_LINK"),
    ("SCREENSHOTS_MODE", "DISABLE_SCREENSHOTS"),
];

fn truthy(value: &Bson) -> bool {
    value.as_bool().unwrap_or_else(|| value.as_str().is_some_and(|text| text.eq_ignore_ascii_case("true")))
}

pub(crate) fn spaced(value: Bson) -> Bson {
    match value {
        Bson::String(text) => Bson::String(text.replace(r"\s", " ")),
        value => value,
    }
}

pub(crate) fn deprecations(source: &str, doc: &mut Document, report: &mut Report) {
    let set = |value: Option<&Bson>| value.is_some_and(|v| !matches!(v, Bson::Null) && v.as_str() != Some(""));
    if let Some(dump) = doc.remove("LEECH_DUMP_CHAT") {
        if set(Some(&dump)) && !set(doc.get("LEECH_LOG_CHAT")) {
            doc.insert("LEECH_LOG_CHAT", dump);
            report.converted(format!("{source}: LEECH_DUMP_CHAT → LEECH_LOG_CHAT"));
        } else {
            report.dropped("LEECH_DUMP_CHAT", "deprecated, and LEECH_LOG_CHAT was already set");
        }
    }
    for (old, new) in RENAMED {
        let Some(value) = doc.remove(*old).filter(|v| set(Some(v))) else { continue };
        let value = match (*old, value) {
            ("DISABLE_DRIVE_LINK" | "SCREENSHOTS_MODE", value) => Bson::Boolean(!truthy(&value)),
            ("LEECH_LOG_ID", Bson::String(ids)) => {
                Bson::String(ids.split_whitespace().next().unwrap_or_default().into())
            }
            ("LEECH_FILENAME_REMNAME" | "MIRROR_FILENAME_REMNAME", value) => spaced(value),
            (_, value) => value,
        };
        if set(doc.get(*new)) {
            report.dropped(old, &format!("{new} was already set"));
        } else {
            doc.insert(*new, value);
            report.converted(format!("{source}: {old} → {new}"));
        }
    }
}

fn web_password_note(report: &mut Report) {
    report.note(
        "WEB_ACCESS_PASSWORD: now the owner's web sign-in password, kept as its argon2id hash (§21.9); \
         WZML-X derived the qBittorrent and SABnzbd UI passwords from it"
            .into(),
    );
}

pub(crate) fn config_toml(mut deploy: Document, specs: &Specs, report: &mut Report) -> (String, Document) {
    deprecations("settings.deployConfig", &mut deploy, report);
    let mut table = toml::Table::new();
    let mut rest = Document::new();
    for (key, value) in deploy {
        if let Some(Fate::Dropped(why)) = fate(&key) {
            report.dropped(&key, why);
            continue;
        }
        let Some(spec) = specs.get(&key) else {
            rest.insert(key, value);
            continue;
        };
        if spec.sensitivity == Sensitivity::Locked {
            report.dropped(&key, "locked: set it in the environment or config.toml (§21.3)");
            continue;
        }
        match convert(spec, &value) {
            Ok(Some(converted)) => {
                if key == "WEB_ACCESS_PASSWORD" {
                    web_password_note(report);
                }
                table.insert(key, toml(&converted));
            }
            Ok(None) => {}
            Err(Misfit) => {
                report.note(format!("{key}: config.py's value doesn't fit RMLX's setting; kept in `legacy`"));
                rest.insert(key, value);
            }
        }
    }
    let text = format!("# Written from WZML-X's config (settings.deployConfig) by the import.\n{table}");
    (text, rest)
}

pub(crate) async fn overrides(ctx: &mut Ctx, mut runtime: Document) -> Result<Document, MigrateError> {
    deprecations("settings.config", &mut runtime, &mut ctx.report);
    let mut rest = Document::new();
    for (key, value) in runtime {
        match bot(&ctx.specs, &ctx.config, &key, &value) {
            Bot::Override(converted) => {
                if key == "WEB_ACCESS_PASSWORD" {
                    web_password_note(&mut ctx.report);
                }
                if let Some(spec) = ctx.specs.get(&key) {
                    ctx.report.converted(format!("{key} = {}", shown(spec, &converted)));
                }
                ctx.config.set(&key, Some(converted)).await?;
                ctx.report.count("settings");
            }
            Bot::Same => {}
            Bot::Locked => ctx.report.dropped(&key, "locked: set it in the environment or config.toml (§21.3)"),
            Bot::Dropped(why) => ctx.report.dropped(&key, why),
            Bot::Misfit => {
                ctx.report.note(format!("{key}: the runtime value doesn't fit RMLX's setting; kept in `legacy`"));
                rest.insert(key, value);
            }
            Bot::Keep => {
                rest.insert(key, value);
            }
        }
    }
    Ok(rest)
}

pub(crate) async fn daemons(
    ctx: &mut Ctx,
    aria2: Option<Document>,
    qbit: Option<Document>,
) -> Result<(), MigrateError> {
    for (source, key, doc) in
        [("settings.aria2c", "ARIA2C_OPTIONS", aria2), ("settings.qbittorrent", "QBIT_OPTIONS", qbit)]
    {
        let Some(doc) = doc.filter(|doc| !doc.is_empty()) else { continue };
        match bot(&ctx.specs, &ctx.config, key, &Bson::Document(doc.clone())) {
            Bot::Override(options) => {
                ctx.report.converted(format!("{source} → {key} ({} options)", doc.len()));
                ctx.config.set(key, Some(options)).await?;
                ctx.report.count("settings");
            }
            Bot::Same => {}
            _ => {
                let id = ctx.id.clone();
                ctx.keep(source, &id, doc).await?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use bson::doc;

    use super::deprecations;
    use crate::Report;

    #[test]
    fn gofile_and_buzzheavier_api_move_to_the_tokens() {
        let mut report = Report::new(String::new());
        let mut doc = doc! { "GOFILE_API": "abc", "BUZZHEAVIER_API": "bz", "GOFILE_TOKEN": "set" };
        deprecations("settings.config", &mut doc, &mut report);
        assert_eq!(doc.get_str("GOFILE_TOKEN"), Ok("set"));
        assert!(doc.get("GOFILE_API").is_none(), "already set, so dropped");
        assert_eq!(doc.get_str("BUZZHEAVIER_TOKEN"), Ok("bz"));
        assert!(doc.get("BUZZHEAVIER_API").is_none());

        let mut doc = doc! { "GOFILE_API": "abc" };
        deprecations("settings.config", &mut doc, &mut report);
        assert_eq!(doc.get_str("GOFILE_TOKEN"), Ok("abc"));
        assert!(doc.get("GOFILE_API").is_none());
    }

    #[test]
    fn the_old_branches_settings_take_their_new_names_and_meaning() {
        let mut doc = doc! {
            "DISABLE_DRIVE_LINK": true, "SCREENSHOTS_MODE": true, "LEECH_LOG_ID": "-1001 -1002", "TOKEN_TIMEOUT": "",
            "LEECH_FILENAME_REMNAME": r"a\sb:c", "MIRROR_FILENAME_PREFIX": "new", "MIRROR_PREFIX": "kept",
        };
        deprecations("settings.config", &mut doc, &mut Report::new(String::new()));
        let left = doc! {
            "MIRROR_PREFIX": "kept", "LEECH_LOG_CHAT": "-1001", "NAME_SWAP": "a b:c", "SHOW_CLOUD_LINK": false,
            "DISABLE_SCREENSHOTS": false,
        };
        assert_eq!(doc, left);
    }
}
