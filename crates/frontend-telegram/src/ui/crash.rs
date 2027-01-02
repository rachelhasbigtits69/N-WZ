//! Telemetry reports to the owner's PM: `run` listens, `send` delivers version, error, backtrace and log tail.

use std::sync::Arc;

use rmlx_engine::telemetry::{self, Report};
use rmlx_types::{ChatRef, OptionValue, Settings};
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::dispatch::handler::{Ctx, HandlerError};
use crate::ui::render::{Rendered, Tr};

const ERROR_CHARS: usize = 1000;
const BACKTRACE_CHARS: usize = 2800;

pub async fn run(ctx: &Arc<Ctx>, stop: &CancellationToken) {
    let Some(mut reports) = telemetry::reports() else { return };
    while let Some(Some(report)) = stop.run_until_cancelled(reports.recv()).await {
        if let Err(error) = Box::pin(send(ctx, &report)).await {
            warn!(%error, "the crash report wasn't sent");
        }
    }
}

async fn send(ctx: &Ctx, report: &Report) -> Result<(), HandlerError> {
    let Some(OptionValue::Int(owner)) = ctx.config.get("OWNER_ID") else { return Ok(()) };
    let owner = ChatRef { chat: owner, thread: None };
    let tr = Tr::new(Arc::clone(&ctx.i18n), &*ctx.config);
    let cut = |text: &str, chars| text.chars().take(chars).collect::<String>();
    let version = tr.get("tg_portal.crash.version", &[("version", rmlx_engine::VERSION)]);
    let text = Rendered::title(tr.get("tg_portal.crash.title", &[]))
        .about(format!("{version}, {}", std::env::consts::OS))
        .plain("\n\n")
        .code(cut(&report.error, ERROR_CHARS))
        .plain("\n")
        .pre(cut(&report.backtrace, BACKTRACE_CHARS), "");
    ctx.transport.send(owner, None, &text).await?;
    let tail = telemetry::tail().await;
    if !tail.is_empty() {
        ctx.transport.send(owner, None, &Rendered::new().document("crash-logs.txt", tail.into_bytes())).await?;
    }
    Ok(())
}
