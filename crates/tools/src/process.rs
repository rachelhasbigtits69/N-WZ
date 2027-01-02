//! The one runner for every child process: argument lists only, clean environment, whole tree killed on cancel,
//! timeout or drop, confined by default. `Run`, `Access`, `Output`: describe it; `run`, `run_fed`: run to completion;
//! `spawn`, `Child`: daemons. Pass passwords on stdin, never arguments.

mod confine;
mod env;
mod output;
mod tree;

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use futures_util::StreamExt;
use rmlx_types::ByteStream;
use tokio::io::AsyncWriteExt;

pub use confine::harden_self;

use crate::cpu::CpuLimit;

pub const STDERR_TAIL: usize = 4096;

pub const TOOL_LIMIT: Duration = Duration::from_secs(48 * 60 * 60);

fn tool_memory() -> u64 {
    static MEMORY: OnceLock<u64> = OnceLock::new();
    *MEMORY.get_or_init(|| crate::cpu::memory_limit().unwrap_or_else(crate::throttle::machine_memory).max(4 << 30))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Output {
    #[default]
    Lines,
    Percent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    Confined { read: Vec<PathBuf>, write: Vec<PathBuf> },
    Owner,
}

impl Default for Access {
    fn default() -> Self {
        Self::Confined { read: Vec::new(), write: Vec::new() }
    }
}

#[derive(Debug, Clone)]
pub struct Run {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub dir: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    pub stdin: Vec<u8>,
    pub output: Output,
    pub stderr: usize,
    pub timeout: Option<Duration>,
    pub cpu: CpuLimit,
    pub memory: Option<u64>,
    pub access: Access,
}

impl Run {
    #[must_use]
    pub fn new(program: impl Into<PathBuf>, dir: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            dir: dir.into(),
            env: Vec::new(),
            stdin: Vec::new(),
            output: Output::Lines,
            stderr: STDERR_TAIL,
            timeout: Some(TOOL_LIMIT),
            cpu: CpuLimit::default(),
            memory: Some(tool_memory()),
            access: Access::default(),
        }
    }
}

#[derive(Debug)]
pub struct Finished {
    pub status: ExitStatus,
    pub stderr: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("the tool ran past its {0:?} limit and was killed")]
    Timeout(Duration),
}

pub async fn run(mut run: Run, on_output: impl FnMut(&str) + Send) -> Result<Finished, Error> {
    let feed = Feed::Bytes(std::mem::take(&mut run.stdin));
    Box::pin(drive(run, feed, on_output)).await
}

pub async fn run_fed(run: Run, input: ByteStream, on_output: impl FnMut(&str) + Send) -> Result<Finished, Error> {
    Box::pin(drive(run, Feed::Stream(input), on_output)).await
}

enum Feed {
    Bytes(Vec<u8>),
    Stream(ByteStream),
}

async fn drive(run: Run, feed: Feed, mut on_output: impl FnMut(&str) + Send) -> Result<Finished, Error> {
    let stdin = match &feed {
        Feed::Bytes(bytes) => !bytes.is_empty(),
        Feed::Stream(_) => true,
    };
    let mut child = start(&run, true, stdin)?;
    let (stdin, stdout, stderr) = (child.inner.stdin.take(), child.inner.stdout.take(), child.inner.stderr.take());
    let Child { inner, tree } = &mut child;
    let work = async {
        let mut input_err = None;
        let failed = tokio::sync::Notify::new();
        let feed = async {
            let Some(mut pipe) = stdin else { return };
            match feed {
                Feed::Bytes(bytes) => {
                    _ = pipe.write_all(&bytes).await;
                }
                Feed::Stream(mut stream) => {
                    while let Some(item) = stream.next().await {
                        match item {
                            Ok(bytes) => {
                                if pipe.write_all(&bytes).await.is_err() {
                                    break;
                                }
                            }
                            Err(e) => {
                                input_err = Some(e.to_string());
                                failed.notify_one();
                                break;
                            }
                        }
                    }
                }
            }
        };
        let wait = async {
            let status = tokio::select! {
                status = inner.wait() => status,
                () = failed.notified() => {
                    tree.kill();
                    inner.wait().await
                }
            };
            tree.kill();
            status
        };
        let ((), read, stderr, status) = tokio::join!(
            feed,
            output::split(stdout, run.output, &mut on_output),
            output::tail(stderr, run.stderr),
            wait
        );
        read?;
        if let Some(e) = input_err {
            return Err(Error::Io(io::Error::other(format!("the input failed: {e}"))));
        }
        Ok::<_, Error>(Finished { status: status?, stderr: stderr? })
    };
    let work = Box::pin(work);
    match run.timeout {
        None => Ok(work.await?),
        Some(limit) => Ok(tokio::time::timeout(limit, work).await.map_err(|_| Error::Timeout(limit))??),
    }
}

pub fn spawn(run: &Run) -> io::Result<Child> {
    start(run, false, false)
}

#[derive(Debug)]
pub struct Child {
    inner: tokio::process::Child,
    tree: tree::Tree,
}

impl Child {
    #[must_use]
    pub fn id(&self) -> Option<u32> {
        self.inner.id()
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.inner.try_wait()
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.inner.wait().await
    }

    pub fn kill(&mut self) {
        self.tree.kill();
        _ = self.inner.start_kill();
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.kill();
    }
}

fn start(run: &Run, piped: bool, stdin: bool) -> io::Result<Child> {
    let pipe = |on: bool| if on { Stdio::piped() } else { Stdio::null() };
    let (program, args) = command_line(run);
    let mut command = tokio::process::Command::new(program);
    command
        .args(&args)
        .current_dir(&run.dir)
        .env_clear()
        .envs(env::clean(run))
        .stdin(pipe(piped && stdin))
        .stdout(pipe(piped))
        .stderr(pipe(piped))
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let name = run.program.file_name().unwrap_or(run.program.as_os_str()).to_string_lossy();
    let inner = confine::spawn(&mut command, run).map_err(|e| io::Error::new(e.kind(), format!("{name}: {e}")))?;
    let tree = tree::Tree::new(&inner, &run.cpu)?;
    confine::limit(&inner, run)?;
    Ok(Child { inner, tree })
}

fn command_line(run: &Run) -> (&Path, Vec<OsString>) {
    if let Some(cap) = run.cpu.cap.as_ref().filter(|_| cfg!(target_os = "linux")) {
        let fg = cap.foreground.then(|| "-f".into());
        let head = ["-l".into(), cap.percent.to_string().into(), "--".into(), run.program.clone().into()];
        return (&cap.cpulimit, fg.into_iter().chain(head).chain(run.args.iter().cloned()).collect());
    }
    (run.program.as_path(), run.args.clone())
}

#[cfg(test)]
mod tests;
