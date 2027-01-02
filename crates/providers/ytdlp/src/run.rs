//! One run of the `yt-dlp` program: an argument list, never a shell, options on stdin, and dropping the run kills its
//! whole process tree. `Tool::run`: runs it, handing stdout lines to a callback; `failed`: its error as shown.

use std::path::PathBuf;

use rmlx_tools::process::{self, Access, Run};
use rmlx_types::{TaskCtx, TaskError};

const ALWAYS: [&str; 8] = [
    "--ignore-config",
    "--encoding=utf-8",
    "--no-cache-dir",
    "--config-locations=-",
    "--retry-sleep=3",
    "--retry-sleep=fragment:3",
    "--retry-sleep=file_access:3",
    "--retry-sleep=extractor:3",
];

#[derive(Debug, Clone)]
pub(crate) struct Tool {
    pub program: PathBuf,
    pub ffmpeg: Option<PathBuf>,
}

#[derive(Debug)]
pub(crate) struct Ran {
    pub error: Option<String>,
}

impl Tool {
    pub async fn run(
        &self,
        ctx: &TaskCtx,
        config: String,
        args: Vec<String>,
        url: &str,
        on_line: impl FnMut(&str) + Send,
    ) -> Result<Ran, TaskError> {
        let mut all: Vec<String> = ALWAYS.iter().map(|s| (*s).to_owned()).collect();
        let mut read = Vec::new();
        if let Some(ffmpeg) = &self.ffmpeg {
            all.push(format!("--ffmpeg-location={}", ffmpeg.display()));
            read.extend(ffmpeg.parent().map(PathBuf::from));
        }
        all.extend(args);
        all.extend(["--".to_owned(), url.to_owned()]);
        let run = Run {
            args: all.into_iter().map(Into::into).collect(),
            stdin: config.into_bytes(),
            env: vec![("PYTHONIOENCODING".into(), "utf-8".into())],
            access: Access::Confined { read, write: Vec::new() },
            ..Run::new(&self.program, &ctx.folder)
        };
        let finished = ctx
            .cancel
            .run_until_cancelled(process::run(run, on_line))
            .await
            .ok_or(TaskError::Cancelled)?
            .map_err(|e| failed(&e.to_string()))?;
        let error = (!finished.status.success()).then(|| {
            let mut lines = finished.stderr.lines().map(str::trim).filter(|l| !l.is_empty());
            let last = lines.clone().rev().find(|l| l.starts_with("ERROR:")).or_else(|| lines.next_back());
            last.map_or_else(|| format!("yt-dlp ended with {}", finished.status), str::to_owned)
        });
        Ok(Ran { error })
    }
}

pub(crate) fn failed(error: &str) -> TaskError {
    TaskError::with_args("dl_ytdlp.failed", &[("error", error)], error)
}
