//! Split step for leeches without `-z`: files over the split size are cut, videos at keyframes and other files by byte
//! range, with byte parts also when a too-large video fails to split. `chunk`: bytes per part, evenly with
//! `EQUAL_SPLITS`; `Split`: the step.

mod bytes;
mod plan;
pub(super) mod video;

use async_trait::async_trait;
use rmlx_types::{Destination, FileSet, MediaJob, Step, StepId, TaskCtx, TaskError, TaskView};

use super::Kit;

pub(super) fn chunk(size: u64, split_size: u64, equal: bool) -> u64 {
    let split_size = split_size.max(1);
    let parts = size.div_ceil(split_size).max(1);
    if equal { size / parts + size % parts } else { split_size }
}

pub(super) struct Split(pub(super) Kit);

#[async_trait]
impl Step for Split {
    fn id(&self) -> StepId {
        StepId::Split
    }

    fn provider(&self) -> &str {
        "media"
    }

    fn wanted(&self, task: TaskView<'_>) -> bool {
        matches!(task.spec.dest, Destination::Telegram { .. }) && task.spec.opts.compress.is_none()
    }

    async fn run(&self, _: TaskView<'_>, ctx: &TaskCtx, files: FileSet) -> Result<FileSet, TaskError> {
        let Some(leech) = ctx.leech else { return Ok(files) };
        let mut sizes = Vec::with_capacity(files.files.len());
        for entry in &files.files {
            let size = tokio::fs::metadata(ctx.folder.join(&entry.path)).await.map_or(0, |m| m.len());
            sizes.push((entry.part.is_none() && size > leech.split_size).then_some(size));
        }
        ctx.progress.set_total(sizes.iter().flatten().sum());
        let (mut out, mut before) = (Vec::with_capacity(files.files.len()), 0);
        for (entry, size) in files.files.iter().zip(sizes) {
            let Some(size) = size else {
                out.push(entry.clone());
                continue;
            };
            let chunk = chunk(size, leech.part_size(size), leech.equal_splits);
            if leech.as_doc || !self.0.probe(ctx, &entry.path).await?.is_video() {
                out.extend(bytes::parts(entry, size, chunk));
                before += size;
                ctx.progress.set_done(before);
                continue;
            }
            let job = MediaJob::VideoSplit { part_size: chunk, max_size: leech.max_split_size };
            match self.0.run(&job, entry, before, ctx).await? {
                Some(made) => {
                    remove(ctx, &entry.path).await;
                    out.extend(made.files);
                }
                None if size >= leech.max_split_size => {
                    tracing::warn!(file = %entry.path.display(), "the video split failed; it goes in byte parts");
                    out.extend(bytes::parts(entry, size, chunk));
                }
                None => out.push(entry.clone()),
            }
            before += size;
        }
        Ok(FileSet { files: out, ..files })
    }
}

async fn remove(ctx: &TaskCtx, path: &std::path::Path) {
    if let Err(e) = tokio::fs::remove_file(ctx.folder.join(path)).await {
        tracing::warn!(%e, file = %path.display(), "the split original couldn't be removed");
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use async_trait::async_trait;
    use rmlx_testkit::Env;
    use rmlx_types::{
        Destination, EngineHint, FileEntry, FileSet, Leech, MediaInfo, MediaJob, MediaStream, OptionValue, Origin,
        Prober, Provider, Settings, Source, Step, StreamKind, TaskCtx, TaskError, TaskOptions, TaskSpec, TaskView,
        Transcoder, UserId,
    };

    use super::{Kit, Split};

    struct Unsplittable;

    impl Provider for Unsplittable {
        fn id(&self) -> &str {
            "unsplittable"
        }
    }

    impl Settings for Unsplittable {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }

    #[async_trait]
    impl Prober for Unsplittable {
        async fn probe(&self, _: &Path) -> Result<MediaInfo, TaskError> {
            let video = MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), language: None };
            Ok(MediaInfo { streams: vec![video], ..MediaInfo::default() })
        }
    }

    #[async_trait]
    impl Transcoder for Unsplittable {
        async fn run(&self, _: &MediaJob, _: &FileEntry, _: &TaskCtx) -> Result<FileSet, TaskError> {
            Err(TaskError::failed("media.ffmpeg_failed", "no"))
        }
    }

    #[tokio::test]
    async fn a_video_too_large_to_send_whose_split_fails_goes_in_byte_parts() {
        let env = Env::start().await.unwrap();
        let leech = Leech { split_size: 100, max_split_size: 200, equal_splits: false, as_doc: false };
        let ctx = TaskCtx { leech: Some(leech), ..env.ctx() };
        let spec = TaskSpec {
            owner: UserId(1),
            origin: Origin::Api { token: 1 },
            source: Source::Magnet("m".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions::default(),
            dest: Destination::leech(),
        };
        let split = Split(Kit { prober: Arc::new(Unsplittable), transcoder: Arc::new(Unsplittable) });
        let task = TaskView { spec: &spec, settings: &Unsplittable };
        let files = FileSet::from(vec![env.file("a.mkv", 250).unwrap()]);
        let parts = split.run(task, &ctx, files).await.unwrap();
        let names: Vec<_> = parts.files.iter().map(|f| (f.path.to_string_lossy().into_owned(), f.size)).collect();
        assert_eq!(names, [("a.mkv.001".into(), 100), ("a.mkv.002".into(), 100), ("a.mkv.003".into(), 50)]);
        assert!(env.folder().join("a.mkv").exists(), "the parts are read from the original");
    }
}
