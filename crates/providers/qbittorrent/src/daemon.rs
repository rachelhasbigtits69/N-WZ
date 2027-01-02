//! qbittorrent-nox, or on Windows the ordinary client kept in the tray, under the supervisor in a profile of its own,
//! WebUI on localhost with a random password. `config`, `password_hash`: the profile, holding only the hash; `quiet`:
//! the same without what makes the client ask on a desktop, as its search tab does when there is no Python, while
//! searches over the WebUI still work; `profile`: lays it out; `preferences`: `QBIT_OPTIONS` minus refused names;
//! `Daemon::connect`: starts it and returns a `Session` lease, clearing leftover torrents once.

use std::fmt;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use aws_lc_rs::pbkdf2;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmlx_tools::cpu::{self, CpuLimit};
use rmlx_tools::process::Run;
use rmlx_tools::{Host, Lease, Spec, Supervisor};
use rmlx_types::{OptionValue, Secret, Settings, TaskError};
use serde_json::{Map, Value};
use tokio::task::JoinHandle;

use crate::api::Api;
use crate::failed;
use crate::watch::Watcher;

const CONF: &str = r"[Application]
MemoryWorkingSetLimit=512

[BitTorrent]
Session\AddExtensionToIncompleteFiles=false
Session\AddTrackersEnabled=false
Session\AnnounceToAllTrackers=true
Session\AnonymousModeEnabled=false
Session\AsyncIOThreadsCount=16
Session\ConnectionSpeed=-1
Session\DHTEnabled=true
Session\DiskCacheSize=-1
Session\GlobalDLSpeedLimit=0
Session\GlobalMaxRatio=-1
Session\GlobalMaxSeedingMinutes=-1
Session\GlobalUPSpeedLimit=0
Session\HashingThreadsCount=1
Session\IgnoreSlowTorrentsForQueueing=true
Session\IncludeOverheadInLimits=false
Session\LSDEnabled=true
Session\MaxActiveCheckingTorrents=3
Session\MaxActiveDownloads=1000
Session\MaxActiveTorrents=1000
Session\MaxActiveUploads=1000
Session\MaxConnections=-1
Session\MaxConnectionsPerTorrent=-1
Session\MaxRatioAction=0
Session\MaxUploads=-1
Session\MaxUploadsPerTorrent=-1
Session\MultiConnectionsPerIp=true
Session\PexEnabled=true
Session\PerformanceWarning=true
Session\Preallocation=true
Session\QueueingSystemEnabled=false
Session\SlowTorrentsDownloadRate=2
Session\SlowTorrentsInactivityTimer=600
Session\SlowTorrentsUploadRate=2
Session\StopTrackerTimeout=5
TrackerEnabled=true

[GUI]
Notifications\Enabled=false
StartUpWindowState=Hidden

[LegalNotice]
Accepted=true

[Meta]
MigrationVersion=8

[Preferences]
Advanced\DisableRecursiveDownload=false
Advanced\RecheckOnCompletion=true
Advanced\trackerPortForwarding=true
Advanced\updateCheck=false
General\PreventFromSuspendWhenDownloading=true
General\PreventFromSuspendWhenSeeding=true
Search\SearchEnabled=true
WebUI\Address=127.0.0.1
WebUI\BanDuration=3600
WebUI\CSRFProtection=false
WebUI\ClickjackingProtection=false
WebUI\Enabled=true
WebUI\HTTPS\Enabled=false
WebUI\HostHeaderValidation=false
WebUI\LocalHostAuth=true
WebUI\MaxAuthenticationFailCount=1000
WebUI\SecureCookie=false
WebUI\UseUPnP=false
WebUI\Username=admin
";

const POLL: Duration = Duration::from_secs(3);

pub(crate) fn password_hash(password: &str, salt: &[u8; 16]) -> String {
    let mut key = [0u8; 64];
    let rounds = NonZeroU32::new(100_000).unwrap_or(NonZeroU32::MIN);
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA512, rounds, salt, password.as_bytes(), &mut key);
    format!("{}:{}", STANDARD.encode(salt), STANDARD.encode(key))
}

