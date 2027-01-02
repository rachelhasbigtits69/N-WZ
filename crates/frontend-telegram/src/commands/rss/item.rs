//! A new feed item: posted in `RSS_CHAT` and, with a command, started as the subscriber's task. `run`: handles item
//! events until stopped, one that Telegram makes wait not holding up the next; `item`: posts and runs one; `note`: an
//! item without a command; `name`: the subscriber's, whose tag is a link when there is no username;
//! `post`: sends to `RSS_CHAT`, again after a flood wait.

use std::sync::Arc;

use rmlx_engine::core::rss::{Target, target};
use rmlx_telegram::markup;
use rmlx_types::{ChatRef, Event, UserId};
use tokio::sync::broadcast::{Receiver, error::RecvError};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::client::transport::{Incoming, Message, MessageRef, TransportError, User};
use crate::dispatch::handler::Ctx;
use crate::dispatch::router::Router;
use crate::settings::suffix;
use crate::ui::card::facts;
use crate::ui::format::size;
use crate::ui::render::Rendered;

#[derive(Debug, Clone)]
struct Item {
    feed: String,
    user: UserId,
    command: Option<String>,
    tag: Option<String>,
    title: String,
    link: String,
    size: u64,
}

pub async fn run(ctx: &Arc<Ctx>, router: &Arc<Router>, mut events: Receiver<Arc<Event>>, stop: &CancellationToken) {
    let mut items = JoinSet::new();
    loop {
        let next = async {
            loop {
                tokio::select! {
                    event = events.recv() => return event,
                    Some(_) = items.join_next() => {}
                }
            }
        };
        let event = match stop.run_until_cancelled(next).await {
            Some(Ok(event)) => event,
            Some(Err(RecvError::Lagged(missed))) => {
                warn!(missed, "RSS items missed");
                continue;
            }
            Some(Err(RecvError::Closed)) | None => return,
        };
        if let Event::RssItem { feed, user, command, tag, title, link, size } = &*event {
            let it = Item {
                feed: feed.clone(),
                user: *user,
                command: command.clone(),
                tag: tag.clone(),
                title: title.clone(),
                link: link.clone(),
                size: *size,
            };
            let (ctx, router) = (Arc::clone(ctx), Arc::clone(router));
            items.spawn(async move { drop(item(&ctx, &router, &it).await) });
        }
    }
}

async fn item(ctx: &Arc<Ctx>, router: &Router, it: &Item) -> Option<JoinHandle<()>> {
    let chat = match target(&*ctx.config) {
        Some(Target::Id(chat)) => chat,
        Some(Target::Name(name)) => match ctx.transport.resolve_chat(&name).await {
            Ok(chat) => ChatRef { chat, thread: None },
            Err(error) => {
                warn!(%error, "RSS: RSS_CHAT wasn't resolved");
                return None;
            }
        },
        None => {
            warn!("RSS: RSS_CHAT is unset");
            return None;
        }
    };
    if it.command.as_deref().map(str::trim).filter(|c| !c.is_empty()).is_none() {
        note(ctx, it, chat).await;
        return None;
    }
    let command = it.command.as_deref().map(str::trim).unwrap_or_default().trim_start_matches('/');
    let (first, rest) = command.split_once(char::is_whitespace).unwrap_or((command, ""));
    let rest = rest.trim_start();
    let text = |word: &str| {
        let mut text = format!("/{word} {}", it.link);
        if !rest.is_empty() {
            text.push(' ');
            text.push_str(rest);
        }
        text
    };
    let posted = text(first);
    let suffix = suffix(ctx);
    let me = ctx.transport.me().await.ok().and_then(|me| me.username);
    let dispatch = match router.resolve(&posted, &suffix, me.as_deref()) {
        Some(_) => posted.clone(),
        None if !first.ends_with(&suffix) => {
            let suffixed = text(&format!("{first}{suffix}"));
            if router.resolve(&suffixed, &suffix, me.as_deref()).is_some() {
                suffixed
            } else {
                warn!(command, "RSS: unknown command");
                return None;
            }
        }
        None => {
            warn!(command, "RSS: unknown command");
            return None;
        }
    };
    let Some(id) = ctx.core.telegram_id(it.user).await.ok().flatten() else {
        warn!("RSS: the subscriber has no Telegram id");
        return None;
    };
    let user = User {
        id,
        name: it.tag.as_deref().map_or_else(|| id.to_string(), name),
        username: it.tag.as_deref().and_then(|tag| tag.strip_prefix('@')).map(str::to_owned),
        ..User::default()
    };
    let at = post(ctx, chat, &Rendered::from(posted.as_str())).await?;
    ctx.rss.put(at, it.feed.clone());
    let message = Message { sender: Some(user), ..Message::new(at, dispatch) };
    router.handle(ctx, Incoming::Message(message)).await
}

fn name(tag: &str) -> String {
    if tag.starts_with("<a href=") { markup::read::<Rendered>(tag).text() } else { tag.to_owned() }
}

async fn note(ctx: &Ctx, it: &Item, chat: ChatRef) {
    let tr = ctx.tr(it.user).await;
    let user = ctx.core.telegram_id(it.user).await.ok().flatten().unwrap_or_default();
    let about = if it.size > 0 { size(it.size) } else { tr.get("tg_rss.new_post", &[]) };
    let mut card = Rendered::title(it.feed.clone()).about(about).plain("\n").code(it.title.clone());
    card = card.plain("\n").code(it.link.clone());
    let tag = it.tag.as_deref().map(name).unwrap_or_default();
    let who = Rendered::from(facts([tag, user.to_string()]));
    post(ctx, chat, &card.fields([(tr.get("tg_rss.for_user", &[]), who)])).await;
}

async fn post(ctx: &Ctx, chat: ChatRef, text: &Rendered) -> Option<MessageRef> {
    loop {
        match ctx.transport.send_quiet(chat, text).await {
            Ok(at) => return Some(at),
            Err(TransportError::Flood(wait)) => {
                warn!(?wait, "RSS: Telegram asks to wait before the next post");
                tokio::time::sleep(wait).await;
            }
            Err(error) => {
                warn!(%error, "RSS: failed to send to RSS_CHAT");
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests;
