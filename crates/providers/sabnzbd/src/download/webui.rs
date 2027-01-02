//! SABnzbd's web UI through the bot. `upstream`: the daemon's port, its session cookie, and the HTTP basic login that
//! versions before 5.2 take instead, so no second login is needed.

use async_trait::async_trait;
use rmlx_types::{DaemonUi, TaskError, Upstream};

use crate::download::Sab;
use crate::download::daemon::failed;

#[async_trait]
impl DaemonUi for Sab {
    fn name(&self) -> &str {
        "nzb"
    }

    async fn upstream(&self) -> Result<Upstream, TaskError> {
        let session = self.daemon.connect().await?;
        let key = session.api.key().clone();
        let mut headers = vec![("authorization".to_owned(), session.api.basic()), ("x-api-key".to_owned(), key)];
        headers.extend(session.api.login().await.map_err(failed)?.map(|cookie| ("cookie".to_owned(), cookie)));
        Ok(Upstream { addr: session.api.addr(), headers })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use rmlx_types::{DaemonUi, OptionValue, Secret, Settings, Upstream};

    use crate::download::Sab;
    use crate::download::daemon::Daemon;
    use crate::download::testing::{Fake, Form, KEY};

    struct Cfg;

    impl Settings for Cfg {
        fn get(&self, key: &str) -> Option<OptionValue> {
            (key == "USENET_SERVERS").then(|| {
                OptionValue::Str(r#"[{"name": "m", "host": "h", "username": "u", "password": "p"}]"#.to_owned())
            })
        }
    }

    fn sab(fake: &Fake) -> Sab {
        Sab {
            daemon: Daemon::fixed(fake.port, Secret::new(KEY), Arc::new(Cfg)),
            allow_private_urls: false,
            delay: Duration::from_millis(1),
            applied: Mutex::default(),
        }
    }

    fn header(up: &Upstream, name: &str) -> Option<String> {
        up.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.expose().to_owned())
    }

    #[tokio::test]
    async fn upstream_names_the_port_and_logs_the_ui_in_once_until_sabnzbd_forgets_it() {
        let fake = Fake::start();
        let sab = sab(&fake);
        assert_eq!(sab.name(), "nzb");
        for _ in 0..2 {
            let up = sab.upstream().await.unwrap();
            assert_eq!(up.addr.port(), fake.port);
            assert_eq!(header(&up, "cookie").as_deref(), Some("sabnzbd_user=s1"));
            assert_eq!(header(&up, "x-api-key").as_deref(), Some(KEY));
            assert_eq!(header(&up, "authorization").as_deref(), Some("Basic YWRtaW46azN5LWFiYzEyMw=="));
        }
        fake.state.lock().unwrap().logins = 7;
        assert_eq!(header(&sab.upstream().await.unwrap(), "cookie").as_deref(), Some("sabnzbd_user=s8"));
    }

    #[tokio::test]
    async fn an_older_sabnzbd_needs_no_cookie_and_a_refused_login_is_an_error_without_the_key() {
        let fake = Fake::start();
        let sab = sab(&fake);
        fake.state.lock().unwrap().form = Form::Basic;
        let up = sab.upstream().await.unwrap();
        assert!(header(&up, "cookie").is_none() && header(&up, "authorization").is_some());
        fake.state.lock().unwrap().form = Form::Refused;
        let Err(error) = sab.upstream().await else { panic!("a refused login gave an upstream") };
        let error = format!("{error:?}");
        assert!(error.contains("login") && !error.contains(KEY), "{error}");
    }
}
