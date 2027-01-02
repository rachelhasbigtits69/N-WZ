//! SABnzbd under the supervisor, without `-d` so it stays in the foreground. `spec`, `dirs`, `usenet`, `options`: its
//! setup, with `--new` so it never hands over to another SABnzbd; `Daemon::connect`: starts it, failing first without
//! usenet servers; `NzbPause`: throttle pause and resume, never connecting or starting it.

use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rmlx_tools::cpu::{self, CpuLimit};
use rmlx_tools::process::{Access, Run};
use rmlx_tools::throttle::Pause;
use rmlx_tools::{Host, Lease, Spec, Supervisor};
#[cfg(test)]
use rmlx_types::Secret;
use rmlx_types::{OptionValue, Settings, TaskError};

use crate::download::api::Api;
use crate::download::ini::{self, Dirs};

pub(crate) fn failed(error: impl std::fmt::Display) -> TaskError {
    let error = error.to_string();
    TaskError::with_args("tg_nzb.failed", &[("error", &error)], error.clone())
}

pub(crate) fn usenet(settings: &dyn Settings) -> String {
    match settings.get("USENET_SERVERS") {
        Some(OptionValue::Str(text)) => text,
        _ => String::new(),
    }
}

pub(crate) fn options(settings: &dyn Settings) -> Vec<(String, String)> {
    let Some(OptionValue::List(items)) = settings.get("SABNZBD_OPTIONS") else { return Vec::new() };
    items
        .into_iter()
        .filter_map(|item| {
            let OptionValue::Str(text) = item else { return None };
            let (key, value) = text.split_once('=')?;
            Some((key.trim().to_owned(), value.trim().to_owned()))
        })
        .collect()
}

fn dirs(data: &Path) -> Dirs {
    let root = std::path::absolute(data).unwrap_or_else(|_| data.to_path_buf());
    let dirs = Dirs { incomplete: root.join("incomplete"), complete: root.join("complete") };
    for dir in [&dirs.incomplete, &dirs.complete] {
        if let Err(error) = std::fs::create_dir_all(dir) {
            tracing::error!(%error, "can't create {}", dir.display());
        }
    }
    dirs
}

fn spec(host: &Host) -> Spec {
    let program = host.tools.find("sabnzbd").unwrap_or_else(|| "sabnzbd".into());
    let settings = Arc::clone(&host.settings);
    let command_settings = Arc::clone(&host.settings);
    let data = host.data.clone();
    let command_data = host.data.clone();
    let idle = match host.settings.get("DAEMON_IDLE_STOP") {
        Some(OptionValue::Int(minutes)) => u64::try_from(minutes).unwrap_or(0),
        _ => 10,
    };
    let limit = match host.settings.get("CPU_LIMIT") {
        Some(OptionValue::Int(n)) => n.clamp(0, 100),
        _ => 0,
    };
    let cap = cpu::Cap::new(u8::try_from(limit).unwrap_or(0), &host.tools);
    if limit > 0 && cap.is_none() {
        tracing::info!("no cpulimit tool: SABnzbd runs uncapped");
    }
    Spec {
        name: "sabnzbd".into(),
        config: Box::new(move |port, key| {
            let servers = match ini::servers(&usenet(&*settings)) {
                Ok(servers) => servers,
                Err(error) => {
                    tracing::warn!(%error, "USENET_SERVERS unusable: starting with no servers");
                    Vec::new()
                }
            };
            ini::config(port, key, &dirs(&data), &servers, &options(&*settings))
        }),
        command: Box::new(move |port, conf| {
            let conf = std::path::absolute(conf).unwrap_or_else(|_| conf.to_path_buf());
            let Dirs { incomplete, complete } = dirs(&command_data);
            let args: Vec<OsString> = vec![
                "-f".into(),
                conf.into_os_string(),
                "-s".into(),
                format!("127.0.0.1:{port}").into(),
                "-b".into(),
                "0".into(),
                "-c".into(),
                "-l".into(),
                "0".into(),
                "--console".into(),
                "--new".into(),
            ];
            Run {
                args,
                cpu: CpuLimit { cpus: cpu::for_daemons(&*command_settings), nice: 0, cap: cap.clone() },
                access: Access::Confined { read: Vec::new(), write: vec![incomplete, complete] },
                ..Run::new(program.clone(), "")
            }
        }),
        idle_stop: Duration::from_secs(idle * 60),
    }
}

#[derive(Debug)]
struct Conn {
    port: u16,
    api: Arc<Api>,
    engine: String,
}

enum Endpoint {
    Supervised(Arc<Supervisor>),
    #[cfg(test)]
    Fixed(u16, Secret),
}

#[derive(Debug)]
pub(crate) struct Session {
    pub(crate) api: Arc<Api>,
    pub(crate) engine: String,
    _lease: Option<Lease>,
}

struct NzbPause(Arc<tokio::sync::Mutex<Option<Conn>>>);

