//! The supervised JDownloader daemon. `Daemon::acquire`: starts it, waits until its API answers (the port opens
//! first) and returns a `Session` lease held for the task; `start`: tries again when the restart after JDownloader's
//! own update stopped it halfway; `spec`: the headless Java command, with Java's temporary files in the state folder,
//! quoted as the path may hold spaces; `restore`: unpacks stored settings before the config is written; `jar`: puts a
//! missing or cut jar back from its backup or the tools; `credentials`: the my.jdownloader login when both are set.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rmlx_tools::cpu::{self, Cap, CpuLimit};
use rmlx_tools::process::Run;
use rmlx_tools::supervisor::Error;
use rmlx_tools::{Host, Lease, Registry, Spec, Supervisor};
use rmlx_types::{OptionValue, Settings, TaskError};
use zip::ZipArchive;

use super::api::Api;
use super::{config, failed, sync};

const READY: Duration = Duration::from_secs(60);
const RETRIES: u32 = 2;

const ARGS: &[&str] = &[
    "-Xms256m",
    "-Xmx500m",
    "-Dsun.jnu.encoding=UTF-8",
    "-Dfile.encoding=UTF-8",
    "-Djava.awt.headless=true",
    "-jar",
    "JDownloader.jar",
];

pub(super) struct Daemon {
    endpoint: Endpoint,
    state: PathBuf,
}

enum Endpoint {
    Supervised(Arc<Supervisor>),
    #[cfg(test)]
    Fixed(u16),
}

impl fmt::Debug for Daemon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Daemon").field("endpoint", &self.endpoint).field("state", &self.state).finish()
    }
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Supervised(supervisor) => f.debug_tuple("Supervised").field(supervisor).finish(),
            #[cfg(test)]
            Self::Fixed(port) => f.debug_tuple("Fixed").field(port).finish(),
        }
    }
}

pub(super) struct Session {
    pub(super) port: u16,
    _lease: Option<Lease>,
}

impl Daemon {
    pub(super) fn supervised(host: &Host) -> Self {
        Self {
            endpoint: Endpoint::Supervised((host.daemon)(spec(host))),
            state: host.data.join("run").join("jdownloader"),
        }
    }

    #[cfg(test)]
    pub(super) fn fixed(port: u16) -> Self {
        Self { endpoint: Endpoint::Fixed(port), state: PathBuf::new() }
    }

    pub(super) fn state(&self) -> &Path {
        &self.state
    }

