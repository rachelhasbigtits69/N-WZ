//! The `-ff` step: runs each user command on the files its first input chooses. `commands`: arguments checked at
//! submit; `Custom::single`: the one-file folder flow; `run`: one command, removing outputs on failure and never
//! running over an existing output, so `-del` can't delete the only copy.

mod outputs;
mod select;

use std::ffi::OsString;
use std::path::Path;

use async_trait::async_trait;
use rmlx_types::{Ffmpeg, FileEntry, FileKind, FileSet, MediaJob, Step, StepId, TaskCtx, TaskError, TaskView};

use self::outputs::outputs;
use self::select::Select;
use super::{Kit, Media, arg, folder_for, io_failed, kind, move_into, name, split_name};
use crate::ffmpeg;

fn commands(task: TaskView<'_>) -> Vec<Vec<String>> {
    match &task.spec.opts.ffmpeg {
        Some(Ffmpeg::Resolved(args)) => args.clone(),
        _ => Vec::new(),
    }
}

pub(super) struct Custom(pub(super) Kit);

#[async_trait]
impl Step for Custom {
    fn id(&self) -> StepId {
        StepId::FfmpegCustom
    }

    fn provider(&self) -> &str {
        "media"
    }

    fn wanted(&self, task: TaskView<'_>) -> bool {
        task.spec.opts.ffmpeg.is_some()
    }

    async fn run(&self, task: TaskView<'_>, ctx: &TaskCtx, mut files: FileSet) -> Result<FileSet, TaskError> {
        let (mut slot, mut before) = (None, 0);
        for mut argv in commands(task) {
            let delete = argv.iter().position(|a| a == "-del").map(|i| argv.remove(i)).is_some();
            let Some(select) = Select::of(&argv) else {
                tracing::warn!(?argv, "an -ff command without -i is skipped");
                continue;
            };
            let job = MediaJob::Custom { argv, delete_input: delete };
            let (mut chosen, single) = (Vec::new(), files.is_single_file());
            for (i, entry) in files.files.iter().enumerate().filter(|(_, e)| e.part.is_none()) {
                let info = self.0.probe(ctx, &entry.path).await?;
                let (video, audio) = (info.is_video(), info.is_audio());
                if (video || audio) && select.takes(video, audio, &entry.path.to_string_lossy()) {
                    chosen.push(i);
                } else if !video && !audio && single {
                    return Ok(files);
                }
            }
            if chosen.is_empty() {
                continue;
            }
            ctx.progress.set_total(before + chosen.iter().map(|i| files.files[*i].size).sum::<u64>());
            if slot.is_none() {
                slot = Some(ffmpeg::lock(ctx).await?);
            }
            if single {
                files = self.single(&job, files, before, ctx).await?;
                before = ctx.progress.snapshot().total;
                continue;
            }
            let (mut gone, mut made) = (Vec::new(), Vec::new());
            for i in chosen {
                let entry = &files.files[i];
                if let Some(outputs) = self.0.run(&job, entry, before, ctx).await? {
                    gone.extend(delete.then(|| entry.path.clone()));
                    made.extend(outputs.files);
                }
                before += entry.size;
            }
            files.files.retain(|f| !gone.contains(&f.path));
            add(&mut files, made);
        }
        Ok(files)
    }
}

