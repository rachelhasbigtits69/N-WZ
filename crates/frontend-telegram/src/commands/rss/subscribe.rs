//! Subscribing to feeds. `sub`: the help page, the user's lines and the result; `subscribed`: one feed's part of the
//! card.

use rmlx_engine::core::rss::feed::Item;
use rmlx_engine::core::rss::line::{self, LineError};
use rmlx_engine::core::rss::ops::Subscribed;

use rmlx_store::RssFeed;

use crate::dispatch::handler::{Ctx, HandlerError, Press};
use crate::ui::card::facts;
use crate::ui::format::size;
use crate::ui::render::{Rendered, Tr};
use rmlx_telegram::markup::escape;

use super::{ask, back_row, menu, prompt, text};

pub(crate) async fn sub(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    let (tr, id, chat) = (&press.tr, press.callback.from.id, press.callback.message.chat);
    ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
    let help = prompt(tr, "sub").fields(text::options(tr)).row(back_row(tr, id));
    ctx.transport.edit(press.callback.message, &help).await?;
    let Some(message) = ask::ask(ctx, press).await? else { return Ok(()) };
    let tag = match message.sender.as_ref() {
        Some(from) if from.username.is_some() => format!("@{}", from.username.clone().unwrap_or_default()),
        Some(from) => {
            let name = escape(&from.name);
            format!("<a href=\"tg://user?id={}\">{name}</a>", from.id)
        }
        None => "None".into(),
    };
    let mut subs = Vec::new();
    for (index, line) in line::subscriptions(&message.text).into_iter().enumerate() {
        match line {
            Err(LineError::Format(line)) => {
                let wrong = Rendered::title(tr.get("tg_rss.wrong_format", &[])).plain("\n").code(line);
                ctx.reply(&message, &wrong).await?;
            }
            Err(LineError::Title(at)) => {
                let wrong = tr.get("tg_rss.no_title", &[("index", &at.to_string())]);
                ctx.reply(&message, &Rendered::title(wrong)).await?;
            }
            Err(LineError::TooBig) => {
                ctx.reply(&message, &Rendered::title(text::too_big(tr, index + 1))).await?;
            }
            Ok(sub) => subs.push(sub),
        }
    }
    let mut card = Rendered::new();
    let mut added = false;
    for result in ctx.core.rss_subscribe(&press.actor, Some(chat), Some(tag), subs).await? {
        match result {
            Subscribed::Taken(title) => {
                let taken = Rendered::title(tr.get("tg_rss.taken", &[])).plain("\n").code(title);
                ctx.reply(&message, &taken).await?;
            }
            Subscribed::Failed(error) => {
                ctx.reply(&message, &Rendered::title(tr.get("tg_rss.not_added", &[])).note(error)).await?;
            }
            Subscribed::Added { feed, name, latest } => {
                let gap = if added { "\n\n" } else { "" };
                card = card.plain(gap).plain(subscribed(tr, &feed, name, latest));
                added = true;
            }
        }
    }
    if added {
        ctx.reply(&message, &card).await?;
    }
    menu::update(ctx, press).await?;
    Ok(())
}

fn subscribed(tr: &Tr, feed: &RssFeed, name: String, latest: Option<Item>) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_rss.{key}"), &[]);
    let card = Rendered::title(t("subscribed")).about(feed.title.clone());
    let mut rows = vec![(t("site"), name.into())];
    let card = match latest {
        Some(item) => {
            let size = if item.size > 0 { size(item.size) } else { String::new() };
            rows.push((t("post_link"), Rendered::new().code(item.link)));
            card.note(facts([t("latest"), size])).plain("\n").code(item.title)
        }
        None => card.note(t("empty")),
    };
    rows.extend(text::rows(tr, feed));
    card.fields(rows)
}
