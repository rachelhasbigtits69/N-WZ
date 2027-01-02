//! Runs ffmpeg and ffprobe; inputs are limited to file and pipe protocols, piped ones to pipe only, since they come
//! from strangers. `Ffmpeg::run`: a task `Job`; `argv`: its arguments; `probe`, `probe_bytes`: ffprobe JSON;
//! `keyframes`: a video's, read packet by packet from the whole file; `piped`: a run fed from a stream; `version`: the
//! engine label.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use rmlx_tools::Host;
use rmlx_tools::process::{self, Run};
use rmlx_types::{ByteStream, Settings, TaskCtx, TaskError};
use tokio::sync::OnceCell;

use super::cores;
use super::keyframes::{Keyframes, Mark};
use super::progress::{Meter, Tracker};

const WHITELIST: [&str; 2] = ["-protocol_whitelist", "file,pipe"];
const PIPE_ONLY: [&str; 2] = ["-protocol_whitelist", "pipe"];
const PROBE_LIMIT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
pub(crate) struct Job {
    pub args: Vec<OsString>,
    pub dir: PathBuf,
    pub timeout: Option<Duration>,
    pub meter: Option<(Meter, u64)>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Ffmpeg {
    ffmpeg: Option<PathBuf>,
    ffprobe: Option<PathBuf>,
    version: Arc<OnceCell<String>>,
}

impl Ffmpeg {
    pub(crate) fn new(host: &Host) -> Self {
        Self { ffmpeg: host.tools.find("ffmpeg"), ffprobe: host.tools.find("ffprobe"), version: Arc::default() }
    }

    pub(crate) fn argv(job: &Job, threads: usize) -> Vec<OsString> {
        let mut argv: Vec<OsString> = ["-hide_banner", "-loglevel", "error"].map(OsString::from).into();
        if job.meter.is_some() {
            argv.extend(["-progress", "pipe:1"].map(OsString::from));
        }
        let last = job.args.len().saturating_sub(1);
        for (i, arg) in job.args.iter().enumerate() {
            if arg == "-i" {
                argv.extend(WHITELIST.map(OsString::from));
            }
            if i == last {
                argv.extend(["-threads".into(), threads.to_string().into()]);
            }
            argv.push(arg.clone());
        }
        argv
    }

    pub(crate) async fn run(&self, job: Job, ctx: &TaskCtx) -> Result<(), TaskError> {
        let program = self.ffmpeg.as_ref().ok_or_else(|| missing("ffmpeg"))?;
        let cpu = cores::layout(ctx.settings.as_ref());
        let args = Self::argv(&job, cpu.cpus.len().max(1));
        let run = Run { args, timeout: job.timeout.or(Some(process::TOOL_LIMIT)), cpu, ..Run::new(program, &job.dir) };
        let (start, progress) = (Instant::now(), &ctx.progress);
        let mut meter = job.meter.map(|(meter, before)| (Tracker::new(meter), before));
        let on_line = |line: &str| {
            let Some((tracker, before)) = meter.as_mut() else { return };
            if let Some(done) = tracker.line(line) {
                progress.set_done(*before + done);
                let secs = start.elapsed().as_secs_f64();
                if secs > 0.0 {
                    progress.set_speed((done as f64 / secs) as u64);
                }
            }
        };
        let finished = ctx.cancel.run_until_cancelled(process::run(run, on_line)).await.ok_or(TaskError::Cancelled)?;
        match finished {
            Ok(done) if done.status.success() => Ok(()),
            Ok(done) => Err(failed(format!("{}: {}", done.status, done.stderr.trim()))),
            Err(e) => Err(failed(e.to_string())),
        }
    }

    pub(crate) async fn probe(&self, file: &Path) -> Result<Option<String>, TaskError> {
        let program = self.ffprobe.as_ref().ok_or_else(|| missing("ffprobe"))?;
        let file = std::path::absolute(file).map_err(|e| failed(e.to_string()))?;
        let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error"].map(OsString::from).into();
        args.extend(WHITELIST.map(OsString::from));
        args.extend(["-print_format", "json", "-show_format", "-show_streams"].map(OsString::from));
        args.push(file.into_os_string());
        let mut json = String::new();
        let run = Run { args, timeout: Some(PROBE_LIMIT), ..Run::new(program, dir) };
        match process::run(run, |line| {
            json.push_str(line);
            json.push('\n');
        })
        .await
        {
            Ok(done) if done.status.success() => Ok(Some(json)),
            Ok(done) => {
                tracing::warn!(stderr = done.stderr.trim(), "ffprobe failed");
                Ok(None)
            }
            Err(process::Error::Timeout(limit)) => {
                tracing::warn!(?limit, "ffprobe ran too long");
                Ok(None)
            }
            Err(e) => Err(failed(e.to_string())),
        }
    }

    pub(crate) async fn keyframes(&self, file: &Path, ctx: &TaskCtx) -> Result<Vec<Mark>, TaskError> {
        let program = self.ffprobe.as_ref().ok_or_else(|| missing("ffprobe"))?;
        let file = std::path::absolute(file).map_err(|e| failed(e.to_string()))?;
        let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error"].map(OsString::from).into();
        args.extend(WHITELIST.map(OsString::from));
        args.extend(["-fflags", "+genpts", "-select_streams", "V:0", "-show_packets"].map(OsString::from));
        args.extend(["-show_entries", "packet=pts_time,pos,flags"].map(OsString::from));
        args.extend(["-print_format", "csv=p=0"].map(OsString::from));
        args.push(file.into_os_string());
        let mut keyframes = Keyframes::default();
        let run = Run { args, cpu: cores::layout(ctx.settings.as_ref()), ..Run::new(program, dir) };
        let listing = process::run(run, |line| keyframes.line(line));
        let done = ctx.cancel.run_until_cancelled(listing).await.ok_or(TaskError::Cancelled)?;
        match done {
            Ok(done) if done.status.success() => return Ok(keyframes.marks()),
            Ok(done) => tracing::warn!(stderr = done.stderr.trim(), "ffprobe couldn't list the keyframes"),
            Err(e) => tracing::warn!(%e, "ffprobe couldn't list the keyframes"),
        }
        Ok(Vec::new())
    }

