//! Retrying Telegram calls through flood and slow-mode waits. `retry`: waits and repeats the call, honouring cancel
//! and a maximum wait; `FloodError`: cancelled or failed.

use std::time::Duration;

use thiserror::Error;
use tokio_util::sync::CancellationToken;
use tracing::warn;

#[derive(Debug, Error)]
pub enum FloodError {
    #[error(transparent)]
    Telegram(#[from] vaegram::Error),
    #[error("cancelled while waiting out a flood limit")]
    Cancelled,
}

pub async fn retry<T, F, Fut>(
    cancel: &CancellationToken,
    max_wait: Option<Duration>,
    mut call: F,
) -> Result<T, FloodError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, vaegram::Error>>,
{
    loop {
        let error = match call().await {
            Ok(done) => return Ok(done),
            Err(error) => error,
        };
        let Some(wait) = error.flood_wait().filter(|wait| max_wait.is_none_or(|max| *wait <= max)) else {
            return Err(error.into());
        };
        warn!(?wait, "flood wait; retrying");
        if cancel.run_until_cancelled(tokio::time::sleep(wait + Duration::from_secs(1))).await.is_none() {
            return Err(FloodError::Cancelled);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use tokio_util::sync::CancellationToken;
    use vaegram::RpcError;

    use super::{FloodError, retry};

    fn flood(seconds: u32) -> vaegram::Error {
        RpcError::new(420, "FLOOD_WAIT", Some(seconds)).into()
    }

    #[tokio::test(start_paused = true)]
    async fn a_flood_wait_retries_once_and_a_cancel_during_it_stops() {
        let calls = AtomicU32::new(0);
        let cancel = CancellationToken::new();
        let once = retry(&cancel, None, || async {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 { Err(flood(3)) } else { Ok(7) }
        });
        assert_eq!(once.await.unwrap(), 7);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let over = retry(&cancel, Some(Duration::from_secs(2)), || async { Err::<(), _>(flood(3)) }).await;
        assert!(matches!(over, Err(FloodError::Telegram(_))));
        let waiting = retry(&cancel, None, || async { Err::<(), _>(flood(30)) });
        let (result, ()) = tokio::join!(waiting, async { cancel.cancel() });
        assert!(matches!(result, Err(FloodError::Cancelled)));
    }
}
