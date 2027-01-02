//! `/stream <link> -d`. `run`: removes the link through the core and replies; `token_of`: extracts and validates the
//! token from a link.

use rmlx_engine::core::streams::Deleted;
use rmlx_types::Role;

use super::args::Args;
use super::{delete_links, reply};
use crate::commands::drive::how;
use crate::dispatch::handler::{Call, Ctx, HandlerError};
use crate::ui::render;

pub(super) async fn run(ctx: &Ctx, call: &Call, args: &Args) -> Result<(), HandlerError> {
    if !call.role.is_some_and(|role| role >= Role::Sudo) {
        super::say(ctx, call, "tg_stream.not_allowed").await?;
        delete_links(ctx, &call.message).await;
        return Ok(());
    }
    let Some(token) = args.urls.iter().map(String::as_str).chain(args.name.split_whitespace()).find_map(token_of)
    else {
        ctx.reply(&call.message, &how(ctx, call, "tg_stream.pass_link")).await?;
        delete_links(ctx, &call.message).await;
        return Ok(());
    };
    let sender = call.message.sender.as_ref();
    let deleted = match ctx.core.stream_delete(&call.actor, Some(call.message.at.chat), token).await {
        Ok(deleted) => deleted,
        Err(error) => {
            let rendered = render::error(&call.tr, &error);
            ctx.reply(&call.message, &rendered).await?;
            return Ok(());
        }
    };
    let rendered = match deleted {
        Deleted::Playlist { name, merged, links } => {
            let kind = if merged { "tg_stream.kind_merged" } else { "tg_stream.kind_playlist" };
            let title = if name.is_empty() { token } else { &name };
            reply::deleted(&call.tr, sender, title, kind, Some(links))
        }
        Deleted::Stream => reply::deleted(&call.tr, sender, token, "tg_stream.kind_stream", None),
        Deleted::Nothing => super::refused(&call.tr, "tg_stream.gone_none", &[]),
    };
    ctx.reply(&call.message, &rendered).await?;
    delete_links(ctx, &call.message).await;
    Ok(())
}

fn token_of(value: &str) -> Option<&str> {
    let part = value.split(['?', '#']).next()?;
    let part = part.trim_end_matches('/');
    let part = part.rsplit('/').next()?;
    if part.contains('.') || part.len() < 4 || part.len() > 32 {
        return None;
    }
    part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-').then_some(part)
}