    pub(crate) async fn piped(
        &self,
        args: Vec<OsString>,
        input: ByteStream,
        dir: &Path,
        settings: &dyn Settings,
        on_line: impl FnMut(&str) + Send,
    ) -> Result<(), TaskError> {
        let program = self.ffmpeg.as_ref().ok_or_else(|| missing("ffmpeg"))?;
        let cpu = cores::service_cpus(settings);
        let run = Run { args: piped_argv(&args), cpu, ..Run::new(program, dir) };
        match process::run_fed(run, input, on_line).await {
            Ok(done) if done.status.success() => Ok(()),
            Ok(done) => Err(failed(format!("{}: {}", done.status, done.stderr.trim()))),
            Err(e) => Err(failed(e.to_string())),
        }
    }

    pub(crate) async fn probe_bytes(
        &self,
        head: Bytes,
        dir: &Path,
        settings: &dyn Settings,
    ) -> Result<Option<String>, TaskError> {
        let program = self.ffprobe.as_ref().ok_or_else(|| missing("ffprobe"))?;
        let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error"].map(OsString::from).into();
        args.extend(PIPE_ONLY.map(OsString::from));
        args.extend(["-print_format", "json", "-show_streams"].map(OsString::from));
        args.push("pipe:0".into());
        let mut json = String::new();
        let run = Run {
            args,
            stdin: head.to_vec(),
            cpu: cores::service_cpus(settings),
            timeout: Some(PROBE_LIMIT),
            ..Run::new(program, dir)
        };
        match process::run(run, |line| {
            json.push_str(line);
            json.push('\n');
        })
        .await
        {
            Ok(done) if done.status.success() => Ok(Some(json)),
            Ok(done) => {
                tracing::warn!(stderr = done.stderr.trim(), "ffprobe failed");
                Ok(None)
            }
            Err(process::Error::Timeout(limit)) => {
                tracing::warn!(?limit, "ffprobe ran too long");
                Ok(None)
            }
            Err(e) => Err(failed(e.to_string())),
        }
    }

    pub(crate) async fn version(&self, dir: &Path) -> String {
        let read = async {
            let program = self.ffmpeg.as_ref()?;
            let mut first = None;
            let run = Run { args: vec!["-version".into()], timeout: Some(PROBE_LIMIT), ..Run::new(program, dir) };
            process::run(run, |line| {
                first.get_or_insert_with(|| line.to_owned());
            })
            .await
            .ok()?;
            let version = first?.split_whitespace().nth(2)?.to_owned();
            Some(format!("ffmpeg v{version}"))
        };
        self.version.get_or_init(|| async { read.await.unwrap_or_else(|| "ffmpeg".to_owned()) }).await.clone()
    }
}

fn piped_argv(args: &[OsString]) -> Vec<OsString> {
    let mut argv: Vec<OsString> = ["-hide_banner", "-loglevel", "error"].map(OsString::from).into();
    let last = args.len().saturating_sub(1);
    for (i, arg) in args.iter().enumerate() {
        if arg == "-i" {
            argv.extend(PIPE_ONLY.map(OsString::from));
        }
        if i == last {
            argv.extend(["-threads".into(), "1".into()]);
        }
        argv.push(arg.clone());
    }
    argv
}

fn missing(tool: &str) -> TaskError {
    TaskError::with_args("media.tool_missing", &[("tool", tool)], format!("{tool} isn't installed"))
}

fn failed(detail: String) -> TaskError {
    TaskError::failed("media.ffmpeg_failed", detail)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::{Ffmpeg, Job, Meter, piped_argv};

    #[test]
    fn inputs_are_guarded_and_threads_precede_the_output() {
        let job = Job {
            args: ["-ss", "5", "-i", "/t/a.mkv", "-frames:v", "1", "/t/out.jpg"].map(Into::into).into(),
            meter: Some((Meter::default(), 0)),
            ..Job::default()
        };
        let argv: Vec<_> = Ffmpeg::argv(&job, 2).into_iter().map(|a| a.into_string().unwrap()).collect();
        assert_eq!(
            argv.join(" "),
            "-hide_banner -loglevel error -progress pipe:1 -ss 5 -protocol_whitelist file,pipe -i /t/a.mkv \
             -frames:v 1 -threads 2 /t/out.jpg"
        );
    }

    #[test]
    fn piped_inputs_allow_only_the_pipe_protocol() {
        let args: Vec<OsString> =
            ["-i", "pipe:0", "-vn", "-an", "-map", "0:s:0", "-f", "webvtt", "-flush_packets", "1", "pipe:1"]
                .map(Into::into)
                .into();
        let argv: Vec<_> = piped_argv(&args).into_iter().map(|a| a.into_string().unwrap()).collect();
        assert_eq!(
            argv.join(" "),
            "-hide_banner -loglevel error -protocol_whitelist pipe -i pipe:0 -vn -an -map 0:s:0 -f webvtt \
             -flush_packets 1 -threads 1 pipe:1"
        );
        assert!(argv.iter().all(|arg| !arg.contains("file")), "no argument may reach the file protocol");
    }
}
