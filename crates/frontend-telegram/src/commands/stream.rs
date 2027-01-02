//! `/stream` and `/sl` entry point. `stream`: parses arguments, checks readiness, shows usage, then mints; `off`:
//! whether streaming is disabled; `clients`: whether stream or helper bots exist; `usage`: the card with
//! every way to use it; `refused`, `say`: why it can't and what to do; `delete_links`: removes the command and replied
//! message under `DELETE_LINKS`.

use std::sync::Arc;

use rmlx_engine::access::gates::switches;
use rmlx_types::{OptionValue, Settings};
use tracing::warn;

use crate::client::transport::Message;
use crate::commands::drive::how;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError};
use crate::settings::suffix;
use crate::ui::render::{Rendered, Tr};

pub(crate) mod args;
mod delete;
mod mint;
mod parts;
mod reply;
pub(crate) mod source;

use args::Args;

pub fn stream(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let parts: Vec<&str> = call.args.split_whitespace().collect();
        let args = Args::parse(&parts);
        if args.delete {
            if off(&ctx) {
                return say(&ctx, &call, "tg_stream.off").await;
            }
            return delete::run(&ctx, &call, &args).await;
        }
        if off(&ctx) {
            return say(&ctx, &call, "tg_stream.off").await;
        }
        if !clients(&ctx) {
            return say(&ctx, &call, "tg_stream.no_clients").await;
        }
        if ctx.core.base_url().is_none() {
            return say(&ctx, &call, "tg_stream.no_base").await;
        }
        if args.link.is_none() && call.message.reply.is_none() {
            ctx.reply(&call.message, &usage(&ctx, &call)).await?;
            delete_links(&ctx, &call.message).await;
            return Ok(());
        }
        mint::run(&ctx, &call, &args).await
    })
}

fn off(ctx: &Ctx) -> bool {
    switches::command("stream", &*ctx.config).is_err()
}

fn clients(ctx: &Ctx) -> bool {
    ["STREAM_TOKENS", "HELPER_TOKENS"]
        .into_iter()
        .any(|key| matches!(ctx.config.get(key), Some(OptionValue::List(list)) if !list.is_empty()))
}

fn usage(ctx: &Ctx, call: &Call) -> Rendered {
    let suffix = suffix(ctx);
    let args = [("command", format!("/stream{suffix}")), ("short", format!("/sl{suffix}"))];
    let args = args.each_ref().map(|(name, value)| (*name, value.as_str()));
    how(ctx, call, "tg_stream").fields(["range", "playlist", "merge", "cover", "ttl", "delete", "short"].map(|key| {
        let example = call.tr.get(&format!("tg_stream.usage_example.{key}"), &args);
        (call.tr.get(&format!("tg_stream.usage.{key}"), &[]), Rendered::new().code(example))
    }))
}

fn refused(tr: &Tr, key: &str, args: &[(&str, &str)]) -> Rendered {
    Rendered::title(tr.get(key, &[])).note(tr.get(&format!("{key}_note"), args))
}

async fn say(ctx: &Ctx, call: &Call, key: &str) -> Result<(), HandlerError> {
    ctx.reply(&call.message, &refused(&call.tr, key, &[])).await?;
    Ok(())
}

pub(crate) async fn delete_links(ctx: &Ctx, message: &Message) {
    if ctx.config.get("DELETE_LINKS") != Some(OptionValue::Bool(true)) {
        return;
    }
    let reply = message.reply.as_ref().map(|reply| reply.at);
    for at in std::iter::once(message.at).chain(reply) {
        if let Err(error) = ctx.transport.delete(at).await {
            warn!(%error, "DELETE_LINKS");
        }
    }
}

#[cfg(test)]
mod tests;
