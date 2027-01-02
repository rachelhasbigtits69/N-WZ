//! The `run.spawn` import: runs an owner-approved tool with an argument list, never a shell, clean environment,
//! Landlock on Linux. `spawn`: file handles become paths; `inside`: refuses arguments pointing outside the plugin's
//! folders; `percent`, `counting`: progress reporting.

use std::ffi::OsString;
use std::future::{Future, poll_fn};
use std::path::{Component, Path, PathBuf};
use std::pin::pin;
use std::time::Duration;

use regex::Regex;
use rmlx_plugin_api::host::fs::{Folder, Mode};
use rmlx_plugin_api::host::run::{self, Arg, Output};
use rmlx_plugin_api::host::types::{Error, ErrorKind, ProgressSpec};
use rmlx_tools::process::{self, Access, Run};
use rmlx_types::TaskCtx;

use super::{State, error, failed, refused};

const POLL: Duration = Duration::from_millis(500);
const STDERR: usize = 64 << 10;

impl run::Host for State {
    async fn spawn(
        &mut self,
        tool: String,
        args: Vec<Arg>,
        progress: ProgressSpec,
        timeout_ms: Option<u32>,
    ) -> wasmtime::Result<Result<Output, Error>> {
        Ok(self.spawn(&tool, args, progress, timeout_ms).await)
    }
}

impl State {
    async fn spawn(
        &mut self,
        tool: &str,
        args: Vec<Arg>,
        progress: ProgressSpec,
        timeout_ms: Option<u32>,
    ) -> Result<Output, Error> {
        if !self.plugin.grants.run(tool) {
            return Err(refused(format!("run:{tool} is not granted")));
        }
        let program = self.plugin.tools.find(tool).ok_or_else(|| {
            let mut missing = error(ErrorKind::NotFound, "plugin_tool_missing", format!("{tool} is not installed"));
            missing.args.push(("tool".into(), tool.into()));
            missing
        })?;
        let folders: Vec<PathBuf> =
            [Folder::Task, Folder::PluginData].into_iter().filter_map(|folder| self.root(folder).ok()).collect();
        let (mut words, mut read, mut write) = (Vec::<OsString>::new(), Vec::new(), folders.clone());
        for arg in args {
            match arg {
                Arg::Text(text) => {
                    inside(&text, &folders)?;
                    words.push(text.into());
                }
                Arg::File(handle) => {
                    let open = self.files.get(handle)?;
                    let path = open.path.clone();
                    if open.mode == Mode::Read { &mut read } else { &mut write }.push(path.clone());
                    words.push(path.into());
                }
            }
        }
        let dir = match folders.first() {
            Some(dir) => dir.clone(),
            None => {
                let data = std::path::absolute(&self.plugin.data).map_err(|e| failed(e.to_string()))?;
                std::fs::create_dir_all(&data).map_err(|e| failed(e.to_string()))?;
                data
            }
        };
        let pattern = match &progress {
            ProgressSpec::Pattern(pattern) => {
                Some(Regex::new(pattern).map_err(|e| failed(format!("progress pattern: {e}")))?)
            }
            _ => None,
        };
        let outputs = write.iter().filter(|path| !path.is_dir()).cloned().collect::<Vec<_>>();
        let run = Run {
            args: words,
            output: if matches!(progress, ProgressSpec::Percent) {
                process::Output::Percent
            } else {
                process::Output::Lines
            },
            stderr: STDERR,
            timeout: Some(timeout_ms.map_or(process::TOOL_LIMIT, |ms| Duration::from_millis(ms.into()))),
            access: Access::Confined { read, write },
            ..Run::new(program, dir)
        };
        let (ctx, cap) = (self.task.clone(), self.plugin.limits.response);
        let (mut stdout, mut over) = (Vec::new(), false);
        let on_output = |piece: &str| {
            if stdout.len() + piece.len() < cap {
                stdout.extend_from_slice(piece.as_bytes());
                stdout.push(b'\n');
            } else {
                over = true;
            }
            let percent = match (&progress, &pattern) {
                (ProgressSpec::Percent, _) => percent(piece),
                (_, Some(pattern)) => pattern.captures(piece).and_then(|c| c.get(1)?.as_str().trim().parse().ok()),
                _ => None,
            };
            if let (Some(percent), Some(ctx)) = (percent, &ctx) {
                let total = ctx.progress.snapshot().total;
                ctx.progress.set_done((total as f64 * percent.clamp(0.0, 100.0) / 100.0) as u64);
            }
        };
        let ran = process::run(run, on_output);
        let finished = match (&progress, &ctx) {
            (ProgressSpec::Bytes(total), Some(ctx)) => counting(ran, ctx, *total, &outputs).await,
            _ => ran.await,
        };
        let finished = finished.map_err(|e| match e {
            process::Error::Timeout(_) => error(ErrorKind::Timeout, "plugin_failed", e.to_string()),
            process::Error::Io(e) => failed(format!("{tool}: {e}")),
        })?;
        if over {
            return Err(error(ErrorKind::TooLarge, "plugin_failed", format!("{tool} printed over {cap} bytes")));
        }
        let code = finished.status.code().unwrap_or(-1);
        Ok(Output { code, stdout, stderr: finished.stderr.into_bytes() })
    }
}

fn inside(text: &str, folders: &[PathBuf]) -> Result<(), Error> {
    for word in [Some(text), text.split_once('=').map(|(_, value)| value)].into_iter().flatten() {
        let path = Path::new(word);
        let climbs = path.components().any(|part| part == Component::ParentDir);
        let rooted = path.has_root() || path.is_absolute();
        if climbs || rooted && !folders.iter().any(|folder| path.starts_with(folder)) {
            return Err(refused(format!("the argument {text:?} names a path outside the plugin's folders")));
        }
    }
    Ok(())
}

fn percent(piece: &str) -> Option<f64> {
    let before = &piece[..piece.rfind('%')?];
    let start = before.rfind(|c: char| !(c.is_ascii_digit() || c == '.')).map_or(0, |i| i + 1);
    before[start..].parse().ok()
}

async fn counting<T>(ran: impl Future<Output = T>, ctx: &TaskCtx, total: u64, outputs: &[PathBuf]) -> T {
    ctx.progress.set_total(total);
    let watch = async {
        loop {
            tokio::time::sleep(POLL).await;
            let done = outputs.iter().filter_map(|path| std::fs::metadata(path).ok()).map(|meta| meta.len()).sum();
            ctx.progress.set_done(done);
        }
    };
    let (mut ran, mut watch) = (pin!(ran), pin!(watch));
    poll_fn(|cx| {
        let _ = watch.as_mut().poll(cx);
        ran.as_mut().poll(cx)
    })
    .await
}
