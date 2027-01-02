//! Mints `/stream` links, editing one status message. Only guarded source messages or the replied one reach the core.
//! `run`: the whole flow; `edit`, `failed`, `uncopied`: status updates; `blocked`: why parts can't merge;
//! `playlist_title`: names it; `poster_message`, `read`: the `-t` poster under the security rule; `dump_copy`: copies
//! into the log chat for stream bots.

use rmlx_engine::core::streams::{Mint, NewPlaylist};
use rmlx_store::Poster;
use rmlx_types::{ChatRef, MsgRef};
use tracing::warn;

use super::args::{self, Args, TgLink};
use super::parts::{self, Blocker};
use super::refused;
use super::reply::Reply;
use super::source::{self, Item, Refused};
use crate::client::transport::{MessageRef, TransportError};
use crate::dispatch::handler::{Call, Ctx, HandlerError};
use crate::settings::text_setting;
use crate::ui::render::{self, Rendered, Tr};

pub(super) async fn run(ctx: &Ctx, call: &Call, args: &Args) -> Result<(), HandlerError> {
    let status = ctx.reply(&call.message, &Rendered::title(call.tr.get("tg_stream.generating", &[]))).await?;
    let found = match source::resolve(ctx, call, args).await {
        Ok(found) => found,
        Err(Refused::BadLink) => {
            let why = call.tr.get("tg_stream.bad_link", &[]);
            return failed(ctx, status, &call.tr, "tg_stream.read_failed", why).await;
        }
        Err(Refused::NoAccess(error)) => {
            return failed(ctx, status, &call.tr, "tg_stream.read_failed", error).await;
        }
        Err(Refused::Private) => {
            return edit(ctx, status, refused(&call.tr, "tg_stream.private_refused", &[])).await;
        }
    };
    let asked = found.asked;
    let mut items = found.items;
    if items.is_empty() {
        return edit(ctx, status, refused(&call.tr, "tg_stream.no_media", &[])).await;
    }
    let merge = args.merge && items.len() > 1;
    let mut is_split = false;
    if merge {
        if let Some(blocker) = parts::blocker(&items, asked) {
            return edit(ctx, status, blocked(&call.tr, &blocker)).await;
        }
        let ordered = parts::order(std::mem::take(&mut items));
        (items, is_split) = (ordered.0, ordered.1);
    }
    let expires = if args.ttl > 0 {
        ctx.clock.now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs().saturating_add(args.ttl)
    } else {
        0
    };
    let poster = match args.poster.as_deref() {
        None => None,
        Some(text) if args::is_telegram_link(text) => poster_message(ctx, call, text).await,
        Some(text) => Some(Poster::Url(text.to_owned())),
    };
    let base = ctx.core.base_url().unwrap_or_default();
    let dl = ctx.core.stream_base().unwrap_or_else(|| base.clone());
    let reply = Reply { tr: &call.tr, sender: call.message.sender.as_ref(), base, dl, asked, ttl: args.ttl };
    if args.playlist || merge {
        let mut messages = Vec::with_capacity(items.len());
        for item in &items {
            match dump_copy(ctx, item.at).await {
                Ok(message) => messages.push(message),
                Err(error) => return uncopied(ctx, status, &call.tr, &error).await,
            }
        }
        let durations: Vec<u64> = items.iter().map(|item| item.duration).collect();
        let mut trims = vec![0; items.len()];
        if is_split {
            let names: Vec<&str> = items.iter().map(|item| item.name.as_str()).collect();
            if let Some(found) = parts::split_trims(&names) {
                trims = found;
            }
        }
        let title = playlist_title(args, &items, merge);
        let runtime = if merge { parts::timeline(&durations, &trims).1 } else { 0 };
        let total: u64 = items.iter().map(|item| item.size).sum();
        let new =
            NewPlaylist { name: title.clone(), items: messages, merged: merge, durations, trims, poster, expires };
        let count = items.len();
        match ctx.core.playlist_add(&call.actor, Some(call.message.at.chat), new).await {
            Ok((token, _)) => {
                let rendered = if merge {
                    reply.merged(&title, total, count, runtime, &token)
                } else {
                    reply.playlist(&title, total, count, &token)
                };
                edit(ctx, status, rendered).await?;
            }
            Err(error) => {
                warn!(%error, "the playlist wasn't made");
                return edit(ctx, status, render::error(&call.tr, &error)).await;
            }
        }
    } else {
        let mut minted: Vec<(String, Item)> = Vec::with_capacity(items.len());
        for item in items {
            let message = match dump_copy(ctx, item.at).await {
                Ok(message) => message,
                Err(error) => return uncopied(ctx, status, &call.tr, &error).await,
            };
            let mint = Mint { poster: poster.clone(), expires, playlist: None };
            match ctx.core.stream_mint(&call.actor, Some(call.message.at.chat), message, mint).await {
                Ok(token) => minted.push((token, item)),
                Err(error) => {
                    warn!(%error, "the stream link wasn't made");
                    return edit(ctx, status, render::error(&call.tr, &error)).await;
                }
            }
        }
        let rendered = match minted.as_slice() {
            [(token, item)] => reply.one(item, token),
            _ => reply.many(&minted),
        };
        edit(ctx, status, rendered).await?;
    }
    super::delete_links(ctx, &call.message).await;
    Ok(())
}

