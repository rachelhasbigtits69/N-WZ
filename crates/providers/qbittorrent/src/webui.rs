//! Serves qBittorrent's own web UI through the bot. `upstream`: the daemon's port and a session cookie that logs the
//! UI in.

use async_trait::async_trait;
use rmlx_types::{DaemonUi, Secret, TaskError, Upstream};

use crate::{Qbit, failed};

#[async_trait]
impl DaemonUi for Qbit {
    fn name(&self) -> &str {
        "qbit"
    }

    async fn upstream(&self) -> Result<Upstream, TaskError> {
        let session = self.daemon.connect().await?;
        let cookie = session.api.session().await.map_err(failed)?;
        let value = cookie.to_str().map_err(failed)?.to_owned();
        Ok(Upstream { addr: session.api.addr(), headers: vec![("cookie".to_owned(), Secret::new(value))] })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use rmlx_types::{DaemonUi, OptionValue, Settings};

    use crate::Qbit;
    use crate::testing::Fake;

    struct NoSettings;

    impl Settings for NoSettings {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }

    #[tokio::test]
    async fn upstream_answers_with_the_port_and_the_session_cookie() {
        let fake = Fake::start();
        let qbit = Qbit::fixed(fake.port, Duration::from_millis(50), Arc::new(NoSettings));
        let up = qbit.upstream().await.unwrap();
        assert_eq!(up.addr.port(), fake.port);
        assert_eq!(up.headers.len(), 1);
        assert_eq!((up.headers[0].0.as_str(), up.headers[0].1.expose()), ("cookie", "SID=c0"));
    }
}
