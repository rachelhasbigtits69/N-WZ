//! `/gdclean`: a link, `-gc` category or picker, then a browser deleting one entry at a time, each after a confirm.
//! `Session`, `Picking`: server-side state per message, one press handled at a time; `run`: link or picker, then
//! browser; `categories`, `picked`: the category picker, which opens nothing unless Open is pressed; `clean`: browser
//! until Cancel, error or timeout; `list`: a folder's listing.

mod press;
mod view;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rmlx_engine::args::link::classify;
use rmlx_engine::args::{Kind, Value, parse_with};
use rmlx_engine::core::CoreError;
use rmlx_types::{Actor, ChatRef, Entry, EntryKind, RemoteRef, Source, UserId};
use tokio::sync::oneshot;
use tracing::warn;

use super::browser::Browser;
use crate::client::transport::MessageRef;
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::settings::text_setting;
use crate::ui::render::{self, Rendered, Tr};
use view::{failed, page, picker_page};

const LIFE: Duration = Duration::from_secs(240);
const PICK: Duration = Duration::from_secs(60);

const FLAGS: &[(&str, Kind)] = &[("link", Kind::Valued), ("-gc", Kind::Valued)];

enum End {
    Cancelled,
    Failed(String),
}

enum Pick {
    Started,
    Cancelled,
}

struct Session {
    user: UserId,
    busy: bool,
    browser: Browser,
    pending: Option<Entry>,
    end: Option<oneshot::Sender<End>>,
}

struct Picking {
    user: UserId,
    cats: Vec<(String, String)>,
    picked: usize,
    ready: bool,
    end: Option<oneshot::Sender<Pick>>,
}

type Key = (usize, i64, i64);

static SESSIONS: LazyLock<Mutex<HashMap<Key, Session>>> = LazyLock::new(Mutex::default);
static PICKERS: LazyLock<Mutex<HashMap<Key, Picking>>> = LazyLock::new(Mutex::default);

fn sessions() -> MutexGuard<'static, HashMap<Key, Session>> {
    SESSIONS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn pickers() -> MutexGuard<'static, HashMap<Key, Picking>> {
    PICKERS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key(ctx: &Ctx, at: MessageRef) -> Key {
    (std::ptr::from_ref(ctx).addr(), at.chat.chat, at.id)
}

pub fn gdclean(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { run(&ctx, call).await })
}

pub fn press(ctx: Arc<Ctx>, press: Press) -> Handled {
    press::press(ctx, press)
}

async fn run(ctx: &Ctx, call: Call) -> Result<(), HandlerError> {
    let args = parse_with(&call.args, FLAGS);
    let mut link = args.link.clone();
    if let Some(reply) = call.message.reply.as_deref() {
        let text =
            if reply.text.trim().is_empty() { reply.caption.as_deref().unwrap_or_default() } else { &reply.text };
        if let Some(word) = text.split_whitespace().next() {
            link = word.to_owned();
        }
    }
    if !link.is_empty() && !matches!(classify(&link), Some(Source::GDriveId(_))) {
        let rendered = super::how(ctx, &call, "tg_drive.clean");
        ctx.reply(&call.message, &rendered).await?;
        return Ok(());
    }
    let category = match args.flags.get("-gc") {
        Some(Value::Text(name)) if !name.is_empty() => Some(name.replace('_', " ")),
        _ => None,
    };
    let cats = categories(ctx, &call.actor).await?;
    let start = if let Some(name) = &category {
        let Some((_, id)) = cats.iter().find(|(found, _)| found == name) else {
            let rendered = Rendered::title(call.tr.get("tg_drive.clean.not_found", &[("name", name)]));
            ctx.reply(&call.message, &rendered).await?;
            return Ok(());
        };
        if id.is_empty() {
            let rendered = Rendered::title(call.tr.get("tg_drive.clean.no_id", &[("name", name)]));
            ctx.reply(&call.message, &rendered).await?;
            return Ok(());
        }
        id.clone()
    } else if !link.is_empty() {
        link
    } else {
        let Some(id) = picked(ctx, &call, &cats).await? else { return Ok(()) };
        id
    };
    clean(ctx, &call, &start).await
}

