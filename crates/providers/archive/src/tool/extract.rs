//! `7z x`: list first, then extract with the password on stdin, refusing links. `args`; `extract`: counts written
//! bytes during the run since listings may under-report; `written`, `filled`, `links`: check what landed; `entries`: it
//! as a file set.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_tools::files;
use rmlx_types::names::{is_archive, is_first_volume};
use rmlx_types::{Accept, ExtractJob, Extractor, FileEntry, FileSet, StepId, TaskCtx, TaskError};

use super::{Call, SevenZ, arg, list, stdin};
use crate::{failed, over_limit, read, unsafe_entry};
use rmlx_tools::files::is_link;

const WATCH: Duration = Duration::from_millis(250);

pub(super) fn args(archive: OsString, into: OsString) -> Vec<OsString> {
    let mut out = OsString::from("-o");
    out.push(into);
    let mut args = vec!["x".into(), archive, out];
    args.extend(["-aot", "-xr!@PaxHeader", "-bsp1", "-bse1", "-bb3"].map(OsString::from));
    args
}

#[async_trait]
impl Extractor for SevenZ {
    fn handles(&self, file: &FileEntry) -> Accept {
        let name = file.path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        if is_archive(&name) || is_first_volume(&name) { Accept::Yes(1) } else { Accept::No }
    }

    async fn extract(&self, job: &ExtractJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let archive = arg(ctx, &job.archive.path)?;
        let password = stdin(job.password.as_ref(), 1);
        let call = Call {
            args: vec!["l".into(), "-slt".into(), "-ba".into(), archive.clone()],
            stdin: password.clone(),
            progress: None,
        };
        list::check(&self.run(call, ctx).await?, job.limit)?;
        let into = ctx.folder.join(&job.into);
        fs::create_dir_all(&into).map_err(failed)?;
        let before: Arc<BTreeSet<PathBuf>> = Arc::new(files::walk(&into).map_err(failed)?.into_iter().collect());
        let size = read::archive_size(&ctx.folder, &job.archive.path);
        let call = Call { args: args(archive, arg(ctx, &job.into)?), stdin: password, progress: Some(size) };
        let (ran, full) = tokio::select! {
            ran = self.run(call, ctx) => (ran, false),
            () = filled(&into, &before, job.limit) => (Ok(Vec::new()), true),
        };
        let left = links(&into);
        if !left.is_empty() {
            for link in &left {
                _ = fs::remove_file(link);
            }
            return Err(unsafe_entry(format!("7z left the link {}", left[0].display())));
        }
        let made = written(&into, &before).map_err(failed)?;
        if let Some(limit) = job.limit.filter(|&limit| full || made.iter().map(|(_, size)| size).sum::<u64>() > limit) {
            for (path, _) in &made {
                _ = fs::remove_file(path);
            }
            return Err(over_limit(limit));
        }
        ran?;
        Ok(entries(&ctx.folder, made))
    }
}

pub(super) fn entries(folder: &Path, made: Vec<(PathBuf, u64)>) -> FileSet {
    let entry = |(path, size): (PathBuf, u64)| {
        crate::entry(path.strip_prefix(folder).unwrap_or(&path).to_path_buf(), size, StepId::Extract)
    };
    FileSet::from(made.into_iter().map(entry).collect::<Vec<_>>())
}

pub(super) fn written(into: &Path, before: &BTreeSet<PathBuf>) -> std::io::Result<Vec<(PathBuf, u64)>> {
    let made = files::walk(into)?.into_iter().filter(|p| !before.contains(p));
    Ok(made
        .map(|p| {
            let size = p.metadata().map_or(0, |m| m.len());
            (p, size)
        })
        .collect())
}

async fn filled(into: &Path, before: &Arc<BTreeSet<PathBuf>>, limit: Option<u64>) {
    let Some(limit) = limit else { return std::future::pending().await };
    loop {
        tokio::time::sleep(WATCH).await;
        let (into, before) = (into.to_owned(), Arc::clone(before));
        let total = tokio::task::spawn_blocking(move || written(&into, &before)).await;
        if let Ok(Ok(made)) = total
            && made.iter().map(|(_, size)| size).sum::<u64>() > limit
        {
            return;
        }
    }
}

pub(super) fn links(root: &Path) -> Vec<PathBuf> {
    let (mut found, mut dirs) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            match fs::symlink_metadata(entry.path()) {
                Ok(meta) if is_link(&meta) => found.push(entry.path()),
                Ok(meta) if meta.is_dir() => dirs.push(entry.path()),
                _ => {}
            }
        }
    }
    found
}