fn quiet() -> String {
    CONF.replace("DisableRecursiveDownload=false", "DisableRecursiveDownload=true")
        .replace("SearchEnabled=true", "SearchEnabled=false")
}

pub(crate) fn config(port: u16, secret: &Secret) -> String {
    let mut salt = [0u8; 16];
    if aws_lc_rs::rand::fill(&mut salt).is_err() {
        tracing::error!("no random salt for the qBittorrent password");
    }
    let hash = password_hash(secret.expose(), &salt);
    let conf = if cfg!(windows) { quiet() } else { CONF.into() };
    format!("{conf}WebUI\\Port={port}\nWebUI\\Password_PBKDF2=\"@ByteArray({hash})\"\n")
}

pub(crate) fn preferences(settings: &dyn Settings) -> Map<String, Value> {
    let Some(OptionValue::List(items)) = settings.get("QBIT_OPTIONS") else { return Map::new() };
    let mut kept = Map::new();
    for item in items {
        let OptionValue::Str(text) = item else { continue };
        let Some((key, value)) = text.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match rmlx_types::options::qbit::check(key) {
            Ok(()) if !key.is_empty() => {
                let value = serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.to_owned()));
                kept.insert(key.to_owned(), value);
            }
            _ => tracing::warn!(option = key, "QBIT_OPTIONS: dropped"),
        }
    }
    kept
}

fn profile(conf: &Path) -> std::io::Result<std::path::PathBuf> {
    let conf = std::path::absolute(conf)?;
    let profile = conf.parent().map(Path::to_path_buf).unwrap_or_default();
    let config = profile.join("qBittorrent").join("config");
    std::fs::create_dir_all(&config)?;
    std::fs::copy(&conf, config.join(if cfg!(windows) { "qBittorrent.ini" } else { "qBittorrent.conf" }))?;
    Ok(profile)
}

fn spec(host: &Host) -> Spec {
    let program = host.tools.find("qbittorrent-nox").unwrap_or_else(|| "qbittorrent-nox".into());
    let settings = Arc::clone(&host.settings);
    let idle = match host.settings.get("DAEMON_IDLE_STOP") {
        Some(OptionValue::Int(minutes)) => u64::try_from(minutes).unwrap_or(0),
        _ => 10,
    };
    Spec {
        name: "qbittorrent".into(),
        config: Box::new(config),
        command: Box::new(move |_, conf| {
            let profile = profile(conf).unwrap_or_else(|error| {
                tracing::error!(%error, "can't lay out the qBittorrent profile");
                conf.parent().map(Path::to_path_buf).unwrap_or_default()
            });
            let mut arg = std::ffi::OsString::from("--profile=");
            arg.push(&profile);
            Run {
                args: vec![arg],
                cpu: CpuLimit { cpus: cpu::for_daemons(&*settings), nice: 0, cap: None },
                ..Run::new(program.clone(), "")
            }
        }),
        idle_stop: Duration::from_secs(idle * 60),
    }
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
    api: Arc<Api>,
    watcher: Arc<Watcher>,
    engine: String,
    _poll: Task,
}

enum Endpoint {
    Supervised(Arc<Supervisor>),
    #[cfg(test)]
    Fixed(u16, Secret),
}

#[derive(Debug)]
pub(crate) struct Session {
    pub(crate) api: Arc<Api>,
    pub(crate) watcher: Arc<Watcher>,
    pub(crate) engine: String,
    _lease: Option<Lease>,
}

pub(crate) struct Daemon {
    endpoint: Endpoint,
    period: Duration,
    settings: Arc<dyn Settings>,
    cleared: AtomicBool,
    conn: tokio::sync::Mutex<Option<Conn>>,
}

impl fmt::Debug for Daemon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Daemon").field("period", &self.period).finish_non_exhaustive()
    }
}