async fn categories(ctx: &Ctx, actor: &Actor) -> Result<Vec<(String, String)>, HandlerError> {
    let user = ctx.config.user(actor.user).await.map_err(CoreError::from)?;
    let mut cats = vec![("Default".to_owned(), text_setting(&user, "GDRIVE_ID").unwrap_or_default())];
    for category in ctx.core.categories(actor.user).await? {
        if category.name == "Root" {
            continue;
        }
        let found = (category.name, category.drive_id);
        match cats.iter_mut().find(|(name, _)| *name == found.0) {
            Some(old) => *old = found,
            None => cats.push(found),
        }
    }
    Ok(cats)
}

async fn picked(ctx: &Ctx, call: &Call, cats: &[(String, String)]) -> Result<Option<String>, HandlerError> {
    let ready = cats.first().is_some_and(|(_, id)| !id.is_empty());
    let at = ctx.reply(&call.message, &picker_page(&call.tr, cats, 0, ready)).await?;
    ctx.menus.open(
        at.chat.chat,
        at.id,
        Menu { area: "gdclean", owner: Some(call.actor.user), expires: ctx.clock.now() + PICK },
    );
    let (end, ended) = oneshot::channel();
    pickers()
        .insert(key(ctx, at), Picking { user: call.actor.user, cats: cats.to_vec(), picked: 0, ready, end: Some(end) });
    let how = tokio::time::timeout(PICK, ended).await;
    let kept = pickers().remove(&key(ctx, at));
    ctx.menus.close(at.chat.chat, at.id);
    if matches!(how, Ok(Ok(Pick::Cancelled))) {
        let rendered = Rendered::title(call.tr.get("tg_drive.clean.cancelled", &[]));
        ctx.transport.edit(at, &rendered).await?;
        return Ok(None);
    }
    let started = matches!(how, Ok(Ok(Pick::Started)));
    let chosen = kept.filter(|_| started).and_then(|last| last.cats.get(last.picked).cloned());
    if let Err(error) = ctx.transport.delete(at).await {
        warn!(%error, "the picker wasn't deleted");
    }
    match chosen {
        Some((_, id)) => Ok(Some(id)),
        None => {
            let rendered = Rendered::title(call.tr.get("tg_drive.clean.no_selection", &[]));
            ctx.reply(&call.message, &rendered).await?;
            Ok(None)
        }
    }
}

async fn clean(ctx: &Ctx, call: &Call, start: &str) -> Result<(), HandlerError> {
    let chat = Some(call.message.at.chat);
    let opened = ctx.clock.now();
    let mut browsing = Browser::new(start, LIFE, opened);
    let entries = match list(ctx, &call.tr, &call.actor, chat, start).await {
        Ok(entries) => entries,
        Err(error) => {
            ctx.reply(&call.message, &failed(&call.tr, error)).await?;
            return Ok(());
        }
    };
    browsing.listed(start, entries);
    let rendered = page(&call.tr, &browsing, &*ctx.config, ctx.clock.now());
    let at = ctx.reply(&call.message, &rendered).await?;
    ctx.menus.open(at.chat.chat, at.id, Menu { area: "gdclean", owner: Some(call.actor.user), expires: opened + LIFE });
    let (end, ended) = oneshot::channel();
    sessions().insert(
        key(ctx, at),
        Session { user: call.actor.user, busy: false, browser: browsing, pending: None, end: Some(end) },
    );
    let ended = tokio::time::timeout(LIFE, ended).await;
    sessions().remove(&key(ctx, at));
    ctx.menus.close(at.chat.chat, at.id);
    if let Err(error) = ctx.transport.delete(at).await {
        warn!(%error, "the browser wasn't deleted");
    }
    if let Ok(Ok(End::Failed(error))) = ended {
        ctx.reply(&call.message, &failed(&call.tr, error)).await?;
    }
    Ok(())
}

async fn list(ctx: &Ctx, tr: &Tr, actor: &Actor, chat: Option<ChatRef>, id: &str) -> Result<Vec<Entry>, String> {
    ctx.core
        .remote_browse(actor, chat, RemoteRef::Drive(id.to_owned()), EntryKind::Both)
        .await
        .map_err(|error| render::error(tr, &error).text())
}

#[cfg(test)]
mod tests;
