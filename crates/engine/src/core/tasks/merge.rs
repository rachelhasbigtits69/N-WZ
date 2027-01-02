//! The `-m` folder shared by a multi's items. `folder`: a safe relative path only; `Merges`: `join`, `skip`, `leave`,
//! `claim` count who is awaited; `merged`: waits for the group and moves files into one task, clashes renamed by id.
//! Moved files wait under `.merge/`.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use rmlx_types::{FileEntry, FileKind, FileSet, TaskCtx, TaskError, TaskId, TaskSpec, UserId};

use super::table::Tasks;

const POLL: Duration = Duration::from_secs(1);

const MERGE: &str = ".merge";

pub(super) fn folder(spec: &TaskSpec) -> Option<PathBuf> {
    let path = Path::new(spec.opts.folder.as_deref()?);
    (!path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_))))
        .then(|| path.to_path_buf())
}

fn leftover(path: &Path) -> bool {
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    name.ends_with(".aria2") || name.ends_with(".!qB")
}

fn failed(path: &Path, error: &std::io::Error) -> TaskError {
    TaskError::failed("core.unavailable", format!("{}: {error}", path.display()))
}

fn own(ctx: &TaskCtx, files: &FileSet) -> Vec<(PathBuf, PathBuf, u64, FileKind)> {
    files
        .files
        .iter()
        .filter(|f| !f.path.starts_with(MERGE) && !leftover(&f.path))
        .map(|f| {
            let rel = f.path.strip_prefix(&files.base).unwrap_or(&f.path);
            (ctx.folder.join(&f.path), rel.to_path_buf(), f.size, f.kind)
        })
        .collect()
}

async fn move_into(id: TaskId, from: &Path, dir: &Path, rel: &Path) -> Result<PathBuf, TaskError> {
    let mut to = rel.to_path_buf();
    if tokio::fs::metadata(dir.join(&to)).await.is_ok() {
        let name = rel.file_name().map_or_else(|| rel.as_os_str().to_os_string(), |n| n.to_os_string());
        let renamed = format!("{id}-{name}", name = name.to_string_lossy());
        to = rel.parent().map_or_else(|| PathBuf::from(&renamed), |parent| parent.join(&renamed));
        if let Err(error) = tokio::fs::remove_file(dir.join(&to)).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(failed(from, &error));
        }
    }
    let target = dir.join(&to);
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| failed(from, &e))?;
    }
    tokio::fs::rename(from, &target).await.map_err(|e| failed(from, &e))?;
    Ok(to)
}

#[derive(Debug, Default)]
pub(in crate::core) struct Merges {
    groups: HashMap<(UserId, String, PathBuf), Group>,
    incoming: HashMap<TaskId, Vec<FileEntry>>,
}

#[derive(Debug)]
struct Group {
    total: u32,
    tasks: Vec<TaskId>,
}

enum Claimed {
    Move(TaskId),
    Last,
    Lone,
    Wait,
}

impl Merges {
    pub(super) fn join(&mut self, id: TaskId, spec: &TaskSpec) {
        let Some(merge) = &spec.opts.merge else { return };
        let Some(folder) = folder(spec) else {
            return self.skip(spec.owner, &merge.group, 1);
        };
        for (key, group) in &mut self.groups {
            if key.0 == spec.owner && key.1 == merge.group && key.2 != folder {
                group.total = group.total.saturating_sub(1);
            }
        }
        self.groups
            .entry((spec.owner, merge.group.clone(), folder))
            .or_insert(Group { total: merge.total, tasks: Vec::new() })
            .tasks
            .push(id);
    }

    pub(super) fn skip(&mut self, owner: UserId, group: &str, items: u32) {
        for (key, entry) in &mut self.groups {
            if key.0 == owner && key.1 == group {
                entry.total = entry.total.saturating_sub(items);
            }
        }
    }

    pub(super) fn leave(&mut self, id: TaskId) {
        self.groups.retain(|_, group| {
            if group.tasks.contains(&id) {
                group.tasks.retain(|&task| task != id);
                group.total = group.total.saturating_sub(1);
            }
            !group.tasks.is_empty()
        });
        self.incoming.remove(&id);
    }

    fn claim(&mut self, id: TaskId) -> Claimed {
        let Some(key) = self.groups.iter().find_map(|(key, g)| g.tasks.contains(&id).then(|| key.clone())) else {
            return Claimed::Lone;
        };
        let Some(group) = self.groups.get_mut(&key) else { return Claimed::Lone };
        if group.total > 1 && group.tasks.len() == 1 {
            return Claimed::Wait;
        }
        group.tasks.retain(|&task| task != id);
        group.total = group.total.saturating_sub(1);
        match (group.total, group.tasks.first().copied()) {
            (_, None) => {
                self.groups.remove(&key);
                Claimed::Last
            }
            (0, Some(_)) => Claimed::Last,
            (_, Some(dest)) => Claimed::Move(dest),
        }
    }
}

impl Tasks {
    pub(super) async fn merged(&self, ctx: &TaskCtx, spec: &TaskSpec, files: FileSet) -> Result<FileSet, TaskError> {
        let Some(folder) = folder(spec) else { return Ok(files) };
        let own = own(ctx, &files);
        let base = Path::new(MERGE).join(&folder);
        loop {
            let moving = self.moving.lock().await;
            let claim = {
                let mut table = self.lock();
                table.merges.claim(ctx.id)
            };
            if matches!(claim, Claimed::Wait) {
                drop(moving);
                if ctx.cancel.run_until_cancelled(tokio::time::sleep(POLL)).await.is_none() {
                    return Err(TaskError::Cancelled);
                }
                continue;
            }
            let incoming = self.lock().merges.incoming.remove(&ctx.id).unwrap_or_default();
            match claim {
                Claimed::Lone if spec.opts.seed.is_some() => return Ok(files),
                Claimed::Lone | Claimed::Last => {
                    let dir = ctx.folder.join(&base);
                    let mut gathered = Vec::new();
                    for (from, rel, size, kind) in &own {
                        let to = move_into(ctx.id, from, &dir, rel).await?;
                        gathered.push(FileEntry::new(base.join(&to), *size, *kind));
                    }
                    gathered.extend(incoming);
                    let first = folder
                        .components()
                        .next()
                        .map_or_else(String::new, |c| c.as_os_str().to_string_lossy().into_owned());
                    ctx.progress.update_detail(|d| d.name = first);
                    return Ok(FileSet { files: gathered, base: MERGE.into(), source: files.source });
                }
                Claimed::Move(dest) => {
                    let root = self.downloads.join(dest.to_string());
                    let mut moved = Vec::new();
                    for (from, rel, size, kind) in &own {
                        let to = move_into(ctx.id, from, &root.join(&base), rel).await?;
                        moved.push(FileEntry::new(base.join(&to), *size, *kind));
                    }
                    for entry in &incoming {
                        let from = ctx.folder.join(&entry.path);
                        let to = move_into(ctx.id, &from, &root, &entry.path).await?;
                        moved.push(FileEntry::new(to, entry.size, entry.kind));
                    }
                    self.lock().merges.incoming.entry(dest).or_default().extend(moved);
                    drop(moving);
                    let detail = ctx.progress.snapshot().detail.name;
                    let name = if detail.is_empty() { files.name().unwrap_or_default() } else { detail };
                    return Err(TaskError::Failed {
                        key: "pipeline.merge_waiting".into(),
                        args: vec![("name".into(), name)],
                        detail: format!("moved into task {dest}"),
                        links: Vec::new(),
                    });
                }
                Claimed::Wait => continue,
            }
        }
    }
}

#[cfg(test)]
mod tests;
