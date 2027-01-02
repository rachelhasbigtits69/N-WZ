//! Runs the `aria2c` daemon under the supervisor, localhost with random port and secret in an owner-only config file.
//! `config`, `owner_options`: options minus refused names; `fetch_trackers`, `trackers`: public tracker list;
//! `Daemon::connect`: starts on first use, reconnects; `Session`: lease keeping it up.

use std::ffi::OsString;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rmlx_net::Client;
use rmlx_tools::cpu::{self, CpuLimit};
use rmlx_tools::process::Run;
use rmlx_tools::{Host, Lease, Spec, Supervisor};
use rmlx_types::{OptionValue, Role, Secret, Settings, TaskError};
use serde_json::json;
use tokio::task::JoinHandle;

use crate::failed;
use crate::rpc::{Poller, Rpc, listen};

const OPTIONS: [(&str, &str); 33] = [
    ("allow-overwrite", "true"),
    ("auto-file-renaming", "true"),
    ("bt-enable-lpd", "true"),
    ("bt-detach-seed-only", "true"),
    ("bt-remove-unselected-file", "true"),
    ("bt-max-peers", "0"),
    ("rpc-max-request-size", "1024M"),
    ("max-connection-per-server", "10"),
    ("max-concurrent-downloads", "1000"),
    ("split", "10"),
    ("seed-ratio", "0"),
    ("check-integrity", "true"),
    ("continue", "true"),
    ("disk-cache", "40M"),
    ("force-save", "true"),
    ("min-split-size", "10M"),
    ("follow-torrent", "mem"),
    ("check-certificate", "false"),
    ("optimize-concurrent-downloads", "true"),
    ("http-accept-gzip", "true"),
    ("max-file-not-found", "0"),
    ("max-tries", "20"),
    ("peer-id-prefix", "-qB4520-"),
    ("reuse-uri", "true"),
    ("content-disposition-default-utf8", "true"),
    ("user-agent", "Wget/1.12"),
    ("peer-agent", "qBittorrent/4.5.2"),
    ("quiet", "true"),
    ("summary-interval", "0"),
    ("max-upload-limit", "1K"),
    ("connect-timeout", "30"),
    ("timeout", "30"),
    ("retry-wait", "5"),
];

const TRACKERS: &str = "https://cdn.jsdelivr.net/gh/ngosang/trackerslist@master/trackers_all.txt";
const POLL: Duration = Duration::from_secs(1);

pub(crate) fn config(port: u16, secret: &Secret, owner: &[(String, String)], trackers: &str) -> String {
    let mut lines: Vec<(String, String)> = [
        ("enable-rpc", "true"),
        ("rpc-listen-all", "false"),
        ("rpc-listen-port", &port.to_string()),
        ("rpc-secret", secret.expose()),
    ]
    .into_iter()
    .chain(OPTIONS)
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    if !trackers.is_empty() {
        lines.push(("bt-tracker".into(), trackers.into()));
    }
    for (key, value) in owner {
        match lines.iter_mut().find(|(k, _)| k == key) {
            Some(line) => line.1.clone_from(value),
            None => lines.push((key.clone(), value.clone())),
        }
    }
    lines.iter().map(|(k, v)| format!("{k}={v}\n")).collect()
}

pub(crate) fn owner_options(settings: &dyn Settings) -> Vec<(String, String)> {
    let Some(OptionValue::List(items)) = settings.get("ARIA2C_OPTIONS") else { return Vec::new() };
    let mut kept = Vec::new();
    for item in items {
        let OptionValue::Str(text) = item else { continue };
        let Some((key, value)) = text.split_once('=') else { continue };
        let key = key.trim().trim_start_matches("--");
        let one_line = !(key.contains(['\n', '\r']) || value.contains(['\n', '\r']));
        match rmlx_types::options::aria2::check(key) {
            Ok(()) if one_line && !key.is_empty() => kept.push((key.to_owned(), value.trim().to_owned())),
            _ => tracing::warn!(option = key, "ARIA2C_OPTIONS: dropped"),
        }
    }
    kept
}

fn spec(host: &Host, trackers: Arc<Mutex<String>>) -> Spec {
    let program = host.tools.find("aria2c").unwrap_or_else(|| "aria2c".into());
    let (settings, command_settings) = (Arc::clone(&host.settings), Arc::clone(&host.settings));
    let idle = match host.settings.get("DAEMON_IDLE_STOP") {
        Some(OptionValue::Int(minutes)) => u64::try_from(minutes).unwrap_or(0),
        _ => 10,
    };
    Spec {
        name: "aria2".into(),
        config: Box::new(move |port, secret| {
            let trackers = trackers.lock().unwrap_or_else(PoisonError::into_inner).clone();
            config(port, secret, &owner_options(&*settings), &trackers)
        }),
        command: Box::new(move |_, conf| {
            let mut path = OsString::from("--conf-path=");
            path.push(std::path::absolute(conf).unwrap_or_else(|_| conf.to_path_buf()));
            Run {
                args: vec![path, format!("--stop-with-process={}", std::process::id()).into()],
                cpu: CpuLimit { cpus: cpu::for_daemons(&*command_settings), nice: 0, cap: None },
                ..Run::new(program.clone(), "")
            }
        }),
        idle_stop: Duration::from_secs(idle * 60),
    }
}

