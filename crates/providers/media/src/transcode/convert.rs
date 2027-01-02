//! Video and audio conversion (`-cv`, `-ca`), replacing the original with `<base>.<ext>`. `Spec`: the target and which
//! extensions convert; `plain`: a format that can't leave the task folder; `Convert`: the step; `run`: stream copy
//! first, then encode, refusing to overwrite an existing output; `copy_args`, `encode_args`: the arguments.

use std::ffi::OsString;

use async_trait::async_trait;
use rmlx_types::{FileEntry, FileKind, FileSet, MediaJob, Step, StepId, TaskCtx, TaskError, TaskView};

use super::{Kit, Media, arg, failed, split_name};
use crate::ffmpeg;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Spec {
    ext: String,
    only: Option<bool>,
    exts: Vec<String>,
}

impl Spec {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let ext = words.first()?.to_lowercase();
        let (only, exts) = match &words[..] {
            [_, sign, exts @ ..] if !exts.is_empty() => {
                let only = match *sign {
                    "+" => Some(true),
                    "-" => Some(false),
                    _ => None,
                };
                (only, exts.iter().map(|e| format!(".{}", e.to_lowercase())).collect())
            }
            _ => (None, Vec::new()),
        };
        Some(Self { ext, only, exts })
    }

    fn wants(&self, name: &str) -> bool {
        let name = name.trim().to_lowercase();
        let listed = self.exts.iter().any(|e| name.ends_with(e.as_str()));
        !name.ends_with(&format!(".{}", self.ext)) && self.only.is_none_or(|only| only == listed)
    }
}

pub(super) struct Convert(pub(super) Kit);

#[async_trait]
impl Step for Convert {
    fn id(&self) -> StepId {
        StepId::Convert
    }

    fn provider(&self) -> &str {
        "media"
    }

    fn wanted(&self, task: TaskView<'_>) -> bool {
        task.spec.opts.convert_video.is_some() || task.spec.opts.convert_audio.is_some()
    }

    async fn run(&self, task: TaskView<'_>, ctx: &TaskCtx, mut files: FileSet) -> Result<FileSet, TaskError> {
        let video = task.spec.opts.convert_video.as_deref().and_then(Spec::parse);
        let audio = task.spec.opts.convert_audio.as_deref().and_then(Spec::parse);
        let mut chosen = Vec::new();
        for (i, entry) in files.files.iter().enumerate().filter(|(_, e)| e.part.is_none()) {
            let info = self.0.probe(ctx, &entry.path).await?;
            let name = entry.path.to_string_lossy();
            let job = |spec: &Option<Spec>, kind| {
                spec.as_ref().filter(|s| s.wants(&name)).map(|s| MediaJob::Convert { kind, ext: s.ext.clone() })
            };
            let job = if info.is_video() {
                job(&video, FileKind::Video)
            } else if info.is_audio() {
                job(&audio, FileKind::Audio)
            } else {
                None
            };
            chosen.extend(job.map(|job| (i, job)));
        }
        if chosen.is_empty() {
            return Ok(files);
        }
        ctx.progress.set_total(chosen.iter().map(|(i, _)| files.files[*i].size).sum());
        let _slot = ffmpeg::lock(ctx).await?;
        let mut before = 0;
        for (i, job) in chosen {
            let entry = &files.files[i];
            let size = entry.size;
            if let Some(made) = self.0.run(&job, entry, before, ctx).await?
                && let Some(output) = made.files.into_iter().next()
            {
                files.files[i] = output;
            }
            before += size;
        }
        Ok(files)
    }
}

