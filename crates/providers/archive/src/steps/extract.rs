//! The `-e` step: extracts a single archive or every archive in a folder, deleting a folder's archives only when all
//! succeeded. `plan`: folders, deepest first; `room`: free space above the reserve; `extract`: tries extractors,
//! stopping on safety refusal; `one`: also extracts in place, using the archive up, when the disk and not
//! `EXTRACT_LIMIT` is too small for it and its files, unless the task seeds; `remove_excluded`; NZB tasks are skipped.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::files;
use rmlx_types::names::{base_name, excluded_extensions, has_extension, is_archive, is_first_volume, is_volume};
use rmlx_types::{
    Accept, EngineHint, ExtractJob, Extractor, FileEntry, FileKind, FileSet, Source, Step, StepId, TaskCtx, TaskError,
    TaskView,
};

use super::{file_name, listing, rescan, root};
use crate::{failed, fatal, gib, is, read};

pub(crate) struct Extract {
    pub(crate) extractors: Vec<Arc<dyn Extractor>>,
    pub(crate) in_place: Option<Arc<dyn Extractor>>,
}

fn wanted_in_folder(name: &str) -> bool {
    is_first_volume(name) || is_archive(name) && !name.trim().to_lowercase().ends_with(".rar")
}

fn plan(folder: &Path, root: &Path) -> Vec<(PathBuf, Vec<String>, Vec<String>)> {
    let (mut order, mut stack) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(folder.join(&dir)).into_iter().flatten().flatten() {
            if fs::symlink_metadata(entry.path()).is_ok_and(|m| m.is_dir()) {
                stack.push(dir.join(entry.file_name()));
            }
        }
        order.push(dir);
    }
    order.reverse();
    order
        .into_iter()
        .map(|dir| {
            let names = listing(&folder.join(&dir));
            let archives = names.iter().filter(|n| wanted_in_folder(n)).cloned().collect();
            (dir, archives, names)
        })
        .filter(|(_, archives, _): &(PathBuf, Vec<String>, Vec<String>)| !archives.is_empty())
        .collect()
}

async fn room(ctx: &TaskCtx) -> Option<u64> {
    let folder = ctx.folder.clone();
    let free = tokio::task::spawn_blocking(move || files::free_space(&folder)).await.ok().flatten();
    free.map(|free| free.saturating_sub(gib(&*ctx.settings, "STORAGE_LIMIT").unwrap_or(0)))
}

fn remove_excluded(folder: &Path, root: &Path, list: &[String]) {
    let full = folder.join(root);
    let found = if full.is_dir() { files::walk(&full).unwrap_or_default() } else { Vec::new() };
    for path in found {
        let thumbs = path.parent().is_some_and(|p| p.file_name().is_some_and(|n| n == "yt-dlp-thumb"));
        if !thumbs && has_extension(&file_name(&path), list) {
            _ = fs::remove_file(path);
        }
    }
}

impl Extract {
    async fn extract(&self, job: &ExtractJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let mut takers: Vec<(Accept, &Arc<dyn Extractor>)> =
            self.extractors.iter().map(|x| (x.handles(&job.archive), x)).filter(|(a, _)| *a != Accept::No).collect();
        takers.sort_by_key(|a| std::cmp::Reverse(a.0));
        let mut last = failed(format!("no extractor takes {}", job.archive.path.display()));
        for (_, extractor) in takers {
            match extractor.extract(job, ctx).await {
                Ok(files) => return Ok(files),
                Err(e) if fatal(&e) => return Err(e),
                Err(e) => {
                    tracing::warn!(%e, extractor = extractor.id(), archive = %job.archive.path.display(), "extract failed");
                    last = e;
                }
            }
        }
        Err(last)
    }