async fn fetch_trackers() -> Option<String> {
    let fetch = async {
        let body = Client::guarded(Role::User, false).ok()?.get(TRACKERS).await.ok()?.error_for_status().ok()?;
        body.text().await.ok()
    };
    let text = tokio::time::timeout(Duration::from_secs(30), fetch).await.ok().flatten()?;
    let list: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.contains(',')).collect();
    (!list.is_empty()).then(|| list.join(","))
}

#[derive(Debug)]
struct Task(JoinHandle<()>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Debug)]
struct Conn {
    port: u16,
    poller: Arc<Poller>,
    engine: String,
    _poll: Task,
    notices: Task,
}

enum Endpoint {
    Supervised(Arc<Supervisor>),
    #[cfg(test)]
    Fixed(u16, Secret),
}

#[derive(Debug)]
pub(crate) struct Session {
    pub(crate) poller: Arc<Poller>,
    pub(crate) engine: String,
    _lease: Option<Lease>,
}

pub(crate) struct Daemon {
    endpoint: Endpoint,
    period: Duration,
    trackers: Arc<Mutex<String>>,
    conn: tokio::sync::Mutex<Option<Conn>>,
}

impl fmt::Debug for Daemon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Daemon").field("period", &self.period).finish_non_exhaustive()
    }
}

impl Daemon {
    pub(crate) fn supervised(host: &Host) -> Self {
        let trackers = Arc::default();
        let supervisor = (host.daemon)(spec(host, Arc::clone(&trackers)));
        Self { endpoint: Endpoint::Supervised(supervisor), period: POLL, trackers, conn: tokio::sync::Mutex::default() }
    }

    #[cfg(test)]
    pub(crate) fn fixed(port: u16, secret: Secret, period: Duration) -> Self {
        let trackers = Arc::default();
        Self { endpoint: Endpoint::Fixed(port, secret), period, trackers, conn: tokio::sync::Mutex::default() }
    }

    pub(crate) async fn connect(&self) -> Result<Session, TaskError> {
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
            Some(conn) if conn.port == port => {
                if conn.notices.0.is_finished() {
                    conn.notices = notices(&conn.poller, port);
                }
                conn
            }
            slot => {
                let rpc = Rpc::new(port, &secret).map_err(failed)?;
                let version = rpc.call("aria2.getVersion", Vec::new()).await.map_err(failed)?;
                let engine = format!("Aria2 v{}", version["version"].as_str().unwrap_or_default());
                if matches!(self.endpoint, Endpoint::Supervised(_)) {
                    tokio::spawn(trackers(rpc.clone(), Arc::clone(&self.trackers)));
                }
                let poller = Poller::new(rpc);
                let (poll, period) = (Arc::clone(&poller), self.period);
                let poll = Task(tokio::spawn(async move { poll.run(period).await }));
                let notices = notices(&poller, port);
                slot.insert(Conn { port, poller, engine, _poll: poll, notices })
            }
        };
        Ok(Session { poller: Arc::clone(&conn.poller), engine: conn.engine.clone(), _lease: lease })
    }

    pub(crate) async fn rpc(&self) -> Option<Rpc> {
        self.conn.lock().await.as_ref().map(|conn| conn.poller.rpc().clone())
    }
}

fn notices(poller: &Arc<Poller>, port: u16) -> Task {
    let poller = Arc::clone(poller);
    Task(tokio::spawn(async move {
        if let Err(error) = listen(port, |notice| poller.notice(&notice)).await {
            tracing::warn!(%error, "aria2 notifications closed; polling alone");
        }
    }))
}

async fn trackers(rpc: Rpc, keep: Arc<Mutex<String>>) {
    let Some(list) = fetch_trackers().await else {
        tracing::warn!("couldn't fetch the public tracker list");
        return;
    };
    keep.lock().unwrap_or_else(PoisonError::into_inner).clone_from(&list);
    if let Err(error) = rpc.call("aria2.changeGlobalOption", vec![json!({"bt-tracker": list})]).await {
        tracing::warn!(%error, "aria2 refused the tracker list");
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::{OptionValue, Secret, Settings};

    use super::{config, owner_options};

    struct Options(Vec<&'static str>);

    impl Settings for Options {
        fn get(&self, key: &str) -> Option<OptionValue> {
            (key == "ARIA2C_OPTIONS")
                .then(|| OptionValue::List(self.0.iter().map(|s| OptionValue::Str((*s).into())).collect()))
        }
    }

    #[test]
    fn the_owners_options_lose_their_hooks_and_override_the_defaults() {
        let owner = owner_options(&Options(vec![
            "--split=4",
            "on-download-complete=/bin/sh",
            "rpc-listen-all=true",
            "max-tries=3\nrpc-listen-all=true",
            "bt-max-peers=50",
        ]));
        assert_eq!(owner, [("split".to_owned(), "4".to_owned()), ("bt-max-peers".into(), "50".into())]);
        let text = config(6800, &Secret::new("s3cret"), &owner, "udp://a:1,udp://b:2");
        assert!(text.contains("split=4\n") && !text.contains("split=10\n"));
        assert!(text.contains("rpc-listen-all=false\n") && text.contains("rpc-secret=s3cret\n"));
        assert!(text.contains("bt-tracker=udp://a:1,udp://b:2\n") && !text.contains("on-download"));
        assert!(!text.contains("daemon=") && !text.contains("max-tries=3"));
    }
}
