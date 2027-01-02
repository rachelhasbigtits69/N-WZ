//! Runs `rclone` and follows its `-P` stats. `parse`, `bytes`: read `Transferred:` lines in binary units; `run`: kills
//! the process tree on drop; `transfer`: turns stats into task progress; `failed`: rclone's error.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use rmlx_tools::process::{self, Access, Run};
use rmlx_types::{TaskCtx, TaskError};

static TRANSFERRED: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"Transferred:\s+([\d.]+\s*\w+)\s+/\s+([\d.]+\s*\w+),\s+([\d.]+%)\s*,\s+([\d.]+\s*\w+/s),\s+ETA\s+([\dwdhms]+)",
    )
    .ok()
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stats {
    pub done: u64,
    pub total: u64,
    pub speed: u64,
}

#[must_use]
pub(crate) fn parse(line: &str) -> Option<Stats> {
    let found = TRANSFERRED.as_ref()?.captures(line)?;
    let size = |i: usize| bytes(found.get(i)?.as_str());
    Some(Stats { done: size(1)?, total: size(2)?, speed: bytes(found.get(4)?.as_str().trim_end_matches("/s"))? })
}

fn bytes(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let power = match unit.trim().chars().next().map(|c| c.to_ascii_uppercase()) {
        None | Some('B') => 0,
        Some('K') => 1,
        Some('M') => 2,
        Some('G') => 3,
        Some('T') => 4,
        Some('P') => 5,
        Some('E') => 6,
        Some(_) => return None,
    };
    let value = number.parse::<f64>().ok()? * 1024f64.powi(power);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some(value.round() as u64)
}

#[derive(Debug, Clone)]
pub(crate) struct Ran {
    pub ok: bool,
    pub stderr: String,
}

pub(crate) async fn run(
    program: &Path,
    ctx: &TaskCtx,
    config: &Path,
    args: Vec<String>,
    on_line: impl FnMut(&str) + Send,
) -> Result<Ran, TaskError> {
    let run = Run {
        args: args.into_iter().map(Into::into).collect(),
        access: Access::Confined { read: vec![PathBuf::from(config)], write: Vec::new() },
        ..Run::new(program, &ctx.folder)
    };
    let finished = ctx
        .cancel
        .run_until_cancelled(process::run(run, on_line))
        .await
        .ok_or(TaskError::Cancelled)?
        .map_err(|e| failed(&e.to_string()))?;
    Ok(Ran { ok: finished.status.success(), stderr: finished.stderr.trim().to_owned() })
}

pub(crate) async fn transfer(
    program: &Path,
    ctx: &TaskCtx,
    config: &Path,
    args: Vec<String>,
) -> Result<Ran, TaskError> {
    let progress = &ctx.progress;
    run(program, ctx, config, args, |line| {
        if let Some(stats) = parse(line) {
            if stats.total > 0 {
                progress.set_total(stats.total);
                progress.set_done(stats.done.min(stats.total));
            }
            progress.set_speed(stats.speed);
        }
    })
    .await
}

#[must_use]
pub(crate) fn failed(error: &str) -> TaskError {
    TaskError::with_args("dl_rclone.failed", &[("error", error)], error)
}

#[cfg(test)]
mod tests {
    use super::{Stats, parse};

    #[test]
    fn the_bytes_line_of_a_recorded_block_parses() {
        let block = [
            "Transferred:   \t   12.500 MiB / 100 MiB, 13%, 2.500 MiB/s, ETA 35s",
            "Transferred:            0 / 1, 0%",
            "Elapsed time:         5.0s",
            "Transferring:",
            " *                                   clip.mp4: 12% /100Mi, 2.500Mi/s, 35s",
        ];
        let parsed: Vec<_> = block.iter().filter_map(|line| parse(line)).collect();
        let mib = 1024 * 1024;
        assert_eq!(parsed, [Stats { done: 12 * mib + mib / 2, total: 100 * mib, speed: 2 * mib + mib / 2 }]);
        assert_eq!(parse("Transferred: 0 B / 0 B, -, 0 B/s, ETA -"), None);
        assert_eq!(
            parse("Transferred:   1.234k / 10 kBytes, 12%, 512 Bytes/s, ETA 1h2m3s"),
            Some(Stats { done: 1264, total: 10240, speed: 512 })
        );
    }
}
