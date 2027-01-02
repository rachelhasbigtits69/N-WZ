//! Applies, at every start, imported `legacy` keys that RMLX declares, and converts streams and playlists. `adopt`:
//! the entry point; `settings`, `user`: bot and user keys; `stream`, `playlist`: keep WZML-X's tokens without
//! overwriting newer records; `feeds`: a user's feeds, waiting until the owner is known.

use std::time::UNIX_EPOCH;

use bson::{Bson, Document};
use rmlx_engine::clock::{Clock, SystemClock};
use rmlx_engine::config::settings::Config;
use rmlx_store::{
    Collection, Identity, Legacy, Playlist, Record, RssFeed, Store, StoreError, Stream, StreamIndex, User,
};
use rmlx_types::SettingSpec;

use crate::map::rss;
use crate::map::settings::{Bot, bot, deprecations};
use crate::map::streams;
use crate::map::users::{Key, key, renamed};
use crate::map::{Specs, legacy_text, specs};
use crate::marker;
use crate::{MigrateError, Report};

pub(crate) mod session;

pub async fn adopt(
    config: &Config,
    store: &dyn Store,
    specs_list: &[SettingSpec],
) -> Result<Vec<String>, MigrateError> {
    let specs = specs(specs_list);
    let now = SystemClock.now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs());
    let mut applied = Vec::new();
    let records = store.list(Collection::Legacy).await?.into_iter().filter(|(key, _)| key != marker::KEY);
    let records: Vec<Legacy> =
        records.map(|(_, doc)| serde_json::from_value(doc)).collect::<Result<_, _>>().map_err(StoreError::from)?;
    for legacy in records {
        let mut keys = parse(&legacy.keys)?;
        let before = keys.len();
        match legacy.source.as_str() {
            "settings.config" => settings(config, &specs, &legacy, &mut keys, &mut applied).await?,
            "settings.deployConfig" => keys = keys.into_iter().filter(|(name, _)| !specs.contains_key(name)).collect(),
            "users" => user(store, &specs, &legacy, &mut keys, &mut applied).await?,
            "streams" => stream(store, now, &legacy, &mut keys, &mut applied).await?,
            "playlists" => playlist(store, now, &legacy, &mut keys, &mut applied).await?,
            "rss" => feeds(store, &legacy, &mut keys, &mut applied).await?,
            _ => {}
        }
        if keys.len() == before {
            continue;
        }
        if keys.is_empty() {
            store.remove::<Legacy>(legacy.key()).await?;
        } else {
            store.save(&Legacy { keys: legacy_text(keys), ..legacy }).await?;
        }
    }
    Ok(applied)
}

async fn settings(
    config: &Config,
    specs: &Specs,
    legacy: &Legacy,
    keys: &mut Document,
    applied: &mut Vec<String>,
) -> Result<(), MigrateError> {
    deprecations(&legacy.source, keys, &mut Report::new(String::new()));
    for (name, value) in keys.clone() {
        match bot(specs, config, &name, &value) {
            Bot::Keep | Bot::Misfit => continue,
            Bot::Override(value) => config.set(&name, Some(value)).await?,
            Bot::Same | Bot::Locked | Bot::Dropped(_) => {}
        }
        keys.remove(&name);
        applied.push(format!("{}: {name}", legacy.key()));
    }
    Ok(())
}

async fn user(
    store: &dyn Store,
    specs: &Specs,
    legacy: &Legacy,
    keys: &mut Document,
    applied: &mut Vec<String>,
) -> Result<(), MigrateError> {
    let before = keys.len();
    let Some(identity) = store.load::<Identity>(format!("telegram:{}", legacy.id)).await? else { return Ok(()) };
    let Some(mut user) = store.load::<User>(identity.user.0).await? else { return Ok(()) };
    for (name, value) in keys.clone() {
        match key(specs, &name, &value) {
            Key::Keep => continue,
            Key::Set(value) => {
                if renamed(&name) == name {
                    user.settings.insert(name.clone(), value);
                } else {
                    user.settings.entry(renamed(&name).to_owned()).or_insert(value);
                }
            }
            Key::Dropped(_) => {}
        }
        keys.remove(&name);
        applied.push(format!("{}: {name}", legacy.key()));
    }
    if keys.len() != before {
        store.save(&user).await?;
    }
    Ok(())
}

async fn stream(
    store: &dyn Store,
    now: u64,
    legacy: &Legacy,
    keys: &mut Document,
    applied: &mut Vec<String>,
) -> Result<(), MigrateError> {
    match (streams::expired(keys, now), streams::stream(&legacy.id, keys)) {
        (true, _) => {
            applied.push(format!("{}: expired, dropped", legacy.key()));
            keys.clear();
        }
        (false, Some(stream)) => {
            if store.load::<Stream>(&stream.token).await?.is_none() {
                store.save(&stream).await?;
                let plain = stream.poster.is_none() && stream.expires == 0 && stream.playlist.is_none();
                let index = StreamIndex::key_of(stream.message);
                if plain && store.load::<StreamIndex>(&index).await?.is_none() {
                    store.save(&StreamIndex { message: stream.message, token: stream.token }).await?;
                }
            }
            applied.push(format!("{}: converted", legacy.key()));
            keys.clear();
        }
        (false, None) => {}
    }
    Ok(())
}

async fn playlist(
    store: &dyn Store,
    now: u64,
    legacy: &Legacy,
    keys: &mut Document,
    applied: &mut Vec<String>,
) -> Result<(), MigrateError> {
    match (streams::expired(keys, now), streams::playlist(&legacy.id, keys)) {
        (true, _) => {
            applied.push(format!("{}: expired, dropped", legacy.key()));
            keys.clear();
        }
        (false, Some(playlist)) => {
            if store.load::<Playlist>(&playlist.token).await?.is_none() {
                store.save(&playlist).await?;
            }
            applied.push(format!("{}: converted", legacy.key()));
            keys.clear();
        }
        (false, None) => {}
    }
    Ok(())
}

async fn feeds(
    store: &dyn Store,
    legacy: &Legacy,
    keys: &mut Document,
    applied: &mut Vec<String>,
) -> Result<(), MigrateError> {
    let Some(identity) = store.load::<Identity>(format!("telegram:{}", legacy.id)).await? else { return Ok(()) };
    for (title, value) in keys.clone() {
        let Some(doc) = value.as_document() else { continue };
        let Some(feed) = rss::feed(identity.user, &title, doc) else { continue };
        if store.load::<RssFeed>(&feed.key()).await?.is_none() {
            store.save(&feed).await?;
        }
        keys.remove(&title);
        applied.push(format!("{}: {title}", legacy.key()));
    }
    Ok(())
}

fn parse(text: &str) -> Result<Document, MigrateError> {
    let bad = |e: &dyn std::fmt::Display| MigrateError::Source(format!("a `legacy` record: {e}"));
    let json: serde_json::Value = serde_json::from_str(text).map_err(|e| bad(&e))?;
    match Bson::try_from(json).map_err(|e| bad(&e))? {
        Bson::Document(doc) => Ok(doc),
        _ => Err(bad(&"not a document")),
    }
}
