//! `/clone` flags, link and destinations for a server-side copy task. `clone`: the command; `spec`: builds the task,
//! or replies why not; `is_share_link`: recognises share sites; `own_link`: the replied message's link.

mod dests;
mod filter;
mod link;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use rmlx_engine::args::Args;
use rmlx_engine::args::link::classify;
use rmlx_engine::args::task::Mapped;
use rmlx_types::{Destination, Origin, Source, TaskSpec};

use crate::client::transport::Message;
use crate::commands::stream::args::is_telegram_link;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError};
use crate::ui::usage;

use super::destination::{self, picker::remote};
use super::mirror::{self, Multi};

pub fn clone(ctx: Arc<Ctx>, call: Call) -> Handled {
    mirror::item(ctx, call, mirror::cloning(), Multi::default())
}

pub(super) async fn spec(
    ctx: &Ctx,
    call: &Call,
    args: &Args,
    mapped: Mapped,
) -> Result<Option<TaskSpec>, HandlerError> {
    let message = &call.message;
    let mut link = args.link.clone();
    if link.is_empty()
        && let Some(reply) = message.reply.as_deref()
    {
        link = reply.text.split('\n').next().unwrap_or_default().trim().to_owned();
        if link.is_empty() {
            link = own_link(reply);
        }
    }
    if link.is_empty() {
        usage::send_usage(ctx, message, &call.tr, call.name).await?;
        return Ok(None);
    }
    if is_telegram_link(&link) {
        return link::task(ctx, call, args, mapped, &link).await;
    }
    let source = match link.as_str() {
        "gdl" | "rcl" => {
            let remote = if link == "gdl" { remote::Source::Drive } else { remote::Source::Rclone };
            let picked = remote::pick(ctx, call, remote, false).await?;
            let Some(picked) = picked else { return Ok(None) };
            if link == "gdl" { Source::GDriveId(picked) } else { Source::RclonePath(picked) }
        }
        _ => match classify(&link) {
            Some(source @ (Source::GDriveId(_) | Source::RclonePath(_) | Source::MegaLink(_))) => source,
            Some(Source::Url(url)) if is_share_link(url.expose()) => Source::Url(url),
            _ => {
                usage::send_usage(ctx, message, &call.tr, call.name).await?;
                return Ok(None);
            }
        },
    };
    let mut dest = mapped.dest;
    if matches!(source, Source::MegaLink(_)) && !matches!(dest, Destination::Mega) {
        dest = Destination::Mega;
    }
    let Some(dest) = destination::resolve(ctx, call, dest).await? else { return Ok(None) };
    Ok(Some(TaskSpec {
        owner: call.actor.user,
        origin: Origin::Telegram { chat: message.at.chat, message: message.at.id },
        source,
        engine: mapped.engine,
        opts: mapped.opts,
        dest,
    }))
}

fn is_share_link(link: &str) -> bool {
    let Some(rest) = link.strip_prefix("https://").or_else(|| link.strip_prefix("http://")) else { return false };
    let nonblank = |tail: &str| tail.chars().next().is_some_and(|c| !c.is_whitespace());
    let mut from = 0;
    while let Some(at) = rest[from..].find(".gdtot.") {
        let start = from + at;
        if start >= 1 && nonblank(&rest[start + 7..]) {
            return true;
        }
        from = start + 7;
    }
    ["filepress", "filebee", "appdrive", "gdflix"]
        .into_iter()
        .any(|site| rest.strip_prefix(site).is_some_and(|after| after.starts_with('.') && nonblank(&after[1..])))
}

fn own_link(reply: &Message) -> String {
    reply
        .at
        .chat
        .chat
        .to_string()
        .strip_prefix("-100")
        .filter(|id| !id.is_empty())
        .map(|id| format!("https://t.me/c/{id}/{}", reply.at.id))
        .unwrap_or_default()
}
