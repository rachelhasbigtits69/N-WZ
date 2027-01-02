//! Where a clone posts: the requester must be able to post in every chat they named, except the bot owner's own.
//! `check`: chats to ids and topics, or a refusal; `owned`: `LEECH_LOG_CHAT` and the bot's `LEECH_DUMP_CHATS`; `same`,
//! `peer`, `shown`: chat helpers.

use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{ChatRef, OptionValue, Settings, TaskError, TgTarget};
use vaegram::types::PeerRef;

use super::courier::Courier;
use rmlx_telegram::room::RoomKind;

pub(crate) async fn check(
    bot: &dyn Courier,
    chats: &[TgTarget],
    who: Option<i64>,
    owned: &[TgTarget],
) -> Result<Vec<ChatRef>, TaskError> {
    let mut found: Vec<ChatRef> = Vec::new();
    for target in chats {
        let Some((peer, thread)) = peer(target) else {
            return Err(TaskError::failed("tg_clone.no_dest", "an unresolved destination"));
        };
        let chat = shown(target);
        let room = bot
            .room(&peer)
            .await
            .map_err(|e| TaskError::with_args("ul_dump.not_found", &[("chat", chat.as_str())], e.to_string()))?;
        let posts = owned.iter().any(|own| same(own, target))
            || match who {
                None => false,
                Some(who) if room.kind == RoomKind::Private => room.id == who,
                Some(who) => bot.may_post(room, who).await.unwrap_or(false),
            };
        if !posts {
            return Err(TaskError::with_args("ul_dump.not_member", &[("chat", chat.as_str())], "not a member"));
        }
        let at = ChatRef { chat: room.id, thread };
        if !found.contains(&at) {
            found.push(at);
        }
    }
    if found.is_empty() {
        return Err(TaskError::failed("tg_clone.no_dest", "no destination"));
    }
    Ok(found)
}

pub(crate) fn owned(bot: &dyn Settings) -> Vec<TgTarget> {
    let log = match bot.get("LEECH_LOG_CHAT") {
        Some(OptionValue::Str(chat)) if !chat.trim().is_empty() => Some(TgTarget::parse(&chat)),
        _ => None,
    };
    let dumps = match bot.get("LEECH_DUMP_CHATS") {
        Some(OptionValue::Str(text)) => match py_literal::parse(&text) {
            Ok(PyValue::Dict(pairs)) => pairs
                .into_iter()
                .filter_map(|(_, value)| match value {
                    PyValue::Int(chat) => Some(TgTarget::Chat(ChatRef { chat, thread: None })),
                    PyValue::Str(chat) => Some(TgTarget::parse(&chat)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    log.into_iter().chain(dumps).collect()
}

fn same(a: &TgTarget, b: &TgTarget) -> bool {
    match (a, b) {
        (TgTarget::Chat(a), TgTarget::Chat(b)) => a.chat == b.chat,
        (TgTarget::Username { name: a, .. }, TgTarget::Username { name: b, .. }) => a.eq_ignore_ascii_case(b),
        _ => false,
    }
}

fn peer(target: &TgTarget) -> Option<(PeerRef, Option<i64>)> {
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
