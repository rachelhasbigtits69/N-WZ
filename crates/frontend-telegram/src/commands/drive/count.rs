//! `/count`: a Drive link or id's name, size, type and, for a folder, its contents. `count`, `run`: handle the count
//! request; `link`: from arguments or the reply; `result`: renders the count.

use std::sync::Arc;

use rmlx_engine::args::link::classify;
use rmlx_engine::core::CoreError;
use rmlx_types::{Count, RemoteRef, Source};

use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError};
use crate::ui::format::size;
use crate::ui::render::{Rendered, Tr};
use crate::ui::{banner, render};

pub fn count(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { run(&ctx, &call).await })
}

async fn run(ctx: &Ctx, call: &Call) -> Result<(), HandlerError> {
    let link = link(call).filter(|l| matches!(classify(l), Some(Source::GDriveId(_))));
    let Some(link) = link else {
        let rendered = super::how(ctx, call, "tg_drive.count");
        banner::send(ctx, call.message.at.chat, Some(call.message.at.id), &rendered).await?;
        return Ok(());
    };
    let counting = Rendered::title(call.tr.get("tg_drive.count.counting", &[])).plain("\n").code(link.clone());
    let counting = ctx.reply(&call.message, &counting).await?;
    match ctx.core.remote_count(&call.actor, Some(call.message.at.chat), RemoteRef::Drive(link)).await {
        Ok(count) => {
            ctx.transport.delete(counting).await?;
            let rendered = result(&call.tr, &count, Rendered::sender(&call.message));
            banner::send(ctx, call.message.at.chat, Some(call.message.at.id), &rendered).await?;
        }
        Err(error @ CoreError::Upload(_)) => {
            let title = call.tr.get("tg_drive.count.failed", &[]);
            let rendered = Rendered::title(title).note(render::error(&call.tr, &error));
            ctx.transport.edit(counting, &rendered).await?;
        }
        Err(error) => {
            ctx.transport.delete(counting).await?;
            return Err(error.into());
        }
    }
    Ok(())
}

pub(super) fn link(call: &Call) -> Option<String> {
    if let Some(link) = call.args.split_whitespace().next() {
        return Some(link.into());
    }
    let reply = call.message.reply.as_deref()?;
    let text = if reply.text.trim().is_empty() { reply.caption.as_deref().unwrap_or_default() } else { &reply.text };
    text.split_whitespace().next().map(Into::into)
}

fn result(tr: &Tr, count: &Count, tag: Rendered) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_drive.count.{key}"), &[]);
    let row = |key: &str, value: String| (t(key), Rendered::from(value));
    let (title, more) = match &count.mime {
        Some(mime) => ("file", vec![row("type", mime.clone())]),
        None => ("folder", vec![row("files", count.files.to_string()), row("sub_folders", count.folders.to_string())]),
    };
    let rows = [row("size", size(count.size))].into_iter().chain(more).chain([(t("by"), tag)]);
    Rendered::title(t(title)).plain("\n").code(count.name.clone()).fields(rows)
}