impl Daemon {
    pub(crate) fn supervised(host: &Host) -> Self {
        Self {
            endpoint: Endpoint::Supervised((host.daemon)(spec(host))),
            period: POLL,
            settings: Arc::clone(&host.settings),
            cleared: AtomicBool::new(false),
            conn: tokio::sync::Mutex::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn fixed(port: u16, secret: Secret, period: Duration, settings: Arc<dyn Settings>) -> Self {
        let conn = tokio::sync::Mutex::default();
        Self { endpoint: Endpoint::Fixed(port, secret), period, settings, cleared: AtomicBool::new(true), conn }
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
            Some(conn) if conn.port == port => conn,
            slot => {
                if let Some(old) = slot.take() {
                    old.watcher.close();
                }
                let api = Arc::new(Api::connect(port, &secret, Arc::clone(&self.settings)).await.map_err(failed)?);
                let version = api.version().await.map_err(failed)?;
                let version = version.trim().trim_start_matches('v');
                rmlx_tools::versions::note("qBittorrent", version);
                let engine = format!("qBittorrent v{version}");
                if !self.cleared.swap(true, Ordering::Relaxed)
                    && let Err(error) = api.delete("all", false).await
                {
                    tracing::warn!(%error, "couldn't clear qBittorrent's earlier torrents");
                }
                let watcher = Watcher::new(Arc::clone(&api));
                let (poll, period) = (Arc::clone(&watcher), self.period);
                let poll = Task(tokio::spawn(async move { poll.run(period).await }));
                slot.insert(Conn { port, api, watcher, engine, _poll: poll })
            }
        };
        let (api, watcher) = (Arc::clone(&conn.api), Arc::clone(&conn.watcher));
        Ok(Session { api, watcher, engine: conn.engine.clone(), _lease: lease })
    }

    pub(crate) async fn api(&self) -> Option<Arc<Api>> {
        self.conn.lock().await.as_ref().map(|conn| Arc::clone(&conn.api))
    }

    pub(crate) fn settings(&self) -> &dyn Settings {
        &*self.settings
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::{OptionValue, Secret, Settings};

    use super::{config, password_hash, preferences};

    struct Options;

    impl Settings for Options {
        fn get(&self, key: &str) -> Option<OptionValue> {
            let items = ["max_ratio=2", "autorun_program=/bin/sh %F", "web_ui_port=80", "dht=false", "x=text"];
            (key == "QBIT_OPTIONS")
                .then(|| OptionValue::List(items.iter().map(|s| OptionValue::Str((*s).into())).collect()))
        }
    }

    #[test]
    fn the_profile_binds_localhost_and_holds_only_the_password_hash() {
        let text = config(8090, &Secret::new("s3cret-password"));
        assert!(text.contains("WebUI\\Address=127.0.0.1\n") && text.contains("WebUI\\Port=8090\n"));
        assert!(text.contains("WebUI\\Password_PBKDF2=\"@ByteArray(") && !text.contains("s3cret-password"));
        let salt =
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, "ARQ77eY1NUZaQsuDHbIMCA==").unwrap();
        assert_eq!(
            password_hash("adminadmin", &salt.try_into().unwrap()),
            "ARQ77eY1NUZaQsuDHbIMCA==:0WMRkYTUWVT9wVvdDtHAjU9b3b7uB8NR1Gur2hmQCvCDpm39Q+PsJRJPaCU51dEiz+dTzh8qbPsL8WkFljQYFQ=="
        );
    }

    #[test]
    fn a_client_on_a_desktop_asks_nothing() {
        let (text, quiet) = (config(8090, &Secret::new("x")), super::quiet());
        for line in ["StartUpWindowState=Hidden\n", "Advanced\\updateCheck=false\n", "Accepted=true\n"] {
            assert!(text.contains(line) && quiet.contains(line), "{line}");
        }
        assert!(quiet.contains("DisableRecursiveDownload=true\n") && quiet.contains("SearchEnabled=false\n"));
        assert_eq!(text.contains("SearchEnabled=false\n"), cfg!(windows));
    }

    #[test]
    fn the_owners_options_lose_their_program_hooks() {
        let kept = preferences(&Options);
        let mut keys: Vec<_> = kept.keys().collect();
        keys.sort();
        assert_eq!(keys, ["dht", "max_ratio", "x"]);
        assert_eq!((kept["max_ratio"].clone(), kept["dht"].clone()), (2.into(), false.into()));
        assert_eq!(kept["x"], "text");
    }
}