async fn edit(ctx: &Ctx, status: MessageRef, rendered: Rendered) -> Result<(), HandlerError> {
    ctx.transport.edit(status, &rendered).await?;
    Ok(())
}

async fn uncopied(ctx: &Ctx, status: MessageRef, tr: &Tr, error: &TransportError) -> Result<(), HandlerError> {
    failed(ctx, status, tr, "tg_stream.failed", render::untold(tr, error)).await
}

async fn failed(ctx: &Ctx, status: MessageRef, tr: &Tr, key: &str, why: String) -> Result<(), HandlerError> {
    edit(ctx, status, Rendered::title(tr.get(key, &[])).note(why)).await
}

fn blocked(tr: &Tr, blocker: &Blocker) -> Rendered {
    match blocker {
        Blocker::Incomplete { got, asked } => {
            refused(tr, "tg_stream.merge_incomplete", &[("got", &got.to_string()), ("asked", &asked.to_string())])
        }
        Blocker::Unplayable { name, mime } => {
            refused(tr, "tg_stream.merge_unplayable", &[("name", name), ("mime", mime)])
        }
        Blocker::NoDuration { name } => refused(tr, "tg_stream.merge_no_duration", &[("name", name)]),
        Blocker::Mixed => refused(tr, "tg_stream.merge_mixed", &[]),
    }
}

fn playlist_title(args: &Args, items: &[Item], merge: bool) -> String {
    if !args.name.is_empty() {
        return args.name.clone();
    }
    let first = items.first().map_or(String::new(), |item| item.name.clone());
    if merge {
        let title = parts::merge_title(&first);
        if title.is_empty() { "Merged Video".to_owned() } else { title }
    } else if first.is_empty() {
        "Playlist".to_owned()
    } else {
        first
    }
}

async fn poster_message(ctx: &Ctx, call: &Call, text: &str) -> Option<Poster> {
    async fn read(ctx: &Ctx, call: &Call, text: &str) -> Option<Poster> {
        let link = TgLink::parse(text)?;
        let first = source::named(ctx, call, &link).await.ok()?.first().cloned()?;
        Some(Poster::Message(dump_copy(ctx, first.at).await.ok()?))
    }
    let poster = read(ctx, call, text).await;
    if poster.is_none() {
        warn!("the -t poster couldn't be read; it was dropped");
    }
    poster
}

async fn dump_copy(ctx: &Ctx, from: MessageRef) -> Result<MsgRef, TransportError> {
    let dump = text_setting(&*ctx.config, "LEECH_LOG_CHAT")
        .and_then(|text| text.split('|').next().map(str::trim).and_then(|head| head.parse::<i64>().ok()));
    let message = MsgRef { chat: from.chat.chat, message: from.id };
    let Some(dump) = dump else { return Ok(message) };
    if from.chat.chat == dump {
        return Ok(message);
    }
    let at = ctx.transport.copy(from, ChatRef { chat: dump, thread: None }, false, true).await?;
    Ok(MsgRef { chat: dump, message: at.id })
}
