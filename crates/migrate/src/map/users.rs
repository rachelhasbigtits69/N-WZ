//! Imports people and PM users. `import`, `pm_users`: the records; `key`: what one user key becomes, shared with
//! `adopt`; `renamed`, `deprecations`: renamed keys; `blacklist`, `verified`: ban and token state.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use bson::{Bson, Document, doc};
use rmlx_store::{Blacklist, PmUser, User, Verified};
use rmlx_types::{OptionValue, Scope, Sensitivity};

use super::settings::spaced;
use super::value::{Misfit, convert};
use super::{Ctx, Specs, files};
use crate::keys::{Fate, fate};
use crate::{MigrateError, Report};

#[derive(Debug, PartialEq)]
pub(crate) enum Key {
    Set(OptionValue),
    Dropped(&'static str),
    Keep,
}

pub(crate) fn key(specs: &Specs, key: &str, value: &Bson) -> Key {
    if key == "USER_SESSION" {
        return crate::adopt::session::record(value).map_or(Key::Keep, Key::Set);
    }
    let value = &if key.ends_with("remname") { spaced(value.clone()) } else { value.clone() };
    match specs.get(renamed(key)) {
        Some(spec) if spec.scope == Scope::User && spec.sensitivity != Sensitivity::Locked => {
            match convert(spec, value) {
                Ok(Some(value)) => Key::Set(value),
                Ok(None) => Key::Dropped("empty"),
                Err(Misfit) => Key::Keep,
            }
        }
        _ => match fate(key) {
            Some(Fate::Dropped(why)) => Key::Dropped(why),
            _ => Key::Keep,
        },
    }
}

pub(crate) fn renamed(key: &str) -> &str {
    match key {
        "drive_cat_mode" => "DRIVE_CAT_MODE",
        "maxtask" => "USER_MAX_TASKS",
        "bmax_tasks" => "BOT_MAX_TASKS",
        "lprefix" => "LEECH_PREFIX",
        "lsuffix" => "LEECH_SUFFIX",
        "lremname" => "NAME_SWAP",
        "lcaption" => "LEECH_CAPTION",
        "mprefix" => "MIRROR_PREFIX",
        "msuffix" => "MIRROR_SUFFIX",
        "mremname" => "MIRROR_NAME_SWAP",
        "split_size" => "LEECH_SPLIT_SIZE",
        "equal_splits" => "EQUAL_SPLITS",
        "media_group" => "MEDIA_GROUP",
        "as_doc" => "AS_DOCUMENT",
        "bot_pm" => "BOT_PM",
        "mediainfo" => "SHOW_MEDIAINFO",
        "save_mode" => "SAVE_MODE",
        "td_mode" => "DRIVE_CAT_MODE",
        "user_tds" => "DRIVE_CAT",
        _ => key,
    }
}

fn deprecations(doc: &mut Document, report: &mut Report) {
    let plain = |value: &Bson| {
        let text = match value {
            Bson::String(text) => text.trim().to_owned(),
            Bson::Int32(n) => n.to_string(),
            Bson::Int64(n) => n.to_string(),
            _ => String::new(),
        };
        ["b:", "u:", "h:"].iter().find_map(|tag| text.strip_prefix(tag)).map_or(text.clone(), |t| t.trim().to_owned())
    };
    let usable = |value: &Bson| Some(plain(value)).filter(|p| !p.is_empty() && p.to_lowercase() != "pm");
    let mut chats = doc.get_document("LEECH_DUMP_CHATS").ok().filter(|c| !c.is_empty()).cloned();
    for key in ["LEECH_DUMP_CHAT", "ldump", "METADATA_CMDS"] {
        let Some(value) = doc.remove(key) else { continue };
        if key == "METADATA_CMDS" {
            report.dropped(key, "deprecated; WZML-X deletes it too (deprecations.py:15)");
            continue;
        }
        report.converted(format!("a user's {key} → LEECH_DUMP_CHATS"));
        if chats.is_some() {
            continue;
        }
        chats = match &value {
            Bson::Document(named) => {
                Some(named.iter().filter_map(|(name, one)| Some((name.clone(), Bson::String(usable(one)?)))).collect())
            }
            one => usable(one).map(|chat| doc! { "Default": chat }),
        };
    }
    if let Some(chats) = chats.filter(|c| !c.is_empty()) {
        doc.insert("LEECH_DUMP_CHATS", chats);
    }
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn number(value: Option<&Bson>) -> Option<f64> {
    #[expect(clippy::cast_precision_loss, reason = "Unix times")]
    match value? {
        Bson::Double(f) => Some(*f),
        Bson::Int32(n) => Some(f64::from(*n)),
        Bson::Int64(n) => Some(*n as f64),
        _ => None,
    }
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "Unix times")]
fn seconds(time: f64) -> u64 {
    time.max(0.0) as u64
}

fn blacklist(value: Option<Bson>) -> Option<Blacklist> {
    match value? {
        Bson::Boolean(true) => Some(Blacklist::Forever),
        other => number(Some(&other)).filter(|&until| until > now()).map(|until| Blacklist::Until(seconds(until))),
    }
}

fn verified(token: Option<Bson>, time: Option<Bson>, wz: &Document) -> Option<Verified> {
    let login = wz.get_str("LOGIN_PASS").unwrap_or_default();
    if !login.is_empty()
        && token.as_ref().and_then(Bson::as_str).is_some_and(|t| t.to_lowercase() == login.to_lowercase())
    {
        return Some(Verified::Login);
    }
    let timeout = number(wz.get("VERIFY_TIMEOUT")).unwrap_or_default();
    number(time.as_ref()).map(|time| Verified::Until(seconds(time + timeout)))
}

pub(crate) async fn import(ctx: &mut Ctx, telegram: i64, mut doc: Document) -> Result<(), MigrateError> {
    let id = ctx.auth.identify(telegram).await?;
    ctx.report.count("users");
    deprecations(&mut doc, &mut ctx.report);
    let flag = |doc: &mut Document, key| doc.remove(key).is_some_and(|v| v.as_bool() == Some(true));
    let (sudo, authorized) = (flag(&mut doc, "SUDO"), flag(&mut doc, "AUTH"));
    let blacklist = blacklist(doc.remove("BLACKLIST"));
    let verified = verified(doc.remove("VERIFY_TOKEN"), doc.remove("VERIFY_TIME"), &ctx.wz);
    for (key, name) in files::user(id) {
        if let Some(bytes) = doc.remove(key).as_ref().and_then(files::bytes).filter(|b| !b.is_empty()) {
            ctx.store.put_file(&name, &bytes).await?;
            ctx.report.count("stored files");
        }
    }
    let mut settings = BTreeMap::new();
    let mut rest = Document::new();
    for (name, value) in doc {
        match key(&ctx.specs, &name, &value) {
            Key::Set(value) => {
                if renamed(&name) == name {
                    settings.insert(name, value);
                } else {
                    settings.entry(renamed(&name).to_owned()).or_insert(value);
                }
            }
            Key::Dropped(why) => ctx.report.dropped(&name, why),
            Key::Keep => {
                rest.insert(name, value);
            }
        }
    }
    let user = User { id, authorized, sudo, web: false, blacklist, settings, session: None, verified };
    ctx.store.save(&user).await?;
    ctx.keep("users", &telegram.to_string(), rest).await
}

pub(crate) async fn pm_users(ctx: &mut Ctx, docs: &[Document]) -> Result<(), MigrateError> {
    for doc in docs {
        let Some(telegram) = super::int(doc.get("_id")) else { continue };
        let user = ctx.auth.identify(telegram).await?;
        ctx.store.save(&PmUser { user }).await?;
        ctx.report.count("pm_users");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use bson::{Bson, bson, doc};
    use rmlx_types::{OptionValue, settings};

    use super::{Key, key, renamed};
    use crate::map::specs;

    #[test]
    fn wzmlx_per_user_task_limits_become_the_users_own() {
        let specs = specs(&settings());
        let maxtask = (renamed("maxtask"), key(&specs, "maxtask", &Bson::Int32(1)));
        assert_eq!(maxtask, ("USER_MAX_TASKS", Key::Set(OptionValue::Int(1))));
        let bmax = (renamed("bmax_tasks"), key(&specs, "bmax_tasks", &Bson::String("5".into())));
        assert_eq!(bmax, ("BOT_MAX_TASKS", Key::Set(OptionValue::Int(5))));
    }

    #[test]
    fn wzmlx_dicts_and_lists_become_the_text_rmlx_reads() {
        let specs = specs(&settings());
        let text = |name: &str, value: Bson| match key(&specs, name, &value) {
            Key::Set(OptionValue::Str(text)) => text,
            other => panic!("{name}: {other:?}"),
        };
        let cats = doc! { "Movies": { "drive_id": "1abc", "index_link": "https://i.example/m" }, "Misc": { "drive_id": "2def", "index_link": "" } };
        assert_eq!(
            text("DRIVE_CAT", cats.into()),
            "Movies|1abc|https://i.example/m
Misc|2def|"
        );
        assert_eq!(text("VIDEO_METADATA", doc! { "title": "a|b", "author": "me" }.into()), r"title=a\|b|author=me");
        assert_eq!(text("EXCLUDED_EXTENSIONS", bson!(["aria2", "jpg", "nfo"])), "jpg nfo");
        assert_eq!(text("lremname", r"a\sb:c".into()), "a b:c");
        assert_eq!(renamed("drive_cat_mode"), "DRIVE_CAT_MODE");
        assert_eq!(key(&specs, "drive_cat_mode", &Bson::Boolean(true)), Key::Set(OptionValue::Bool(true)));
    }
}
