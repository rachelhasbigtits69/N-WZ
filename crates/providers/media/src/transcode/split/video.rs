//! Splits a video at keyframes into playable `<base>.partNNN<ext>` files that repeat and lose nothing. `run`: plans the
//! cuts and has one ffmpeg run write all parts, again without `-map 0` after an error or with a lower budget when a part
//! is too large; `write`: that run, counting the bytes in its parts as progress; `sizes`: of the parts that exist;
//! `args`: its arguments; `cleanup`: removes parts. A file that already has a part's name is never touched.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rmlx_types::{FileEntry, StepId, TaskCtx, TaskError};

use super::plan;
use crate::ffmpeg::Job;
use crate::transcode::{Media, arg, failed, split_name};

pub(in crate::transcode) async fn run(
    media: &Media,
    file: &FileEntry,
    part_size: u64,
    max_size: u64,
    ctx: &TaskCtx,
) -> Result<Vec<FileEntry>, TaskError> {
    let before = ctx.progress.snapshot().done;
    let meter = media.meter(ctx, &file.path).await;
    let (size, duration) = (meter.size.unwrap_or(0), meter.duration.map_or(0.0, |d| d.as_secs_f64()));
    let marks = media.ffmpeg.keyframes(&ctx.folder.join(&file.path), ctx).await?;
    let (stem, ext) = split_name(&file.path);
    let (mut budget, mut all_streams) = (plan::budget(part_size), true);
    while budget >= plan::HEADROOM {
        let mut cuts = plan::cuts(&marks, size, budget);
        if cuts.is_empty() {
            cuts = plan::even_cuts(duration, size, budget);
        }
        let name = |i| file.path.with_file_name(format!("{stem}.part{i:03}{ext}"));
        let parts: Vec<_> = (1..=cuts.len() + 1).map(name).collect();
        if cuts.is_empty() || !sizes(ctx, &parts).await.is_empty() {
            break;
        }
        if let Err(e) = write(media, args(ctx, &file.path, &cuts, all_streams)?, &parts, (before, size), ctx).await {
            cleanup(ctx, &parts).await;
            if matches!(e, TaskError::Cancelled) {
                return Err(e);
            }
            tracing::warn!(%e, all_streams, file = %file.path.display(), "a video split failed");
            if !std::mem::take(&mut all_streams) {
                break;
            }
            continue;
        }
        let written = sizes(ctx, &parts).await;
        let largest = written.iter().copied().max().unwrap_or(0);
        if written.len() > 1 && largest <= max_size {
            let mut entries = Vec::with_capacity(written.len());
            for path in parts.into_iter().take(written.len()) {
                entries.push(media.made(ctx, path, StepId::Split, file.kind).await);
            }
            return Ok(entries);
        }
        cleanup(ctx, &parts).await;
        if written.len() < 2 {
            break;
        }
        budget = budget.saturating_sub(largest - max_size + 5_000_000);
    }
    Err(failed(&format!("{} couldn't be split", file.path.display())))
}

async fn write(
    media: &Media,
    args: Vec<OsString>,
    parts: &[PathBuf],
    (before, size): (u64, u64),
    ctx: &TaskCtx,
) -> Result<(), TaskError> {
    let dir = std::path::absolute(&ctx.folder).map_err(|e| failed(&e))?;
    let start = Instant::now();
    let watch = async {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let written = sizes(ctx, parts).await.iter().sum::<u64>();
            ctx.progress.set_done(before + written.min(size));
            ctx.progress.set_speed((written as f64 / start.elapsed().as_secs_f64()) as u64);
        }
    };
    tokio::select! {
        done = media.ffmpeg.run(Job { args, dir, ..Job::default() }, ctx) => done,
        () = watch => Ok(()),
    }
}

async fn sizes(ctx: &TaskCtx, parts: &[PathBuf]) -> Vec<u64> {
    let mut sizes = Vec::new();
    for part in parts {
        if let Ok(meta) = tokio::fs::symlink_metadata(ctx.folder.join(part)).await {
            sizes.push(meta.len());
        }
    }
    sizes
}

fn args(ctx: &TaskCtx, input: &Path, cuts: &[f64], all_streams: bool) -> Result<Vec<OsString>, TaskError> {
    let base = arg(ctx, &input.with_extension(""))?.to_string_lossy().replace('%', "%%");
    let out = format!("{base}.part%03d{}", split_name(input).1.replace('%', "%%"));
    let times: Vec<_> = cuts.iter().map(|cut| format!("{:.6}", (cut - 0.001).max(0.0))).collect();
    let mut args: Vec<OsString> = vec!["-fflags".into(), "+genpts".into(), "-i".into(), arg(ctx, input)?];
    if all_streams {
        args.extend(["-map", "0"].map(OsString::from));
    }
    args.extend(["-map_chapters", "-1", "-c", "copy", "-f", "segment", "-segment_times"].map(OsString::from));
    args.push(times.join(",").into());
    args.extend(["-segment_start_number", "1", "-reset_timestamps", "1"].map(OsString::from));
    args.push(out.into());
    Ok(args)
}

async fn cleanup(ctx: &TaskCtx, paths: &[PathBuf]) {
    for path in paths {
        _ = tokio::fs::remove_file(ctx.folder.join(path)).await;
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rmlx_testkit::Env;

    use super::args;

    #[tokio::test]
    async fn one_command_cuts_just_before_each_keyframe() {
        let env = Env::start().await.unwrap();
        let ctx = env.ctx();
        let line = |all_streams| {
            let argv = args(&ctx, Path::new("a 100%.mkv"), &[4.023, 60.0], all_streams).unwrap();
            let folder = std::path::absolute(env.folder()).unwrap();
            argv.iter().map(|a| a.to_string_lossy().replace(&*folder.to_string_lossy(), "T")).collect::<Vec<_>>()
        };
        let sep = std::path::MAIN_SEPARATOR;
        let input = format!("-fflags +genpts -i T{sep}a 100%.mkv");
        let tail = format!(
            "-map_chapters -1 -c copy -f segment -segment_times 4.022000,59.999000 -segment_start_number 1 \
             -reset_timestamps 1 T{sep}a 100%%.part%03d.mkv"
        );
        assert_eq!(line(true).join(" "), format!("{input} -map 0 {tail}"));
        assert_eq!(line(false).join(" "), format!("{input} {tail}"));
    }
}