    async fn one(&self, job: ExtractJob, disposable: bool, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let room = room(ctx).await;
        let limited = ExtractJob { limit: job.limit.into_iter().chain(room).min(), ..job.clone() };
        let short = limited.limit.filter(|&limit| disposable && job.limit.is_none_or(|most| limit < most));
        let (Some(tool), Some(room)) = (&self.in_place, short) else { return self.extract(&limited, ctx).await };
        let hopeless = read::archive_size(&ctx.folder, &job.archive.path) > room;
        let full = if hopeless { None } else { Some(self.extract(&limited, ctx).await) };
        if let Some(done) = full
            && !done.as_ref().is_err_and(|e| is(e, &["archive.limit"]))
        {
            return done;
        }
        match tool.extract(&job, ctx).await {
            Err(e) if !fatal(&e) && !is(&e, &["archive.password", "archive.damaged"]) => {
                tracing::warn!(%e, archive = %job.archive.path.display(), "not extracted in place");
                if hopeless { self.extract(&limited, ctx).await } else { Err(crate::over_limit(room)) }
            }
            done => done,
        }
    }
}

#[async_trait]
impl Step for Extract {
    fn id(&self) -> StepId {
        StepId::Extract
    }

    fn provider(&self) -> &str {
        "archive"
    }

    fn wanted(&self, task: TaskView<'_>) -> bool {
        let nzb =
            matches!(task.spec.source, Source::NzbFile(_)) || task.spec.engine == EngineHint::Named("sabnzbd".into());
        task.spec.opts.extract.is_some() && !nzb
    }

    async fn run(&self, task: TaskView<'_>, ctx: &TaskCtx, files: FileSet) -> Result<FileSet, TaskError> {
        let Some(root) = root(&files) else { return Ok(files) };
        let password = task.spec.opts.extract.as_ref().and_then(|a| a.password.clone());
        let single = files.is_single_file();
        let name = file_name(&root);
        let plan = match (single, base_name(&name)) {
            (true, Some(base)) if is_archive(&name) => {
                let into = if base.is_empty() {
                    root.parent().map(Path::to_path_buf)
                } else {
                    Some(root.with_file_name(files::folder(base)))
                };
                vec![(into.unwrap_or_default(), vec![name.clone()], vec![name.clone()])]
            }
            (true, _) => Vec::new(),
            (false, _) => plan(&ctx.folder, &root),
        };
        if plan.is_empty() {
            return Ok(files);
        }
        let source_dir =
            |dir: &Path| if single { root.parent().unwrap_or(Path::new("")).to_path_buf() } else { dir.to_path_buf() };
        let jobs: Vec<PathBuf> =
            plan.iter().flat_map(|(dir, archives, _)| archives.iter().map(|a| source_dir(dir).join(a))).collect();
        ctx.progress.set_total(jobs.iter().map(|a| read::archive_size(&ctx.folder, a)).sum());
        let (mut budget, mut done) = (gib(&*ctx.settings, "EXTRACT_LIMIT"), 0);
        let (count, disposable) = (u32::try_from(jobs.len()).unwrap_or(u32::MAX), task.spec.opts.seed.is_none());
        let mut worked = true;
        for (into, archives, names) in &plan {
            let mut all = true;
            for archive in archives {
                let path = source_dir(into).join(archive);
                ctx.progress.update_detail(|d| {
                    d.sub_name.clone_from(archive);
                    d.count = (done, count);
                });
                let size = fs::metadata(ctx.folder.join(&path)).map_or(0, |m| m.len());
                let archive = FileEntry::new(path, size, FileKind::Archive);
                let job = ExtractJob { archive, into: into.clone(), password: password.clone(), limit: budget };
                match self.one(job, disposable, ctx).await {
                    Ok(made) => budget = budget.map(|b| b.saturating_sub(made.total_size())),
                    Err(e) if fatal(&e) => return Err(e),
                    Err(e) => {
                        tracing::warn!(%e, "unable to extract archive");
                        all = false;
                    }
                }
                done += 1;
            }
            ctx.progress.update_detail(|d| d.count = (done, count));
            if all {
                for name in names.iter().filter(|n| is_volume(n) || is_archive(n)) {
                    _ = fs::remove_file(ctx.folder.join(source_dir(into)).join(name));
                }
            }
            worked &= all;
        }
        let new_root = match plan.first() {
            Some((into, _, _)) if single && worked => into.clone(),
            _ => root.clone(),
        };
        remove_excluded(&ctx.folder, &new_root, &excluded_extensions(task.settings));
        Ok(rescan(&ctx.folder, files, &root, &[new_root], StepId::Extract))
    }
}
