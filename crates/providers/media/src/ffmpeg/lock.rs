//! One heavy ffmpeg job at a time across the bot. `lock`: waits for the `Slot`, pausing the download daemons while it
//! is held; screenshots, thumbnails and split don't take it.

use rmlx_tools::throttle;
use rmlx_types::{OptionValue, TaskCtx, TaskError};
use tokio::sync::{Mutex, MutexGuard};

static SLOT: Mutex<()> = Mutex::const_new(());

pub(crate) struct Slot {
    _slot: MutexGuard<'static, ()>,
    _held: throttle::Guard,
}

pub(crate) async fn lock(ctx: &TaskCtx) -> Result<Slot, TaskError> {
    let slot = ctx.cancel.run_until_cancelled(SLOT.lock()).await.ok_or(TaskError::Cancelled)?;
    let setting = match ctx.settings.get("THROTTLE_SERVICES") {
        Some(OptionValue::Str(text)) => Some(text),
        _ => None,
    };
    let held = throttle::hold(&["nzb", "jd"], throttle::throttled(setting.as_deref())).await;
    Ok(Slot { _slot: slot, _held: held })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use rmlx_testkit::Env;

    use super::lock;

    #[tokio::test]
    async fn two_jobs_run_one_after_the_other() {
        let env = Env::start().await.unwrap();
        let (ctx, running, most) = (env.ctx(), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let job = || async {
            let _slot = lock(&ctx).await.unwrap();
            most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(20)).await;
            running.fetch_sub(1, Ordering::SeqCst);
        };
        tokio::join!(job(), job());
        assert_eq!(most.load(Ordering::SeqCst), 1);
    }
}