impl NzbPause {
    async fn live(&self) -> Option<Arc<Api>> {
        self.0.lock().await.as_ref().map(|conn| Arc::clone(&conn.api))
    }
}

#[async_trait::async_trait]
impl Pause for NzbPause {
    async fn pause(&self) {
        if let Some(api) = self.live().await
            && let Err(error) = api.pause_all().await
        {
            tracing::warn!(%error, "couldn't pause SABnzbd");
        }
    }

    async fn resume(&self) {
        if let Some(api) = self.live().await
            && let Err(error) = api.resume_all().await
        {
            tracing::warn!(%error, "couldn't resume SABnzbd");
        }
    }
}

pub(crate) struct Daemon {
    endpoint: Endpoint,
    pub(crate) settings: Arc<dyn Settings>,
    conn: Arc<tokio::sync::Mutex<Option<Conn>>>,
}

impl fmt::Debug for Daemon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Daemon").finish_non_exhaustive()
    }
}

impl Daemon {
    pub(crate) fn supervised(host: &Host) -> Self {
        Self {
            endpoint: Endpoint::Supervised((host.daemon)(spec(host))),
            settings: Arc::clone(&host.settings),
            conn: Arc::new(tokio::sync::Mutex::default()),
        }
    }

    #[cfg(test)]
    pub(crate) fn fixed(port: u16, key: Secret, settings: Arc<dyn Settings>) -> Self {
        Self { endpoint: Endpoint::Fixed(port, key), settings, conn: Arc::default() }
    }

    pub(crate) async fn connect(&self) -> Result<Session, TaskError> {
        ini::servers(&usenet(&*self.settings))?;
        let (lease, port, secret) = match &self.endpoint {
            Endpoint::Supervised(supervisor) => {
                let lease = supervisor.acquire().await.map_err(failed)?;
                let (port, secret) = (lease.port(), lease.secret().clone());
                (Some(lease), port, secret)
            }
            #[cfg(test)]
            Endpoint::Fixed(port, secret) => (None, *port, secret.clone()),
        };
        let mut conn = self.conn.lock().await;
        let conn = match &mut *conn {
            Some(conn) if conn.port == port => conn,
            slot => {
                let api = Arc::new(Api::new(port, &secret).map_err(failed)?);
                let version = api.version().await.map_err(failed)?;
                let engine = format!("SABnzbd+ v{version}");
                rmlx_tools::throttle::register("nzb", Arc::new(NzbPause(Arc::clone(&self.conn))));
                slot.insert(Conn { port, api, engine })
            }
        };
        Ok(Session { api: Arc::clone(&conn.api), engine: conn.engine.clone(), _lease: lease })
    }

    pub(crate) async fn api(&self) -> Option<Arc<Api>> {
        self.conn.lock().await.as_ref().map(|conn| Arc::clone(&conn.api))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_types::{OptionValue, Secret, Settings, TaskError};

    use super::Daemon;
    use crate::download::testing::{Fake, KEY};

    struct Cfg(Option<&'static str>);

    impl Settings for Cfg {
        fn get(&self, key: &str) -> Option<OptionValue> {
            match key {
                "USENET_SERVERS" => self.0.map(|text| OptionValue::Str(text.to_owned())),
                _ => None,
            }
        }
    }

    #[tokio::test]
    async fn connect_names_the_engine_and_refuses_a_task_without_servers_before_any_request() {
        let fake = Fake::start();
        let servers = r#"[{"name": "main", "host": "news.example.com", "username": "u", "password": "p"}]"#;
        let daemon = Daemon::fixed(fake.port, Secret::new(KEY), Arc::new(Cfg(Some(servers))));
        let session = daemon.connect().await.unwrap();
        assert_eq!(session.engine, "SABnzbd+ v4.3.2");
        assert_eq!(session.api.version().await.unwrap(), "4.3.2");
        assert!(daemon.api().await.is_some());

        let before = fake.requests().len();
        let daemon = Daemon::fixed(fake.port, Secret::new(KEY), Arc::new(Cfg(None)));
        let error = daemon.connect().await.unwrap_err();
        assert!(matches!(error, TaskError::Failed { key, .. } if key == "tg_nzb.no_servers"));
        assert_eq!(fake.requests().len(), before);
    }

    #[tokio::test]
    async fn a_connected_daemon_answers_the_throttle_with_pause_all_and_resume_all() {
        let fake = Fake::start();
        let servers = r#"[{"name": "main", "host": "news.example.com", "username": "u", "password": "p"}]"#;
        let daemon = Daemon::fixed(fake.port, Secret::new(KEY), Arc::new(Cfg(Some(servers))));
        daemon.connect().await.unwrap();
        let guard = rmlx_tools::throttle::hold(&["nzb"], true).await;
        assert_eq!(fake.called("mode=pause").await, format!("apikey={KEY}&output=json&mode=pause"));
        drop(guard);
        assert_eq!(fake.called("mode=resume").await, format!("apikey={KEY}&output=json&mode=resume"));
    }
}