    pub(super) async fn acquire(&self) -> Result<Session, TaskError> {
        match &self.endpoint {
            Endpoint::Supervised(supervisor) => {
                let lease = start(supervisor).await.map_err(failed)?;
                let api = Api::connect(lease.port()).map_err(failed)?;
                let answers = async {
                    while api.call("/jd/version", Vec::new()).await.is_err() {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                };
                tokio::time::timeout(READY, answers).await.map_err(|_| failed("JDownloader's API doesn't answer"))?;
                Ok(Session { port: lease.port(), _lease: Some(lease) })
            }
            #[cfg(test)]
            Endpoint::Fixed(port) => Ok(Session { port: *port, _lease: None }),
        }
    }
}

async fn start(supervisor: &Supervisor) -> Result<Lease, Error> {
    for _ in 0..RETRIES {
        match supervisor.acquire().await {
            Err(Error::Exited(..)) => tokio::time::sleep(Duration::from_secs(2)).await,
            started => return started,
        }
    }
    supervisor.acquire().await
}

fn spec(host: &Host) -> Spec {
    let tools = Arc::clone(&host.tools);
    let settings = Arc::clone(&host.settings);
    let data = host.data.clone();
    let idle = match settings.get("DAEMON_IDLE_STOP") {
        Some(OptionValue::Int(minutes)) => u64::try_from(minutes).unwrap_or(0),
        _ => 10,
    };
    let uncapped = AtomicBool::new(false);
    let unpacked = AtomicBool::new(false);
    Spec {
        name: "jdownloader".into(),
        config: Box::new(|port, _| format!("port={port}\n")),
        command: Box::new(move |port, conf| {
            let state = conf.parent().map(Path::to_path_buf).unwrap_or_default();
            jar(&state, &tools);
            if !unpacked.swap(true, Ordering::Relaxed) {
                restore(&data, &state);
            }
            let my = credentials(&*settings);
            let my = my.as_ref().map(|(email, pass)| (email.as_str(), pass.as_str()));
            if let Err(error) = config::write(&state.join("cfg"), port, tools.find("ffmpeg").as_deref(), my) {
                tracing::error!(%error, "can't write JDownloader's config");
            }
            let limit = match settings.get("CPU_LIMIT") {
                Some(OptionValue::Int(percent)) => percent,
                _ => 20,
            };
            let cap = Cap::new(limit.clamp(0, i64::from(u8::MAX)) as u8, &tools);
            if cap.is_none() && limit > 0 && cfg!(target_os = "linux") && !uncapped.swap(true, Ordering::Relaxed) {
                tracing::warn!("CPU_LIMIT is set but cpulimit wasn't found: JDownloader runs uncapped");
            }
            let mut temp = OsString::from("-Djava.io.tmpdir=\"");
            temp.push(std::path::absolute(&state).unwrap_or(state));
            temp.push("\"");
            Run {
                env: vec![("JAVA_TOOL_OPTIONS".into(), temp)],
                args: ARGS.iter().map(|arg| OsString::from(*arg)).collect(),
                cpu: CpuLimit { cpus: cpu::for_daemons(&*settings), nice: 0, cap },
                ..Run::new(tools.find("java").unwrap_or_else(|| "java".into()), "")
            }
        }),
        idle_stop: Duration::from_secs(idle * 60),
    }
}

fn restore(data: &Path, state: &Path) {
    let zip = data.join("jdownloader").join("cfg.zip");
    let cfg = state.join("cfg");
    if zip.is_file()
        && !cfg.exists()
        && let Err(error) = sync::unpack(&zip, &cfg)
    {
        tracing::warn!(%error, "couldn't unpack JDownloader's stored settings");
    }
}

fn credentials(settings: &dyn Settings) -> Option<(String, String)> {
    match (settings.get("JD_EMAIL"), settings.get("JD_PASS")) {
        (Some(OptionValue::Str(email)), Some(OptionValue::Str(pass))) if !email.is_empty() && !pass.is_empty() => {
            Some((email, pass))
        }
        _ => None,
    }
}

fn jar(state: &Path, tools: &Registry) {
    let jar = state.join("JDownloader.jar");
    let whole = |path: &Path| fs::File::open(path).is_ok_and(|file| ZipArchive::new(file).is_ok());
    if whole(&jar) {
        return;
    }
    let backup = fs::read_dir(state).ok().and_then(|mut entries| {
        entries.find_map(|entry| {
            let entry = entry.ok()?;
            (is_backup(&entry.file_name()) && whole(&entry.path())).then(|| entry.path())
        })
    });
    if let Some(backup) = backup
        && let Err(error) = fs::rename(&backup, &jar)
    {
        tracing::warn!(%error, "can't restore JDownloader.jar from its backup");
    }
    _ = fs::remove_dir_all(state.join("update"));
    _ = fs::remove_dir_all(state.join("tmp"));
    if !whole(&jar)
        && let Some(source) = tools.find("JDownloader.jar")
        && let Err(error) = fs::copy(&source, &jar)
    {
        tracing::warn!(%error, "can't copy JDownloader.jar from the tool registry");
    }
}

fn is_backup(name: &OsStr) -> bool {
    (0..=9).any(|digit| name == OsStr::new(&format!("JDownloader.jar.backup.{digit}")))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Instant;

    use rmlx_types::Secret;

    use super::{Daemon, Endpoint, Host, Registry, Run, Spec, Supervisor, jar, spec};
    use crate::download::testing::Fake;

    struct NoSettings;

    impl rmlx_types::Settings for NoSettings {
        fn get(&self, _: &str) -> Option<rmlx_types::OptionValue> {
            None
        }
    }

    #[tokio::test]
    async fn a_start_that_ends_in_the_middle_of_the_update_is_tried_again() {
        let fakes = Arc::new(std::sync::Mutex::new(Vec::new()));
        let made = Arc::clone(&fakes);
        let tries = std::sync::atomic::AtomicUsize::new(0);
        let shell = |line: &str| {
            let (program, flag) = if cfg!(windows) { ("cmd", "/C") } else { ("sh", "-c") };
            Run { args: vec![flag.into(), line.into()], ..Run::new(program, "") }
        };
        let spec = Spec {
            name: "jdownloader".into(),
            config: Box::new(|_, _| String::new()),
            command: Box::new(move |port, _| {
                if tries.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
                    return shell("exit 1");
                }
                made.lock().unwrap().push(Fake::on(port));
                shell(if cfg!(windows) { "ping -n 60 127.0.0.1" } else { "sleep 60" })
            }),
            idle_stop: std::time::Duration::ZERO,
        };
        let env = rmlx_testkit::Env::start().await.unwrap();
        let run = env.folder().join("run");
        let supervisor = Arc::new(Supervisor::new(spec, run.clone(), env.folder(), Arc::new(Instant::now)));
        let daemon = Daemon { endpoint: Endpoint::Supervised(supervisor), state: run };

        let session = daemon.acquire().await.unwrap();

        assert_eq!(fakes.lock().unwrap()[0].port, session.port);
    }