fn plain(ext: &str) -> bool {
    !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub(super) async fn run(
    media: &Media,
    file: &FileEntry,
    kind: FileKind,
    ext: &str,
    ctx: &TaskCtx,
) -> Result<Vec<FileEntry>, TaskError> {
    if !plain(ext) {
        return Err(failed(&"the format isn't a file extension"));
    }
    let out = file.path.with_file_name(format!("{}.{ext}", split_name(&file.path).0));
    if tokio::fs::try_exists(ctx.folder.join(&out)).await.unwrap_or(true) {
        return Err(failed(&format!("{} already exists", out.display())));
    }
    let meter = media.meter(ctx, &file.path).await;
    let (input, output) = (arg(ctx, &file.path)?, arg(ctx, &out)?);
    let tries = if kind == FileKind::Video {
        vec![copy_args(input.clone(), output.clone()), encode_args(input, output, ext)]
    } else {
        vec![vec!["-i".into(), input, output]]
    };
    let mut result = Err(failed(&"nothing ran"));
    for args in tries {
        result = media.ffmpeg(args, meter, ctx).await;
        match &result {
            Ok(()) | Err(TaskError::Cancelled) => break,
            Err(e) => {
                tracing::warn!(%e, file = %file.path.display(), "convert failed");
                _ = tokio::fs::remove_file(ctx.folder.join(&out)).await;
            }
        }
    }
    if let Err(e) = result {
        _ = tokio::fs::remove_file(ctx.folder.join(&out)).await;
        return Err(e);
    }
    tokio::fs::remove_file(ctx.folder.join(&file.path)).await.map_err(|e| super::io_failed(&e))?;
    Ok(vec![media.made(ctx, out, StepId::Convert, kind).await])
}

fn copy_args(input: OsString, output: OsString) -> Vec<OsString> {
    vec!["-i".into(), input, "-map".into(), "0".into(), "-c".into(), "copy".into(), output]
}

fn encode_args(input: OsString, output: OsString, ext: &str) -> Vec<OsString> {
    let subtitles = match ext {
        "mp4" => "mov_text",
        "mkv" => "ass",
        _ => "copy",
    };
    let codecs = ["-map", "0", "-c:v", "libx264", "-c:a", "aac", "-c:s", subtitles].map(OsString::from);
    [vec!["-i".into(), input], codecs.into(), vec![output]].concat()
}

#[cfg(test)]
mod tests {
    use super::{Spec, copy_args, encode_args, plain};

    #[test]
    fn a_format_never_leads_out_of_the_task_folder() {
        assert!(plain("mp4") && plain("m4a"));
        for ext in ["mkv/../../../x.mkv", "..", r"mkv\x", "mkv%d", ""] {
            assert!(!plain(ext), "{ext}");
        }
    }

    #[test]
    fn the_spec_chooses_files_as_wzmlx_does() {
        let all = Spec::parse("MP4").unwrap();
        assert!(all.wants("a.mkv") && all.wants("b.AVI") && !all.wants("c.Mp4"));
        let only = Spec::parse("mp4 + mkv avi").unwrap();
        assert!(only.wants("a.MKV") && only.wants("b.avi") && !only.wants("c.webm"));
        let except = Spec::parse("mkv - webm").unwrap();
        assert!(except.wants("a.mp4") && !except.wants("b.webm") && !except.wants("c.mkv"));
        let odd = Spec::parse("mkv x webm").unwrap();
        assert!(odd.wants("b.webm"), "a second word other than + or - chooses every file");
        assert_eq!(Spec::parse("  "), None);
    }

    #[test]
    fn copy_first_then_x264_and_aac() {
        let line = |args: Vec<std::ffi::OsString>| {
            args.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(line(copy_args("in".into(), "out".into())), "-i in -map 0 -c copy out");
        assert_eq!(
            line(encode_args("in".into(), "out".into(), "mp4")),
            "-i in -map 0 -c:v libx264 -c:a aac -c:s mov_text out"
        );
        assert_eq!(
            line(encode_args("in".into(), "out".into(), "mkv")),
            "-i in -map 0 -c:v libx264 -c:a aac -c:s ass out"
        );
        assert_eq!(
            line(encode_args("in".into(), "out".into(), "avi")),
            "-i in -map 0 -c:v libx264 -c:a aac -c:s copy out"
        );
    }
}