impl Custom {
    async fn single(
        &self,
        job: &MediaJob,
        mut files: FileSet,
        before: u64,
        ctx: &TaskCtx,
    ) -> Result<FileSet, TaskError> {
        let original = files.files[0].path.clone();
        let folder = folder_for(ctx, &original).await?;
        let moved = FileEntry { path: move_into(ctx, &original, &folder).await?, ..files.files[0].clone() };
        let Some(made) = self.0.run(job, &moved, before, ctx).await? else {
            tokio::fs::rename(ctx.folder.join(&moved.path), ctx.folder.join(&original))
                .await
                .map_err(|e| io_failed(&e))?;
            _ = tokio::fs::remove_dir_all(ctx.folder.join(&folder)).await;
            return Ok(files);
        };
        let delete = matches!(job, MediaJob::Custom { delete_input: true, .. });
        let mut left = tokio::fs::read_dir(ctx.folder.join(&folder)).await.map_err(|e| io_failed(&e))?;
        let mut count = 0;
        while left.next_entry().await.map_err(|e| io_failed(&e))?.is_some() {
            count += 1;
        }
        if delete
            && count == 1
            && let [only] = &made.files[..]
        {
            let up = original.with_file_name(name(&only.path));
            tokio::fs::rename(ctx.folder.join(&only.path), ctx.folder.join(&up)).await.map_err(|e| io_failed(&e))?;
            _ = tokio::fs::remove_dir_all(ctx.folder.join(&folder)).await;
            files.files = vec![FileEntry { path: up, ..only.clone() }];
            return Ok(files);
        }
        files.files = if delete { Vec::new() } else { vec![moved] };
        add(&mut files, made.files);
        Ok(files)
    }
}

fn add(files: &mut FileSet, made: Vec<FileEntry>) {
    for entry in made {
        if !files.files.iter().any(|f| f.path == entry.path) {
            files.files.push(entry);
        }
    }
}

pub(super) async fn run(
    media: &Media,
    file: &FileEntry,
    argv: &[String],
    delete_input: bool,
    ctx: &TaskCtx,
) -> Result<Vec<FileEntry>, TaskError> {
    let input = argv
        .iter()
        .position(|a| a == "-i")
        .map(|i| i + 1)
        .filter(|&i| i < argv.len())
        .ok_or_else(|| super::failed(&"no -i"))?;
    let mut scanned = argv.to_vec();
    scanned[input] = String::new();
    let (stem, ext) = split_name(&file.path);
    let dir = file.path.parent().unwrap_or(Path::new(""));
    let named = outputs(&scanned, dir, &stem, &ext);
    let mut args: Vec<OsString> = argv.iter().map(OsString::from).collect();
    args[input] = arg(ctx, &file.path)?;
    let mut fresh = Vec::new();
    for (i, path) in &named {
        args[*i] = arg(ctx, path)?;
        if !tokio::fs::try_exists(ctx.folder.join(path)).await.unwrap_or(false) {
            fresh.push(path.clone());
        } else if argv[i - 1] != "-i" {
            let itself = name(path).to_lowercase() == name(&file.path).to_lowercase();
            if itself || !argv.iter().any(|a| a == "-y") {
                return Err(super::failed(&format!("{} already exists", path.display())));
            }
        }
    }
    let meter = media.meter(ctx, &file.path).await;
    if let Err(e) = media.ffmpeg(args, meter, ctx).await {
        for path in &fresh {
            _ = tokio::fs::remove_file(ctx.folder.join(path)).await;
        }
        return Err(e);
    }
    let mut made = Vec::new();
    for (_, path) in named {
        if tokio::fs::try_exists(ctx.folder.join(&path)).await.unwrap_or(false) {
            made.push(path);
        }
    }
    if delete_input {
        tokio::fs::remove_file(ctx.folder.join(&file.path)).await.map_err(|e| io_failed(&e))?;
        if let [only] = &mut made[..]
            && let Some(bare) =
                name(only).strip_prefix("ffmpeg").and_then(|n| n.split_once('.')).map(|(_, n)| n.to_owned())
        {
            let to = only.with_file_name(bare);
            tokio::fs::rename(ctx.folder.join(&*only), ctx.folder.join(&to)).await.map_err(|e| io_failed(&e))?;
            *only = to;
        }
    }
    let mut entries = Vec::new();
    for path in made {
        let probe = media.prober.probe(&ctx.folder.join(&path)).await;
        let kind = probe.map_or(FileKind::Other, |info| kind(&info));
        entries.push(media.made(ctx, path, StepId::FfmpegCustom, kind).await);
    }
    Ok(entries)
}
