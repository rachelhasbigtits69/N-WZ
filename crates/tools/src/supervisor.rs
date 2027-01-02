//! Daemon supervisor: starts daemons on demand on loopback with random port and secret, restarts with backoff, stops
//! idle ones. `Spec`: daemon description; `Supervisor`: `acquire`, `tick`; `Lease`: keeps it up; `spawn`: waits for the
//! port, starting again a daemon that ends well before it, as JDownloader does after its first update; `record`: the
//! pid file; `write_private`: owner-only files. Command lines are public: never pass the secret there.

mod stale;

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

use rmlx_types::Secret;
use sysinfo::System;
use tokio::net::TcpStream;
use tokio::sync::Mutex;

pub use stale::clean_stale;
use stale::identity;

use crate::process::{self, Access, Child, Run};

const READY_TIMEOUT: Duration = Duration::from_secs(300);
const RELAUNCHES: u32 = 3;
const BACKOFF_MAX: Duration = Duration::from_secs(60);

pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;
pub type ConfigFn = Box<dyn Fn(u16, &Secret) -> String + Send + Sync>;
pub type CommandFn = Box<dyn Fn(u16, &Path) -> Run + Send + Sync>;

pub struct Spec {
    pub name: String,
    pub config: ConfigFn,
    pub command: CommandFn,
    pub idle_stop: Duration,
}

impl fmt::Debug for Spec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Spec").field("name", &self.name).field("idle_stop", &self.idle_stop).finish_non_exhaustive()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{0} exited during startup: {1}")]
    Exited(String, ExitStatus),
    #[error("{0} did not open its port in time")]
    NotReady(String),
    #[error("{0} crashed and waits for its restart")]
    Backoff(String),
}

#[derive(Debug)]
pub struct Lease {
    port: Arc<AtomicU16>,
    secret: Secret,
}

impl Lease {
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn secret(&self) -> &Secret {
        &self.secret
    }
}

#[derive(Debug)]
struct Running {
    child: Child,
    port: u16,
    secret: Secret,
    config: PathBuf,
    record: PathBuf,
    started: Instant,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.child.kill();
        let deadline = Instant::now() + Duration::from_secs(2);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        _ = fs::remove_file(&self.config);
        _ = fs::remove_file(&self.record);
    }
}

#[derive(Debug, Default)]
struct State {
    running: Option<Running>,
    secret: Option<Secret>,
    failures: u32,
    retry_at: Option<Instant>,
    idle_since: Option<Instant>,
}

pub struct Supervisor {
    spec: Spec,
    dir: PathBuf,
    downloads: PathBuf,
    clock: Clock,
    state: Mutex<State>,
    held: Arc<AtomicU16>,
}

impl fmt::Debug for Supervisor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Supervisor").field("spec", &self.spec).field("dir", &self.dir).finish_non_exhaustive()
    }
}

impl Supervisor {
    #[must_use]
    pub fn new(spec: Spec, dir: PathBuf, downloads: PathBuf, clock: Clock) -> Self {
        Self { spec, dir, downloads, clock, state: Mutex::default(), held: Arc::default() }
    }

    pub async fn acquire(&self) -> Result<Lease, Error> {
        let mut state = self.state.lock().await;
        let now = (self.clock)();
        reap(&mut state, now);
        state.idle_since = None;
        let secret = match &state.running {
            Some(running) => running.secret.clone(),
            None if state.retry_at.is_some_and(|at| now < at) => {
                return Err(Error::Backoff(self.spec.name.clone()));
            }
            None => self.start(&mut state, now).await?,
        };
        Ok(Lease { port: Arc::clone(&self.held), secret })
    }

    pub async fn tick(&self) -> Result<(), Error> {
        let Ok(mut state) = self.state.try_lock() else { return Ok(()) };
        let now = (self.clock)();
        reap(&mut state, now);
        if Arc::strong_count(&self.held) > 1 {
            state.idle_since = None;
            if state.running.is_none() && state.retry_at.is_none_or(|at| now >= at) {
                self.start(&mut state, now).await?;
            }
        } else if state.running.is_some() {
            let idle = *state.idle_since.get_or_insert(now);
            if !self.spec.idle_stop.is_zero() && now - idle >= self.spec.idle_stop {
                state.running = None;
            }
        }
        Ok(())
    }

    async fn start(&self, state: &mut State, now: Instant) -> Result<Secret, Error> {
        match self.spawn(state.secret.clone(), now).await {
            Ok(running) => {
                let secret = running.secret.clone();
                self.held.store(running.port, Ordering::Relaxed);
                state.secret = Some(secret.clone());
                state.running = Some(running);
                state.retry_at = None;
                Ok(secret)
            }
            Err(e) => {
                fail(state, now);
                Err(e)
            }
        }
    }

    async fn spawn(&self, secret: Option<Secret>, now: Instant) -> Result<Running, Error> {
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, self.held.load(Ordering::Relaxed)))
            .or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))?
            .local_addr()?
            .port();
        let secret = match secret {
            Some(secret) => secret,
            None => {
                let mut bytes = [0u8; 16];
                getrandom::fill(&mut bytes).map_err(io::Error::other)?;
                Secret::new(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
            }
        };
        let state = self.dir.join(&self.spec.name);
        create_private_dir(&state)?;
        let config = state.join(format!("{}.conf", self.spec.name));
        write_private(&config, &(self.spec.config)(port, &secret))?;
        let mut run = (self.spec.command)(port, &config);
        run.dir = state;
        run.memory = None;
        if let Access::Confined { write, .. } = &mut run.access {
            write.push(self.downloads.clone());
        }
        let child = match process::spawn(&run) {
            Ok(child) => child,
            Err(e) => {
                _ = fs::remove_file(&config);
                return Err(e.into());
            }
        };
        let mut running = Running {
            child,
            port,
            secret,
            config,
            record: self.dir.join(format!("{}.pid", self.spec.name)),
            started: now,
        };
        record(&running)?;
        let deadline = Instant::now() + READY_TIMEOUT;
        let mut relaunches = 0;
        loop {
            if let Some(status) = running.child.try_wait()? {
                if !status.success() || relaunches == RELAUNCHES {
                    return Err(Error::Exited(self.spec.name.clone(), status));
                }
                relaunches += 1;
                running.child.kill();
                running.child = process::spawn(&run)?;
                record(&running)?;
            }
            if TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.is_ok() {
                return Ok(running);
            }
            if Instant::now() >= deadline {
                return Err(Error::NotReady(self.spec.name.clone()));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

fn record(running: &Running) -> io::Result<()> {
    if let Some(pid) = running.child.id()
        && let Some(identity) = identity(&mut System::new().map_err(io::Error::other)?, pid)
    {
        fs::write(&running.record, format!("{pid} {identity}"))?;
    }
    Ok(())
}

fn reap(state: &mut State, now: Instant) {
    let Some(running) = &mut state.running else {
        return;
    };
    if matches!(running.child.try_wait(), Ok(None)) {
        return;
    }
    if now - running.started >= BACKOFF_MAX {
        state.failures = 0;
    }
    state.running = None;
    fail(state, now);
}

fn fail(state: &mut State, now: Instant) {
    state.failures += 1;
    let backoff = Duration::from_secs(1 << (state.failures - 1).min(6)).min(BACKOFF_MAX);
    state.retry_at = Some(now + backoff);
}

fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(contents.as_bytes())
}

#[cfg(test)]
mod tests;