    #[test]
    fn a_jar_cut_short_by_a_stopped_update_comes_back_from_its_backup() {
        let state = std::env::temp_dir().join("rmlx-jdownloader-cut-jar");
        _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        let (now, backup) = (state.join("JDownloader.jar"), state.join("JDownloader.jar.backup.1"));
        zip::ZipWriter::new(std::fs::File::create(&backup).unwrap()).finish().unwrap();
        let whole = std::fs::read(&backup).unwrap();
        std::fs::write(&now, "").unwrap();

        jar(&state, &Registry::default());

        assert_eq!(std::fs::read(&now).unwrap(), whole);
        assert!(!backup.exists());
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn java_runs_the_jar_headless_under_the_cpu_limit() {
        let host = Host {
            tools: Arc::new(Registry::default()),
            data: std::env::temp_dir(),
            settings: Arc::new(NoSettings),
            daemon: Arc::new(|spec| Arc::new(Supervisor::new(spec, "run".into(), "dl".into(), Arc::new(Instant::now)))),
        };
        let spec = spec(&host);
        assert_eq!((spec.config)(41234, &Secret::new("unused")), "port=41234\n");

        let state = std::env::temp_dir().join("rmlx-jdownloader-spec");
        _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        let run = (spec.command)(41234, &state.join("jdownloader.conf"));
        assert_eq!(run.program, PathBuf::from("java"));
        let args: Vec<String> = run.args.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
        assert_eq!(
            args,
            [
                "-Xms256m",
                "-Xmx500m",
                "-Dsun.jnu.encoding=UTF-8",
                "-Dfile.encoding=UTF-8",
                "-Djava.awt.headless=true",
                "-jar",
                "JDownloader.jar"
            ]
        );
        let temp = format!("-Djava.io.tmpdir=\"{}\"", state.display());
        assert_eq!(run.env, [("JAVA_TOOL_OPTIONS".into(), temp.into())]);
        assert_eq!(run.cpu.nice, 0);
        let remote =
            std::fs::read_to_string(state.join("cfg").join("org.jdownloader.api.RemoteAPIConfig.json")).unwrap();
        assert!(remote.contains("\"deprecatedapiport\":41234"));
    }
}
