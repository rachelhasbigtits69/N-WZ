//! What a task may use of the owner's: the user session, the bot's own chats and cloud storage. `authority`: worked out
//! at submit and download; a `User` has the bot read only the task's own chat, `USER_SESSION_CHATS` and chats they
//! belong to, by their Telegram id; `check`, `remote`: a `User` reaches only their own `mrcc:` and `mtp:` storage;
//! `own_tokens`: with `USER_TOKENS`, bare paths become the user's own; `destination`: limits a `User`'s uploads to
//! places the owner set up.

use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{
    Authority, BotReads, Destination, OptionValue, Origin, RemoteRef, Role, Settings, Source, TaskSpec, TgReaders,
};

use crate::access::gates::Refusal;

#[must_use]
pub fn authority(spec: &TaskSpec, role: Role, telegram: Option<i64>, settings: &dyn Settings) -> Authority {
    if role >= Role::Sudo {
        return Authority::ALL;
    }
    let own_session = matches!(settings.get("USER_SESSION"), Some(OptionValue::Str(s)) if !s.is_empty());
    let here = matches!((&spec.source, &spec.origin), (Source::TgMessage { chat, .. }, Origin::Telegram { chat: from, .. })
        if chat.chat == from.chat);
    let bot_session = listed(&spec.source, settings);
    let bot = if here || bot_session { BotReads::Any } else { telegram.map_or(BotReads::Public, BotReads::Member) };
    let telegram = TgReaders { bot, bot_session, own_session };
    Authority { telegram, owner_cloud: false }
}

fn listed(source: &Source, settings: &dyn Settings) -> bool {
    let Some(OptionValue::List(chats)) = settings.get("USER_SESSION_CHATS") else { return false };
    let names = chats.iter().filter_map(|c| match c {
        OptionValue::Str(name) => Some(name.trim().trim_start_matches('@').to_lowercase()),
        _ => None,
    });
    match source {
        Source::TgMessage { chat, .. } => names.into_iter().any(|name| name == chat.chat.to_string()),
        Source::TgPublic { username, .. } => names.into_iter().any(|name| name == username.to_lowercase()),
        _ => false,
    }
}

fn refuse_drive() -> Refusal {
    Refusal::new("gate.owner_cloud", &[("prefix", "mtp:".to_owned())])
}

fn refuse_rclone() -> Refusal {
    Refusal::new("gate.owner_cloud", &[("prefix", "mrcc:".to_owned())])
}

pub fn check(spec: &TaskSpec, role: Role) -> Result<(), Refusal> {
    if role >= Role::Sudo {
        return Ok(());
    }
    match &spec.source {
        Source::RclonePath(path) if !path.starts_with("mrcc:") => Err(refuse_rclone()),
        Source::GDriveId(id) if !id.starts_with("mtp:") => Err(refuse_drive()),
        _ => Ok(()),
    }
}

pub fn remote(target: &mut RemoteRef, role: Role, settings: &dyn Settings) -> Result<(), Refusal> {
    if matches!(settings.get("USER_TOKENS"), Some(OptionValue::Bool(true))) {
        match target {
            RemoteRef::Drive(id) => own_drive(id),
            RemoteRef::Rclone(path) => own_rclone(path),
        }
    }
    if role >= Role::Sudo {
        return Ok(());
    }
    match target {
        RemoteRef::Drive(id) if !id.starts_with("mtp:") => Err(refuse_drive()),
        RemoteRef::Rclone(path) if !path.starts_with("mrcc:") => Err(refuse_rclone()),
        _ => Ok(()),
    }
}

fn own_drive(id: &mut String) {
    if !["mtp:", "tp:", "sa:"].iter().any(|p| id.starts_with(p)) {
        id.insert_str(0, "mtp:");
    }
}

fn own_rclone(path: &mut String) {
    if !path.starts_with("mrcc:") {
        path.insert_str(0, "mrcc:");
    }
}

pub fn own_tokens(spec: &mut TaskSpec, settings: &dyn Settings) {
    if !matches!(settings.get("USER_TOKENS"), Some(OptionValue::Bool(true))) {
        return;
    }
    match &mut spec.source {
        Source::RclonePath(path) => own_rclone(path),
        Source::GDriveId(id) => own_drive(id),
        _ => {}
    }
    match &mut spec.dest {
        Destination::Rclone { path: Some(path) } => own_rclone(path),
        Destination::GDrive { id: Some(id), .. } => own_drive(id),
        _ => {}
    }
}

pub fn destination(spec: &TaskSpec, role: Role, bot: &dyn Settings, drives: &[String]) -> Result<(), Refusal> {
    if role >= Role::Sudo {
        return Ok(());
    }
    let text = |key| match bot.get(key) {
        Some(OptionValue::Str(value)) => value.trim().to_owned(),
        _ => String::new(),
    };
    let paths = upload_paths(bot);
    let (place, allowed) = match &spec.dest {
        Destination::GDrive { id: Some(id), .. } if !id.starts_with("mtp:") => {
            let bare = |v: &str| ["tp:", "sa:"].iter().find_map(|p| v.strip_prefix(p)).unwrap_or(v).to_owned();
            let owned = std::iter::once(text("GDRIVE_ID")).chain(drives.iter().cloned()).chain(paths);
            (id, owned.into_iter().any(|owned| !owned.is_empty() && bare(&owned) == bare(id)))
        }
        Destination::Rclone { path: Some(path) } if !path.starts_with("mrcc:") => {
            let root = text("RCLONE_PATH");
            (path, under(path, &root) || paths.iter().any(|p| p.trim_matches('/') == path))
        }
        _ => return Ok(()),
    };
    if allowed { Ok(()) } else { Err(Refusal::new("gate.owner_destination", &[("destination", place.clone())])) }
}

fn upload_paths(bot: &dyn Settings) -> Vec<String> {
    let Some(OptionValue::Str(text)) = bot.get("UPLOAD_PATHS") else { return Vec::new() };
    let Ok(PyValue::Dict(pairs)) = py_literal::parse(&text) else { return Vec::new() };
    pairs.into_iter().filter_map(|(_, v)| v.as_str().map(|v| v.trim().to_owned())).collect()
}

fn under(path: &str, root: &str) -> bool {
    let root = root.trim_end_matches('/');
    !root.is_empty()
        && path.strip_prefix(root).is_some_and(|rest| {
            (rest.is_empty() || rest.starts_with('/') || root.ends_with(':'))
                && !rest.split('/').any(|part| part == "..")
        })
}

#[cfg(test)]
mod tests;
