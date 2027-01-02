//! Sample video step (`-sv`), writing `SAMPLE.<name>` beside each video. `segments`: first, last and spread middle
//! pieces; `filter`: trims and concatenates them; `Sample`: the step; `run`: encodes x264 and AAC, removing the output
//! on failure.

use std::ffi::OsString;
use std::fmt::Write as _;

use async_trait::async_trait;
use rmlx_types::{FileEntry, FileKind, FileSet, MediaJob, Step, StepId, TaskCtx, TaskError, TaskView};

use super::{Kit, Media, arg, folder_for, move_into, name};
use crate::ffmpeg::{self, Meter};

const SECONDS: u32 = 60;
const PART: u32 = 4;

fn segments(duration: i64, seconds: i64, part: i64) -> Vec<(i64, i64)> {
    let mut segments = vec![(0, part)];
    let remaining = duration - part * 2;
    let middle = if part > 0 { (seconds - part * 2).div_euclid(part) } else { 0 };
    if middle > 0 {
        let interval = remaining.div_euclid(middle);
        segments.extend((1..=middle).map(|k| (k * interval, k * interval + part)));
    }
    segments.push((duration - part, duration));
    segments
}

fn filter(segments: &[(i64, i64)]) -> String {
    let mut graph = String::new();
    for (i, (start, end)) in segments.iter().enumerate() {
        _ = write!(graph, "[0:v]trim=start={start}:end={end},setpts=PTS-STARTPTS[v{i}]; ");
        _ = write!(graph, "[0:a]atrim=start={start}:end={end},asetpts=PTS-STARTPTS[a{i}]; ");
    }
    (0..segments.len()).for_each(|i| _ = write!(graph, "[v{i}][a{i}]"));
    _ = write!(graph, "concat=n={}:v=1:a=1[video][audio]", segments.len());
    graph
}

pub(super) struct Sample(pub(super) Kit);

#[async_trait]
impl Step for Sample {
    fn id(&self) -> StepId {
        StepId::SampleVideo
    }

    fn provider(&self) -> &str {
        "media"
    }

    fn wanted(&self, task: TaskView<'_>) -> bool {
        task.spec.opts.sample_video.is_some()
    }

    async fn run(&self, task: TaskView<'_>, ctx: &TaskCtx, mut files: FileSet) -> Result<FileSet, TaskError> {
        let flag = task.spec.opts.sample_video.unwrap_or_default();
        let job =
            MediaJob::Sample { seconds: flag.seconds.unwrap_or(SECONDS), part: flag.part_seconds.unwrap_or(PART) };
        let mut videos = Vec::new();
        for (i, entry) in files.files.iter().enumerate().filter(|(_, e)| e.part.is_none()) {
            if self.0.probe(ctx, &entry.path).await?.is_video() {
                videos.push(i);
            }
        }
        if videos.is_empty() {
            return Ok(files);
        }
        ctx.progress.set_total(videos.iter().map(|i| files.files[*i].size).sum());
        let single = files.is_single_file();
        let _slot = ffmpeg::lock(ctx).await?;
        let (mut samples, mut before) = (Vec::new(), 0);
        for i in videos {
            let entry = &files.files[i];
            if let Some(made) = self.0.run(&job, entry, before, ctx).await? {
                samples.extend(made.files);
            }
            before += entry.size;
        }
        if single && let [sample] = &mut samples[..] {
            let folder = folder_for(ctx, &files.files[0].path).await?;
            files.files[0].path = move_into(ctx, &files.files[0].path, &folder).await?;
            sample.path = move_into(ctx, &sample.path, &folder).await?;
        }
        files.files.extend(samples);
        Ok(files)
    }
}

pub(super) async fn run(
    media: &Media,
    file: &FileEntry,
    seconds: u32,
    part: u32,
    ctx: &TaskCtx,
) -> Result<Vec<FileEntry>, TaskError> {
    let input = media.meter(ctx, &file.path).await;
    let duration = input.duration.map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    let graph = filter(&segments(duration, seconds.into(), part.into()));
    let out = file.path.with_file_name(format!("SAMPLE.{}", name(&file.path)));
    let mut args: Vec<OsString> = vec!["-i".into(), arg(ctx, &file.path)?, "-filter_complex".into(), graph.into()];
    args.extend(["-map", "[video]", "-map", "[audio]", "-c:v", "libx264", "-c:a", "aac"].map(OsString::from));
    args.push(arg(ctx, &out)?);
    let meter = Meter { duration: Some(std::time::Duration::from_secs(seconds.into())), ..input };
    if let Err(e) = media.ffmpeg(args, meter, ctx).await {
        _ = tokio::fs::remove_file(ctx.folder.join(&out)).await;
        return Err(e);
    }
    Ok(vec![media.made(ctx, out, StepId::SampleVideo, FileKind::Video).await])
}

#[cfg(test)]
mod tests {
    use super::{filter, segments};

    #[test]
    fn segments_follow_wzmlxs_arithmetic() {
        let long = segments(600, 60, 4);
        assert_eq!((long.len(), long[1], long[13], long[14]), (15, (45, 49), (585, 589), (596, 600)));
        assert_eq!(segments(5, 20, 4)[..3], [(0, 4), (-1, 3), (-2, 2)]);
        assert_eq!(segments(100, 8, 4), [(0, 4), (96, 100)]);
    }

    #[test]
    fn the_filter_trims_and_concats_each_piece() {
        assert_eq!(
            filter(&[(0, 4), (96, 100)]),
            "[0:v]trim=start=0:end=4,setpts=PTS-STARTPTS[v0]; [0:a]atrim=start=0:end=4,asetpts=PTS-STARTPTS[a0]; \
             [0:v]trim=start=96:end=100,setpts=PTS-STARTPTS[v1]; [0:a]atrim=start=96:end=100,asetpts=PTS-STARTPTS[a1]; \
             [v0][a0][v1][a1]concat=n=2:v=1:a=1[video][audio]"
        );
    }
}
