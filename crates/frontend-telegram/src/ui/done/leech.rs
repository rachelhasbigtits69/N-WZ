//! A leech's completion message and its list of files. `store_links`, `media`: save and stream links per file;
//! `messages`: all messages in order, each file with its buttons, names kept as text; a group reads the `public` head when the files go to PM.

use rmlx_types::{MsgRef, OptionValue, Settings, Uploaded};
use tracing::warn;

use super::{Head, row};
use crate::dispatch::handler::Ctx;
use crate::settings::text_setting;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

const LIST_BYTES: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum To {
    Origin,
    Pm,
}

pub(super) struct Media {
    pub store: String,
    pub direct: Option<(String, String)>,
}

pub(super) async fn store_links(ctx: &Ctx, up: &Uploaded, super_chat: bool) -> Vec<Option<Media>> {
    let config = &*ctx.config;
    let on = config.get("MEDIA_STORE") == Some(OptionValue::Bool(true));
    if !on || !(super_chat || text_setting(config, "LEECH_LOG_CHAT").is_some()) {
        return Vec::new();
    }
    let Ok(Some(bot)) = ctx.transport.me().await.map(|me| me.username) else { return Vec::new() };
    let mut links = Vec::with_capacity(up.files.len());
    for file in &up.files {
        links.push(match file.chat.filter(|_| file.link.is_some()) {
            Some(chat) => media(ctx, &bot, MsgRef { chat: chat.chat, message: file.message }).await,
            None => None,
        });
    }
    links
}

async fn media(ctx: &Ctx, bot: &str, message: MsgRef) -> Option<Media> {
    let token = ctx.core.store_link(message).await;
    let token = token.inspect_err(|error| warn!(%error, "a Store Link wasn't made")).ok()?;
    let direct = ctx.core.stream_link(message).await;
    let direct = direct.inspect_err(|error| warn!(%error, "the stream link wasn't made")).ok().flatten();
    Some(Media { store: format!("https://t.me/{bot}?start=file_{token}"), direct })
}

pub(super) fn messages(
    tr: &Tr,
    (head, public, word): (&Head, &Head, &str),
    up: &Uploaded,
    bot_pm: bool,
    super_chat: bool,
    store: &[Option<Media>],
) -> Vec<(To, Rendered)> {
    let t = |key: &str| tr.get(&format!("tg_done.{key}"), &[]);
    let opening = |head: &Head| {
        let damaged = (up.corrupted > 0).then(|| row(tr, "corrupted", up.corrupted.to_string()));
        let count = (up.file_count > 0).then(|| row(tr, "count", up.file_count.to_string()));
        head.finished(tr, word, word, count.into_iter().chain(damaged).collect())
    };
    let msg = opening(head);
    let mut out = Vec::new();
    if bot_pm && super_chat {
        out.push((To::Origin, opening(public).remark(t("files_sent"))));
    }
    let sent: Vec<(&str, &str, Option<&Media>)> = up
        .files
        .iter()
        .enumerate()
        .filter_map(|(n, f)| Some((f.link.as_deref()?, f.name.as_str(), store.get(n).and_then(Option::as_ref))))
        .collect();
    if sent.is_empty() && out.is_empty() {
        out.push((To::Origin, msg));
        return out;
    }
    let to = if bot_pm { To::Pm } else { To::Origin };
    let top = msg.plain("\n\n").bold(t("list"));
    let base = top.text().len();
    let (mut chunk, mut bytes) = (Rendered::new(), base);
    let k = |key: &str| tr.get(&format!("tg_keys.{key}"), &[]);
    for (n, (link, name, media)) in sent.into_iter().enumerate() {
        let mut entry = Rendered::from(format!("{}. ", n + 1)).link(name, link);
        if let Some(media) = media {
            let share = format!("https://t.me/share/url?url={}", media.store);
            let direct = media.direct.iter().flat_map(|(stream, download)| {
                [("stream_link", stream, ButtonStyle::Success), ("download_link", download, ButtonStyle::Primary)]
            });
            let kept =
                [("store_link", &media.store, ButtonStyle::Default), ("share_link", &share, ButtonStyle::Default)];
            for (at, (key, url, style)) in direct.chain(kept).enumerate() {
                let gap = if at == 0 { "\n" } else { "\u{a0} " };
                entry = entry.plain(gap).tap(Button::url(k(key), url).styled(style));
            }
        }
        let length = entry.text().len() + 1;
        if bytes > base && bytes + length > LIST_BYTES {
            out.push((to, top.clone().plain("\n").blockquote(std::mem::take(&mut chunk), true)));
            bytes = base;
        }
        chunk = if bytes > base { chunk.plain("\n").plain(entry) } else { entry };
        bytes += length;
    }
    if bytes > base {
        out.push((to, top.plain("\n").blockquote(chunk, true)));
    }
    out
}
