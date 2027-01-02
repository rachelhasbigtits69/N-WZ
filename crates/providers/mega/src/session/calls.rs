//! Shared MEGA session calls. `account`: email and password when both are set; `wait`, `wait_as`: cancellable
//! requests; `follow`: transfer progress, dropping cancels the transfer; `end`: logs out so no session stays on the
//! account, then closes.

use std::time::Duration;

use mega_rs::{Error, Progress, Transfer};
use rmlx_types::{OptionValue, Secret, TaskCtx, TaskError};

use super::{Session, failed};

pub(crate) fn account(get: impl Fn(&str) -> Option<OptionValue>) -> Option<(String, Secret)> {
    let text = |key| match get(key) {
        Some(OptionValue::Str(value)) if !value.is_empty() => Some(value),
        _ => None,
    };
    Some((text("MEGA_EMAIL")?, Secret::new(text("MEGA_PASSWORD")?)))
}

pub(crate) async fn wait<T>(ctx: &TaskCtx, request: impl Future<Output = Result<T, Error>>) -> Result<T, TaskError> {
    wait_as(ctx, "tg_mega.error", request).await
}

pub(crate) async fn wait_as<T>(
    ctx: &TaskCtx,
    key: &str,
    request: impl Future<Output = Result<T, Error>>,
) -> Result<T, TaskError> {
    ctx.cancel.run_until_cancelled(request).await.ok_or(TaskError::Cancelled)?.map_err(|e| failed(key, &e))
}

pub(crate) async fn follow(
    transfer: &mut Transfer<'_>,
    ctx: &TaskCtx,
    report: impl Fn(Progress),
) -> Result<u64, Error> {
    let mut watch = transfer.watch();
    let finished = transfer.finished();
    tokio::pin!(finished);
    loop {
        tokio::select! {
            out = &mut finished => return out,
            () = ctx.cancel.cancelled() => return Err(Error::Cancelled),
            Ok(()) = watch.changed() => report(*watch.borrow_and_update()),
        }
    }
}

pub(crate) async fn end(session: Session, logged_in: bool) {
    if logged_in && let Ok(api) = session.api() {
        let _ = tokio::time::timeout(Duration::from_secs(10), api.logout()).await;
    }
    session.close().await;
}
