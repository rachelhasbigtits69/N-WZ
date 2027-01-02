//! Clones a Telegram message link. `task`: resolves destinations first, then checks the range limit; the core says
//! whether the source may be read; `error`: replies why a link gave no task.

use rmlx_engine::args::Args;
use rmlx_engine::args::task::Mapped;
use rmlx_engine::core::CoreError;
use rmlx_types::{ChatRef, Destination, OptionValue, Origin, Settings, Source, TaskSpec};

use super::{dests, filter};
use crate::commands::stream::args::{LinkChat, TgLink};
use crate::dispatch::handler::{Call, Ctx, HandlerError};
use crate::ui::render::Rendered;

pub(super) async fn task(
    ctx: &Ctx,
    call: &Call,
    args: &Args,
    mapped: Mapped,
    link: &str,
) -> Result<Option<TaskSpec>, HandlerError> {
    let Some(chats) = dests::chats(ctx, call, args).await? else { return Ok(None) };
    let user = ctx.config.user(call.actor.user).await.map_err(CoreError::from)?;
    let Some(link) = TgLink::parse(link) else {
        return error(ctx, call, call.tr.get("tg_clone.bad_link", &[])).await;
    };
    let count = link.count();
    let limit = match ctx.config.get("CLONE_TG_LIMIT") {
        Some(OptionValue::Int(limit)) => limit,
        _ => 10_000,
    };
    if limit != 0 && count > limit {
        let (count, limit) = (count.to_string(), limit.to_string());
        let text = call.tr.get("tg_clone.range_limit", &[("count", &count), ("limit", &limit)]);
        return error(ctx, call, text).await;
    }
    let last = (link.end > link.start).then_some(link.end);
    let source = match link.chat {
        LinkChat::Id(chat) => Source::TgMessage { chat: ChatRef { chat, thread: None }, message: link.start, last },
        LinkChat::Username(username) => Source::TgPublic { username, message: link.start, last },
    };
    Ok(Some(TaskSpec {
        owner: call.actor.user,
        origin: Origin::Telegram { chat: call.message.at.chat, message: call.message.at.id },
        source,
        engine: mapped.engine,
        opts: mapped.opts,
        dest: Destination::TgClone {
            chats,
            filter: filter::filter(args, &user),
            forward: args.flags.contains_key("-fwd"),
            pm: call.message.sender.as_ref().map(|sender| sender.id),
        },
    }))
}

async fn error(ctx: &Ctx, call: &Call, text: String) -> Result<Option<TaskSpec>, HandlerError> {
    ctx.reply(&call.message, &Rendered::from(text)).await?;
    Ok(None)
}
