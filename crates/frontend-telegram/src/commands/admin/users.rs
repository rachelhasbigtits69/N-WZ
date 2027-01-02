//! The authorize, sudo and blacklist commands, and `/users`. `target`: an id, the replied user or nobody; `usage`: a
//! command's page; `said`: a one-line answer about someone; `web`: `-web` gives or takes the website alone;
//! `authorize`, `unauthorize`, `add_sudo`, `rm_sudo`, `blacklist`, `rm_blacklist`, `users`: one handler per command;
//! `minutes`, `remaining`: parse and format blacklist durations; `list`: includes the config's owner, sudo and
//! blacklisted users.

use std::sync::Arc;
use std::time::UNIX_EPOCH;

use rmlx_engine::access::auth::AuthError;
use rmlx_engine::core::CoreError;
use rmlx_engine::core::users::{Blacklist, UserInfo, Users};
use rmlx_types::{ChatRef, OptionValue, Role, Settings, UserId};

use crate::client::transport::Message;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError};
use crate::settings::suffix;
use crate::ui::card::facts;
use crate::ui::render::{Rendered, Tr};

const WEB: &str = "-web";
const OPEN: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    User(i64),
    Chat(ChatRef),
}

fn target(id: Option<&str>, message: &Message, chats: bool) -> Option<Target> {
    if let Some(id) = id {
        if let Some((chat, thread)) = id.split_once('|') {
            let chat = ChatRef { chat: chat.parse().ok()?, thread: Some(thread.parse().ok()?) };
            return chats.then_some(Target::Chat(chat));
        }
        let id = id.parse().ok()?;
        return Some(if chats && id < 0 { Target::Chat(ChatRef { chat: id, thread: None }) } else { Target::User(id) });
    }
    if let Some(sender) = message.reply.as_ref().and_then(|r| r.sender.as_ref()) {
        return Some(Target::User(sender.id));
    }
    let here = message.at.chat;
    chats.then_some(if message.private { Target::User(here.chat) } else { Target::Chat(here) })
}

fn first(call: &Call) -> Option<&str> {
    call.args.split_whitespace().find(|word| *word != WEB)
}

fn usage(ctx: &Ctx, call: &Call, page: &str, more: &str) -> Rendered {
    let t = |key: &str| call.tr.get(&format!("tg_admin.usage.{page}.{key}"), &[]);
    let command = format!("/{}{} 123456789", call.name, suffix(ctx));
    let more = if more.is_empty() { String::new() } else { format!("\n{command} {more}") };
    Rendered::title(t("title")).note(t("note")).example(format!("{command}{more}"))
}

fn said(tr: &Tr, key: &str, who: String) -> Rendered {
    Rendered::title(tr.get(&format!("tg_admin.{key}"), &[])).about(Rendered::new().code(who))
}

fn place(chat: &ChatRef) -> String {
    chat.thread.map_or_else(|| chat.chat.to_string(), |thread| format!("{}|{thread}", chat.chat))
}

async fn known(ctx: &Ctx, call: &Call) -> Result<Users, HandlerError> {
    Ok(ctx.core.users(&call.actor, Some(call.message.at.chat)).await?)
}

fn role(known: &Users, user: UserId) -> Option<Role> {
    known.users.iter().find(|u| u.id == user).and_then(|u| u.role)
}

fn left(ctx: &Ctx, blacklist: Option<Blacklist>) -> Option<Option<u64>> {
    let now = ctx.clock.now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    match blacklist? {
        Blacklist::Forever => Some(None),
        Blacklist::Until(until) => (now < until).then(|| Some((until - now) / 60)),
    }
}

fn blacklisted(ctx: &Ctx, known: &Users, user: UserId) -> bool {
    left(ctx, known.users.iter().find(|u| u.id == user).and_then(|u| u.blacklist)).is_some()
}

async fn answer(ctx: &Ctx, call: &Call, rendered: Result<Rendered, HandlerError>) -> Result<(), HandlerError> {
    ctx.reply(&call.message, &rendered?).await?;
    Ok(())
}

pub fn authorize(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { answer(&ctx, &call, auth(&ctx, &call, true).await).await })
}

pub fn unauthorize(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { answer(&ctx, &call, auth(&ctx, &call, false).await).await })
}

pub fn add_sudo(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { answer(&ctx, &call, sudo(&ctx, &call, true).await).await })
}

pub fn rm_sudo(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { answer(&ctx, &call, sudo(&ctx, &call, false).await).await })
}

pub fn blacklist(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { answer(&ctx, &call, add_blacklist(&ctx, &call).await).await })
}

pub fn rm_blacklist(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { answer(&ctx, &call, remove_blacklist(&ctx, &call).await).await })
}

pub fn users(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { answer(&ctx, &call, list(&ctx, &call).await).await })
}

