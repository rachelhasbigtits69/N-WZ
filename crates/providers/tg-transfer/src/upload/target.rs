//! Where uploads go and the submit-time check: a requester may name only chats they can post in, except the owner's.
//! `resolve`: `-ud`, else `LEECH_LOG_CHAT` unless the task is from one of `EXCEP_CHATS`, else the task's chat, with the
//! client that may post; `preflight`: the check; `member`: posting right; `Settled`: whether the user session may post.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{ChatRef, Destination, OptionValue, Settings, TaskError, TgTarget, Transmission, UploadJob, excepted};
use vaegram::types::PeerRef;

use super::limits;
use super::send::{Sender, Via};
use rmlx_telegram::room::RoomKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) chat: ChatRef,
    pub(crate) mode: Transmission,
}

#[derive(Debug, Default)]
pub(crate) struct Settled(Mutex<HashMap<String, bool>>);

impl Settled {
    pub(crate) fn mode(&self, job: &UploadJob, bot: &dyn Settings, mode: Transmission) -> Transmission {
        let Some(dump) = dump(job, bot) else { return mode };
        let fits = self.0.lock().unwrap_or_else(PoisonError::into_inner).get(&shown(&dump)).copied();
        if fits == Some(false) { Transmission::Bot } else { mode }
    }
}

pub(crate) async fn resolve(sender: &dyn Sender, job: &UploadJob, bot: &dyn Settings) -> Result<Target, TaskError> {
    resolved(sender, job, bot).await.map(|(target, _)| target)
}

async fn resolved(sender: &dyn Sender, job: &UploadJob, bot: &dyn Settings) -> Result<(Target, bool), TaskError> {
    let mode = limits::mode(job, bot);
    let Some(dump) = dump(job, bot) else {
        let Some((chat, _)) = job.origin.telegram() else {
            return Err(TaskError::failed("ul_tg.no_chat", "no Telegram chat to upload to"));
        };
        return Ok((Target { chat, mode }, false));
    };
    let (peer, thread) = peer(&dump).ok_or_else(|| TaskError::failed("ul_tg.no_chat", "the upload chat is a name"))?;
    let user = match sender.session() {
        Some(_) if mode != Transmission::Bot => sender.room(Via::User, &peer).await.ok(),
        _ => None,
    };
    let fits = match user {
        Some(room) if room.kind != RoomKind::Private => {
            sender.rights(Via::User, room, None).await.is_ok_and(|rights| rights.manage)
        }
        _ => false,
    };
    let mode = if fits { mode } else { Transmission::Bot };
    let refuse = |key: &str| TaskError::with_args(key, &[("chat", &shown(&dump))], key);
    let (id, mode) = match (sender.room(Via::Bot, &peer).await.ok(), user) {
        (None, Some(user)) if mode != Transmission::Bot => (user.id, mode),
        (None, _) => return Err(refuse("ul_dump.not_found")),
        (Some(room), _) if room.kind == RoomKind::Private => {
            if mode == Transmission::Bot && sender.typing(room.id).await.is_err() {
                return Err(refuse("ul_dump.start_bot"));
            }
            (room.id, mode)
        }
        (Some(room), _) => match sender.rights(Via::Bot, room, None).await.is_ok_and(|rights| rights.manage) {
            true => (room.id, mode),
            false if mode == Transmission::Bot => return Err(refuse("ul_dump.no_rights")),
            false => (room.id, Transmission::User),
        },
    };
    Ok((Target { chat: ChatRef { chat: id, thread }, mode }, fits))
}

pub(crate) async fn preflight(
    sender: &dyn Sender,
    job: &UploadJob,
    bot: &dyn Settings,
    settled: &Settled,
) -> Result<(), TaskError> {
    let Destination::Telegram { chat, copy, pm } = &job.dest else { return Ok(()) };
    let owned = owned(bot);
    for named in [chat, copy].into_iter().flatten() {
        let own_pm = *named == TgTarget::Pm || matches!(named, TgTarget::Chat(c) if Some(c.chat) == *pm);
        if !own_pm && !owned.iter().any(|o| same(o, named)) {
            member(sender, named, *pm).await?;
        }
    }
    let (_, fits) = resolved(sender, job, bot).await?;
    if let Some(dump) = dump(job, bot) {
        settled.0.lock().unwrap_or_else(PoisonError::into_inner).insert(shown(&dump), fits);
    }
    Ok(())
}

pub(crate) async fn member(sender: &dyn Sender, named: &TgTarget, who: Option<i64>) -> Result<(), TaskError> {
    let refuse = || TaskError::with_args("ul_dump.not_member", &[("chat", &shown(named))], "not a member");
    let (Some(who), Some((peer, _))) = (who, peer(named)) else { return Err(refuse()) };
    let room = sender.room(Via::Bot, &peer).await.map_err(|_| refuse())?;
    let posts = match room.kind {
        RoomKind::Private => room.id == who,
        _ => sender.rights(Via::Bot, room, Some(who)).await.is_ok_and(|rights| rights.post),
    };
    if posts { Ok(()) } else { Err(refuse()) }
}

pub(crate) fn owned(bot: &dyn Settings) -> Vec<TgTarget> {
    log_chat(bot).into_iter().chain(dumps(bot)).collect()
}

pub(crate) fn same(a: &TgTarget, b: &TgTarget) -> bool {
    match (a, b) {
        (TgTarget::Chat(a), TgTarget::Chat(b)) => a.chat == b.chat,
        (TgTarget::Username { name: a, .. }, TgTarget::Username { name: b, .. }) => a.eq_ignore_ascii_case(b),
        _ => false,
    }
}

fn dump(job: &UploadJob, bot: &dyn Settings) -> Option<TgTarget> {
    match &job.dest {
        Destination::Telegram { chat: Some(chat), .. } => Some(chat.clone()),
        _ if job.origin.telegram().is_some_and(|(chat, _)| excepted(bot, chat.chat)) => None,
        _ => log_chat(bot),
    }
}

fn log_chat(bot: &dyn Settings) -> Option<TgTarget> {
    match bot.get("LEECH_LOG_CHAT") {
        Some(OptionValue::Str(chat)) if !chat.trim().is_empty() => Some(TgTarget::parse(&chat)),
        _ => None,
    }
}

pub(crate) fn dumps(settings: &dyn Settings) -> Vec<TgTarget> {
    let Some(OptionValue::Str(text)) = settings.get("LEECH_DUMP_CHATS") else { return Vec::new() };
    let Ok(PyValue::Dict(pairs)) = py_literal::parse(&text) else { return Vec::new() };
    let value = |v: PyValue| match v {
        PyValue::Int(n) => Some(TgTarget::Chat(ChatRef { chat: n, thread: None })),
        PyValue::Str(s) => Some(TgTarget::parse(&s)),
        _ => None,
    };
    pairs.into_iter().filter_map(|(_, v)| value(v)).collect()
}

pub(crate) fn peer(target: &TgTarget) -> Option<(PeerRef, Option<i64>)> {
    match target {
        TgTarget::Chat(chat) => Some((PeerRef::Id(chat.chat), chat.thread)),
        TgTarget::Username { name, thread } => Some((PeerRef::Username(name.as_str().into()), *thread)),
        TgTarget::Pm | TgTarget::Named(_) => None,
    }
}

fn shown(target: &TgTarget) -> String {
    match target {
        TgTarget::Chat(chat) => chat.chat.to_string(),
        TgTarget::Username { name, .. } => format!("@{name}"),
        TgTarget::Pm => "pm".into(),
        TgTarget::Named(name) => name.clone(),
    }
}

#[cfg(test)]
mod tests;
