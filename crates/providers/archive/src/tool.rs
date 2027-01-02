//! The 7z tool for formats the built-in reader lacks, fallback and compression, and HatchZip for extracting in place;
//! passwords go on stdin, never the command line. `SevenZ::run`: one cancellable run; `refused`: error from output;
//! `banner`: version; `cpu_limit`; `arg`: absolute paths so names aren't read as switches; `stdin`: password input.

mod compress;
mod extract;
mod hatchzip;
mod list;
mod progress;

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rmlx_tools::Host;
use rmlx_tools::cpu::{self, CpuLimit};
use rmlx_tools::process::{self, Output, Run};
use rmlx_types::{OptionValue, Provider, Settings, TaskCtx, TaskError};

use crate::{failed, wrong_password};
pub(crate) use hatchzip::HatchZip;
use progress::Tracker;

const KEEP: usize = 30;

#[derive(Debug, Default)]
pub(crate) struct SevenZ {
    program: Option<PathBuf>,
    version: OnceLock<String>,
}

impl Provider for SevenZ {
    fn id(&self) -> &str {
        "7z"
    }

    fn requires(&self) -> &[&str] {
        &["7z"]
    }
}

struct Call {
    args: Vec<OsString>,
    stdin: Vec<u8>,
    progress: Option<u64>,
}

impl SevenZ {
    pub(crate) fn new(host: &Host) -> Self {
        Self::at(host.tools.find("7z"))
    }

    pub(crate) fn at(program: Option<PathBuf>) -> Self {
        Self { program, version: OnceLock::new() }
    }

    async fn run(&self, call: Call, ctx: &TaskCtx) -> Result<Vec<String>, TaskError> {
        let program =
            self.program.as_ref().ok_or_else(|| TaskError::failed("archive.tool_missing", "7z isn't installed"))?;
        let dir = std::path::absolute(&ctx.folder).map_err(failed)?;
        let output = if call.progress.is_some() { Output::Percent } else { Output::Lines };
        let run = Run {
            args: call.args,
            stdin: call.stdin,
            output,
            cpu: cpu_limit(&*ctx.settings),
            ..Run::new(program, dir)
        };
        let (mut kept, mut tracker) = (VecDeque::new(), call.progress.map(Tracker::new));
        if let Some(version) = self.version.get() {
            ctx.progress.update_detail(|d| d.engine = format!("7z v{version}"));
        }
        let on_output = |piece: &str| {
            if let Some(tracker) = tracker.as_mut() {
                if let Some(bytes) = tracker.piece(piece) {
                    ctx.progress.advance(bytes);
                    return;
                }
                if kept.len() == KEEP {
                    kept.pop_front();
                }
            }
            if self.version.get().is_none()
                && let Some(version) = banner(piece)
            {
                ctx.progress.update_detail(|d| d.engine = format!("7z v{version}"));
                _ = self.version.set(version);
            }
            kept.push_back(piece.to_owned());
        };
        let finished =
            ctx.cancel.run_until_cancelled(process::run(run, on_output)).await.ok_or(TaskError::Cancelled)?;
        let kept: Vec<String> = kept.into();
        match finished {
            Ok(done) if done.status.success() => Ok(kept),
            Ok(done) => Err(refused(&kept, &format!("{}: {}", done.status, done.stderr.trim()))),
            Err(e) => Err(failed(e)),
        }
    }
}

fn refused(kept: &[String], status: &str) -> TaskError {
    let said = |text: &str| kept.iter().any(|line| line.contains(text));
    let detail = format!(
        "{status}; {}",
        kept.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" | ")
    );
    if said("Wrong password") || said("Enter password") && said("Break signaled") {
        return wrong_password(detail);
    }
    failed(detail)
}

fn banner(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("7-Zip")?;
    rest.split_whitespace().find(|t| t.starts_with(|c: char| c.is_ascii_digit()) && t.contains('.')).map(str::to_owned)
}

fn cpu_limit(settings: &dyn Settings) -> CpuLimit {
    let spec = match settings.get("FFMPEG_CORES") {
        Some(OptionValue::Str(spec)) => spec,
        Some(OptionValue::Int(n)) => n.to_string(),
        _ => "auto".to_owned(),
    };
    CpuLimit { cpus: cpu::ffmpeg(&spec, &cpu::allowed()), nice: 0, cap: None }
}

fn arg(ctx: &TaskCtx, path: &Path) -> Result<OsString, TaskError> {
    Ok(std::path::absolute(ctx.folder.join(path)).map_err(failed)?.into_os_string())
}

fn stdin(password: Option<&rmlx_types::Secret>, times: usize) -> Vec<u8> {
    password.map(|p| format!("{}\n", p.expose()).repeat(times).into_bytes()).unwrap_or_default()
}

#[cfg(test)]
mod tests;