async fn auth(ctx: &Ctx, call: &Call, on: bool) -> Result<Rendered, HandlerError> {
    let Some(target) = target(first(call), &call.message, true) else {
        return Ok(usage(ctx, call, if on { "give" } else { "take" }, WEB));
    };
    let who = match target {
        Target::User(id) => id.to_string(),
        Target::Chat(chat) => place(&chat),
    };
    if call.args.split_whitespace().any(|word| word == WEB) {
        let key = web(ctx, call, target, on).await?;
        return Ok(said(&call.tr, key, who));
    }
    let (core, from) = (&ctx.core, Some(call.message.at.chat));
    let known = known(ctx, call).await?;
    let was = match target {
        Target::User(id) => {
            let user = core.identify(id).await?;
            let was = role(&known, user).is_some();
            match (was, on) {
                (false, true) => core.authorize_user(&call.actor, from, user).await?,
                (true, false) => core.unauthorize_user(&call.actor, from, user).await?,
                _ => {}
            }
            was
        }
        Target::Chat(chat) => {
            let was = known.chats.contains(&chat);
            match (was, on) {
                (false, true) => core.authorize_chat(&call.actor, from, chat).await?,
                (true, false) => core.unauthorize_chat(&call.actor, from, chat).await?,
                _ => {}
            }
            was
        }
    };
    let key = match (was, on) {
        (true, true) => "already_authorized",
        (false, true) => "authorized",
        (true, false) => "unauthorized",
        (false, false) => "already_unauthorized",
    };
    Ok(said(&call.tr, key, who))
}

async fn web(ctx: &Ctx, call: &Call, target: Target, on: bool) -> Result<&'static str, HandlerError> {
    let Target::User(id) = target else { return Ok("web_person") };
    let known = known(ctx, call).await?;
    let user = ctx.core.identify(id).await?;
    if role(&known, user) >= Some(Role::Sudo) {
        return Ok("web_sudo");
    }
    let was = known.users.iter().any(|u| u.id == user && u.web);
    if was != on {
        match ctx.core.set_web(&call.actor, Some(call.message.at.chat), user, on).await {
            Err(CoreError::Auth(AuthError::Protected)) => return Ok("web_sudo"),
            done => done?,
        }
    }
    Ok(match (was, on) {
        (true, true) => "web_already",
        (false, true) => "web_authorized",
        (true, false) => "web_removed",
        (false, false) => "web_none",
    })
}

async fn sudo(ctx: &Ctx, call: &Call, on: bool) -> Result<Rendered, HandlerError> {
    let Some(Target::User(id)) = target(first(call), &call.message, false) else {
        return Ok(usage(ctx, call, if on { "add_sudo" } else { "rm_sudo" }, ""));
    };
    let (core, from) = (&ctx.core, Some(call.message.at.chat));
    let user = core.identify(id).await?;
    let is = role(&known(ctx, call).await?, user) == Some(Role::Sudo);
    let key = match (is, on) {
        (true, true) => "already_sudo",
        (false, false) => "not_sudo",
        (false, true) => {
            core.add_sudo(&call.actor, from, user).await?;
            "promoted"
        }
        (true, false) => {
            core.remove_sudo(&call.actor, from, user).await?;
            "demoted"
        }
    };
    Ok(said(&call.tr, key, id.to_string()))
}

fn minutes(time: &str) -> Option<u64> {
    let time = time.trim().to_lowercase();
    [("d", 1440), ("h", 60), ("m", 1)]
        .into_iter()
        .find_map(|(unit, per)| time.strip_suffix(unit)?.parse::<u64>().ok()?.checked_mul(per))
}

fn remaining(minutes: u64) -> String {
    let (d, h, m) = (minutes / 1440, minutes % 1440 / 60, minutes % 60);
    match (d, h, m) {
        (0, 0, _) => format!("{m}m"),
        (0, _, 0) => format!("{h}h"),
        (0, ..) => format!("{h}h {m}m"),
        (_, 0, _) => format!("{d}d"),
        _ => format!("{d}d {h}h"),
    }
}

async fn add_blacklist(ctx: &Ctx, call: &Call) -> Result<Rendered, HandlerError> {
    let (mut id, mut time) = (None, None);
    let mut words = call.args.split_whitespace();
    while let Some(word) = words.next() {
        match word.strip_prefix("-t").or_else(|| word.strip_prefix("-T")) {
            Some("") => time = words.next(),
            Some(t) => time = Some(t),
            None if word.parse::<i64>().is_ok() => id = Some(word),
            None => {}
        }
    }
    let tr = &call.tr;
    let Some(Target::User(id)) = target(id, &call.message, false) else {
        return Ok(usage(ctx, call, "block", "-t 2h"));
    };
    let user = ctx.core.identify(id).await?;
    if blacklisted(ctx, &known(ctx, call).await?, user) {
        return Ok(said(tr, "bl.already", id.to_string()));
    }
    let minutes = match time {
        Some(time) => match minutes(time) {
            Some(m) => Some(m),
            None => {
                let bad = Rendered::title(tr.get("tg_admin.bl.bad_time", &[]));
                return Ok(bad.note(tr.get("tg_admin.bl.bad_time_use", &[])));
            }
        },
        None => None,
    };
    ctx.core.blacklist(&call.actor, Some(call.message.at.chat), user, minutes).await?;
    let period = minutes.map_or_else(
        || tr.get("tg_admin.bl.forever", &[]),
        |minutes| tr.get("tg_admin.bl.period", &[("time", &remaining(minutes))]),
    );
    Ok(said(tr, "bl.applied", id.to_string()).about(period))
}

