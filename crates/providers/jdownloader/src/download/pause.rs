//! The throttle's `jd` hook. `Controls`: holds the newest task's API connection (`store`); `pause` and `resume` stop
//! and start JDownloader's downloads, doing nothing without a connection and only warning on errors.

use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use rmlx_tools::throttle::Pause;

use super::api::Api;

#[derive(Debug, Default)]
pub(crate) struct Controls {
    api: Mutex<Option<Arc<Api>>>,
}

impl Controls {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn store(&self, api: Arc<Api>) {
        self.api.lock().unwrap_or_else(PoisonError::into_inner).replace(api);
    }

    async fn call(&self, stop: bool) {
        let api = self.api.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let Some(api) = api else { return };
        let result = if stop { api.stop().await } else { api.start().await };
        if let Err(error) = result {
            tracing::warn!(%error, "JDownloader's download controller didn't answer");
        }
    }
}

#[async_trait]
impl Pause for Controls {
    async fn pause(&self) {
        self.call(true).await;
    }

    async fn resume(&self) {
        self.call(false).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_tools::throttle::Pause;

    use super::Controls;
    use crate::download::api::Api;
    use crate::download::testing::Fake;

    #[tokio::test]
    async fn a_pause_and_resume_stop_and_start_the_stored_connection() {
        let fake = Fake::start();
        fake.fail("/downloadcontroller/start", "UNKNOWN");
        let controls = Controls::new();
        controls.store(Arc::new(Api::connect(fake.port).unwrap()));

        controls.pause().await;
        controls.resume().await;

        assert_eq!(fake.calls("/downloadcontroller/stop").len(), 1);
        assert_eq!(fake.calls("/downloadcontroller/start").len(), 1);
    }

    #[tokio::test]
    async fn b_without_a_connection_the_hook_does_nothing() {
        let fake = Fake::start();
        let controls = Controls::new();

        controls.pause().await;
        controls.resume().await;

        assert_eq!(fake.total(), 0);
    }
}
