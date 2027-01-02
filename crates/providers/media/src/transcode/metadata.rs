//! The metadata step (`-meta` and the `*_METADATA` templates). `templates`: merges them; `text`: writes a template
//! back as text; `Metadata`: the step; `run`: writes a tagged temp copy and puts it in the file's place.

mod args;
mod template;

use std::ffi::OsString;

use async_trait::async_trait;
use rmlx_types::{FileEntry, FileSet, MediaJob, OptionValue, Step, StepId, TaskCtx, TaskError, TaskView};

use self::args::{Templates, streams};
use self::template::{Template, Vars, merge, parse};
use super::{Kit, Media, arg, failed, io_failed, split_name};
use crate::ffmpeg;

fn templates(task: TaskView<'_>) -> [Template; 4] {
    let setting = |key| match task.settings.get(key) {
        Some(OptionValue::Str(text)) => parse(&text),
        _ => Template::new(),
    };
    let global = merge(setting("METADATA"), task.spec.opts.metadata.as_deref().map(parse).unwrap_or_default());
    [setting("VIDEO_METADATA"), setting("AUDIO_METADATA"), setting("SUBTITLE_METADATA"), global]
}

fn text(template: &Template) -> Option<String> {
    let escape = |s: &str| s.replace('|', r"\|");
    (!template.is_empty())
        .then(|| template.iter().map(|(k, v)| format!("{}={}", escape(k), escape(v))).collect::<Vec<_>>().join("|"))
}

pub(super) struct Metadata(pub(super) Kit);

#[async_trait]
impl Step for Metadata {
    fn id(&self) -> StepId {
        StepId::Metadata
    }

    fn provider(&self) -> &str {
        "media"
    }

    fn wanted(&self, task: TaskView<'_>) -> bool {
        templates(task).iter().any(|t| !t.is_empty())
    }

    async fn run(&self, task: TaskView<'_>, ctx: &TaskCtx, mut files: FileSet) -> Result<FileSet, TaskError> {
        let [video, audio, subtitle, global] = templates(task).map(|t| text(&t));
        let job = MediaJob::Metadata { video, audio, subtitle, global };
        let mut media = Vec::new();
        for (i, entry) in files.files.iter().enumerate().filter(|(_, e)| e.part.is_none()) {
            let info = self.0.probe(ctx, &entry.path).await?;
            if info.is_video() || info.is_audio() {
                media.push(i);
            }
        }
        if media.is_empty() {
            return Ok(files);
        }
        ctx.progress.set_total(media.iter().map(|i| files.files[*i].size).sum());
        let _slot = ffmpeg::lock(ctx).await?;
        let mut before = 0;
        for i in media {
            let size = files.files[i].size;
            if let Some(made) = self.0.run(&job, &files.files[i], before, ctx).await?
                && let Some(tagged) = made.files.into_iter().next()
            {
                files.files[i] = tagged;
            }
            before += size;
        }
        Ok(files)
    }
}

pub(super) async fn run(
    media: &Media,
    file: &FileEntry,
    texts: [Option<&str>; 4],
    ctx: &TaskCtx,
) -> Result<Vec<FileEntry>, TaskError> {
    let [video, audio, subtitle, global] = texts.map(|t| t.map(parse).unwrap_or_default());
    let templates = Templates { video, audio, subtitle, global };
    let json = media.ffmpeg.probe(&ctx.folder.join(&file.path)).await?.unwrap_or_default();
    let streams = streams(&json);
    if streams.is_empty() {
        return Err(failed(&format!("no streams in {}", file.path.display())));
    }
    let languages = |kind| streams.iter().filter(|s| s.is(kind)).map(|s| s.language().to_owned()).collect::<Vec<_>>();
    let vars = Vars::new(&file.path, &languages("audio"), &languages("subtitle"));
    let (stem, ext) = split_name(&file.path);
    let temp = file.path.with_file_name(format!("{stem}.meta_temp{ext}"));
    let mut argv: Vec<OsString> = vec!["-i".into(), arg(ctx, &file.path)?];
    argv.extend(args::args(&streams, &templates, &vars));
    argv.push(arg(ctx, &temp)?);
    let meter = media.meter(ctx, &file.path).await;
    if let Err(e) = media.ffmpeg(argv, meter, ctx).await {
        _ = tokio::fs::remove_file(ctx.folder.join(&temp)).await;
        return Err(e);
    }
    tokio::fs::rename(ctx.folder.join(&temp), ctx.folder.join(&file.path)).await.map_err(|e| io_failed(&e))?;
    Ok(vec![FileEntry {
        origin_step: file.origin_step,
        ..media.made(ctx, file.path.clone(), StepId::Metadata, file.kind).await
    }])
}
