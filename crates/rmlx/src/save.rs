//! "Save to this PC" on the web Downloads page: a finished task's files go to `saved/`, for the owner only.
//! `uploader`: builds it; `save`: copies without replacing existing files; `free`: picks an unused name. Limit:
//! copying needs twice the disk space.

use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_frontend_web::pages::tasks::SAVE;
use rmlx_tools::files;
use rmlx_types::{
    Accept, Destination, Provider, Role, StoredLookup, TaskCtx, TaskError, UploadJob, Uploaded, Uploader,
};

pub fn uploader() -> Arc<dyn Uploader> {
    Arc::new(Save(SAVE.into()))
}

struct Save(PathBuf);

impl Provider for Save {
    fn id(&self) -> &str {
        SAVE
    }
}

fn owner_only(job: &UploadJob) -> Result<(), TaskError> {
    if job.role == Role::Owner { Ok(()) } else { Err(TaskError::failed("auth.owner_only", "save to this PC")) }
}

#[async_trait]
impl Uploader for Save {
    fn accepts(&self, dest: &Destination) -> Accept {
        match dest {
            Destination::Ext { provider, .. } if provider == SAVE => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn preflight(&self, job: &UploadJob, _: &dyn StoredLookup) -> Result<(), TaskError> {
        owner_only(job)
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        owner_only(job)?;
        let failed = |e: String| TaskError::failed("core.unavailable", e);
        let (root, folder, base, cancel) =
            (self.0.clone(), ctx.folder.clone(), job.files.base.clone(), ctx.cancel.clone());
        let paths: Vec<PathBuf> = job.files.files.iter().map(|f| f.path.clone()).collect();
        let saved = tokio::task::spawn_blocking(move || save(&root, &folder, &base, &paths, || cancel.is_cancelled()));
        saved.await.map_err(|e| failed(e.to_string()))?.map_err(|e| failed(e.to_string()))?;
        Ok(Uploaded { file_count: u32::try_from(job.files.files.len()).unwrap_or(u32::MAX), ..Uploaded::default() })
    }
}

fn save(root: &Path, folder: &Path, base: &Path, paths: &[PathBuf], cancelled: impl Fn() -> bool) -> io::Result<()> {
    std::fs::create_dir_all(root)?;
    let mut tops: Vec<(PathBuf, PathBuf)> = Vec::new();
    for path in paths {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let rel = path.strip_prefix(folder).unwrap_or(path);
        let under = rel.strip_prefix(base).unwrap_or(rel);
        let Some(Component::Normal(top)) = under.components().next() else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let top = PathBuf::from(top);
        let to = match tops.iter().find(|(from, _)| *from == top) {
            Some((_, to)) => to.clone(),
            None => {
                let to = free(root, &top);
                tops.push((top.clone(), to.clone()));
                to
            }
        };
        let rest = under.strip_prefix(&top).unwrap_or(Path::new(""));
        let to = if rest.as_os_str().is_empty() { to } else { to.join(rest) };
        let mut from = files::beneath(folder, rel)?;
        io::copy(&mut from, &mut files::create(root, &to, false)?)?;
    }
    Ok(())
}

fn free(root: &Path, top: &Path) -> PathBuf {
    let taken = |name: &Path| root.join(name).symlink_metadata().is_ok();
    if !taken(top) {
        return top.to_owned();
    }
    let stem = top.file_stem().unwrap_or_default().to_string_lossy();
    let ext = top.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2u32..).map(|n| PathBuf::from(format!("{stem} ({n}){ext}"))).find(|name| !taken(name)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_download_keeps_the_first_and_nothing_leaves_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (task, root) = (dir.path().join("task"), dir.path().join("saved"));
        std::fs::create_dir_all(task.join("show")).unwrap();
        std::fs::write(task.join("a.mkv"), "one").unwrap();
        std::fs::write(task.join("show/1.mkv"), "ep").unwrap();
        let paths = [PathBuf::from("a.mkv"), task.join("show/1.mkv")];
        save(&root, &task, Path::new(""), &paths, || false).unwrap();
        std::fs::write(task.join("a.mkv"), "two").unwrap();
        save(&root, &task, Path::new(""), &paths, || false).unwrap();
        let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
        assert_eq!((read("a.mkv"), read("a (2).mkv")), ("one".into(), "two".into()));
        assert_eq!((read("show/1.mkv"), read("show (2)/1.mkv")), ("ep".into(), "ep".into()));
        assert!(save(&root, &task, Path::new(""), &["../x".into()], || false).is_err());
    }
}