async fn remove_blacklist(ctx: &Ctx, call: &Call) -> Result<Rendered, HandlerError> {
    let tr = &call.tr;
    let Some(Target::User(id)) = target(first(call), &call.message, false) else {
        return Ok(usage(ctx, call, "unblock", ""));
    };
    let user = ctx.core.identify(id).await?;
    if !blacklisted(ctx, &known(ctx, call).await?, user) {
        return Ok(said(tr, "bl.freed", id.to_string()));
    }
    ctx.core.unblacklist(&call.actor, Some(call.message.at.chat), user).await?;
    Ok(said(tr, "bl.removed", id.to_string()))
}

async fn list(ctx: &Ctx, call: &Call) -> Result<Rendered, HandlerError> {
    let (tr, known) = (&call.tr, known(ctx, call).await?);
    let name = |u: &UserInfo| {
        let other = || tr.get("tg_admin.users.no_telegram", &[("id", &u.id.0.to_string())]);
        u.telegram.map_or_else(other, |id| id.to_string())
    };
    let listed = |id: i64| known.users.iter().any(|u| u.telegram == Some(id));
    let ids = |key| match ctx.config.get(key) {
        Some(OptionValue::List(ids)) => ids,
        id => id.into_iter().collect(),
    };
    let (owner, sudo, blocked) = (ids("OWNER_ID"), ids("SUDO_USERS"), ids("BLACKLIST_USERS"));
    let web = |id: &str| known.users.iter().any(|u| u.web && u.role == Some(Role::User) && name(u) == id);
    let config = owner.iter().map(|id| (id, Some(Role::Owner), None));
    let config = config.chain(sudo.iter().map(|id| (id, Some(Role::Sudo), blocked.contains(id).then_some(None))));
    let only = blocked.iter().filter(|id| !owner.contains(id) && !sudo.contains(id));
    let config = config.chain(only.map(|id| (id, None, Some(None)))).filter_map(|(id, role, blacklist)| match id {
        OptionValue::Int(id) if !listed(*id) => Some((id.to_string(), role, blacklist)),
        _ => None,
    });
    let mut stored: Vec<_> =
        known.users.iter().filter(|u| u.role.is_some() || left(ctx, u.blacklist).is_some()).collect();
    stored.sort_by_key(|u| (u.telegram.is_none(), u.telegram, u.id));
    let stored = stored.into_iter().map(|u| (name(u), u.role, left(ctx, u.blacklist)));
    let entries: Vec<_> = config.chain(stored).collect();
    let title = Rendered::title(tr.get("tg_admin.users.title", &[]));
    let saved = entries.len() + known.chats.len();
    if saved == 0 {
        return Ok(title.note(tr.get("tg_admin.users.none", &[])));
    }
    let mut r = title.about(tr.get("tg_admin.users.saved", &[("count", &saved.to_string())]));
    let quote = |r: Rendered, lines: Vec<Rendered>| {
        let fold = lines.len() > OPEN;
        let join = |all: Rendered, line| if all.pieces().is_empty() { line } else { all.note(line) };
        r.blockquote(lines.into_iter().fold(Rendered::new(), join), fold)
    };
    let t = |key: &str| tr.get(&format!("tg_admin.users.{key}"), &[]);
    let people = entries.into_iter().map(|(name, role, blacklist)| {
        let role = role.map(|role| match role {
            Role::Owner => t("owner"),
            Role::Sudo => t("sudo"),
            Role::User => t("user"),
        });
        let web = web(&name).then(|| t("web"));
        let blocked = blacklist.map(|minutes| {
            let left = |minutes| tr.get("tg_admin.users.left", &[("time", &remaining(minutes))]);
            minutes.map_or_else(|| t("blocked"), left)
        });
        Rendered::new().code(name).plain(" ⟩ ").plain(facts([role, web, blocked].into_iter().flatten()))
    });
    let people: Vec<_> = people.collect();
    if !people.is_empty() {
        r = quote(r.plain("\n"), people);
    }
    if !known.chats.is_empty() {
        let chats = known.chats.iter().map(|chat| Rendered::new().code(place(chat))).collect();
        r = quote(r.plain("\n\n").bold(t("chats")).plain("\n"), chats);
    }
    let plain = r.text();
    Ok(if plain.len() > 4000 { Rendered::new().document("users_settings.txt", plain.into_bytes()) } else { r })
}

#[cfg(test)]
mod tests;
