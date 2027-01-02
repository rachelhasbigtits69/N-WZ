//! The `-j` step: joins numbered parts in a folder's top level, unless the first is a 7z or zip. `plan`: gapless parts
//! per name; `concat`: writes them; only folders are joined.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use rmlx_types::{FileSet, Step, StepId, TaskCtx, TaskError, TaskView};

use super::{listing, rescan, root};
use crate::failed;
use crate::meter::blocking;

const ARCHIVES: [&str; 2] = ["application/x-7z-compressed", "application/zip"];

#[derive(Debug)]
pub(crate) struct Join;

fn plan(dir: &Path, names: &[String]) -> Vec<(String, Vec<String>)> {
    let mut joins = Vec::new();
    for second in names {
        let Some((target, n)) = second.rsplit_once('.') else { continue };
        if n.len() < 2 || !n.ends_with('2') || !n[..n.len() - 1].bytes().all(|b| b == b'0') {
            continue;
        }
        let mime = infer::get_from_path(dir.join(second)).ok().flatten().map(|t| t.mime_type());
        if mime.is_some_and(|m| ARCHIVES.contains(&m)) {
            continue;
        }
        let mut parts: Vec<(u64, &String)> = names
            .iter()
            .filter_map(|name| {
                let n = name.strip_prefix(target)?.strip_prefix('.')?;
                (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then(|| (n.parse().unwrap_or(0), name))
            })
            .collect();
        parts.sort();
        if parts.iter().enumerate().all(|(i, (n, _))| *n == i as u64 + 1) {
            joins.push((target.to_owned(), parts.into_iter().map(|(_, name)| name.clone()).collect()));
        } else {
            tracing::warn!(target, "parts missing, so not joined");
        }
    }
    joins
}

#[async_trait]
impl Step for Join {
    fn id(&self) -> StepId {
        StepId::Join
    }

    fn provider(&self) -> &str {
        "archive"
    }

    fn wanted(&self, task: TaskView<'_>) -> bool {
        task.spec.opts.join
    }

    async fn run(&self, _: TaskView<'_>, ctx: &TaskCtx, files: FileSet) -> Result<FileSet, TaskError> {
        let Some(root) = root(&files).filter(|r| !files.is_single_file() && ctx.folder.join(r).is_dir()) else {
            return Ok(files);
        };
        let dir = ctx.folder.join(&root);
        let joins = plan(&dir, &listing(&dir));
        if joins.is_empty() {
            tracing::warn!("no files to join");
            return Ok(files);
        }
        let total =
            joins.iter().flat_map(|(_, parts)| parts).filter_map(|p| dir.join(p).metadata().ok()).map(|m| m.len());
        ctx.progress.set_total(total.sum());
        let rel = root.clone();
        let joined = blocking(ctx, move |meter| {
            let dir = meter.folder().join(&rel);
            let mut joined = Vec::new();
            for (target, parts) in joins {
                match concat(meter, &dir, &target, &parts) {
                    Ok(()) => joined.push(parts),
                    Err(e) => {
                        meter.check().map_err(failed)?;
                        tracing::warn!(%e, target, "join failed");
                        _ = fs::remove_file(dir.join(&target));
                    }
                }
            }
            Ok(joined)
        })
        .await?;
        for part in joined.iter().flatten() {
            _ = fs::remove_file(dir.join(part));
        }
        Ok(rescan(&ctx.folder, files, &root, std::slice::from_ref(&root), StepId::Join))
    }
}

fn concat(meter: &crate::meter::Meter, dir: &Path, target: &str, parts: &[String]) -> io::Result<()> {
    let mut out = File::create(dir.join(target))?;
    for part in parts {
        let input = rmlx_tools::files::beneath(dir, &PathBuf::from(part))?;
        io::copy(&mut meter.counted(input), &mut out)?;
    }
    out.sync_all()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::plan;

    #[test]
    fn numbered_parts_join_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let names =
            ["x.bin.001", "x.bin.002", "x.bin.003", "x.bin.010", "y.7z.001", "y.7z.002", "z.mkv.001", "z.mkv.003"];
        for name in names {
            fs::write(dir.path().join(name), name).unwrap();
        }
        fs::write(dir.path().join("y.7z.002"), b"7z\xbc\xaf\x27\x1c\x00\x04").unwrap();
        let names: Vec<String> = names.map(str::to_owned).into();
        assert_eq!(plan(dir.path(), &names), []);
        let names: Vec<String> = names.into_iter().filter(|n| n != "x.bin.010").collect();
        let joins = plan(dir.path(), &names);
        assert_eq!(joins, [("x.bin".to_owned(), vec!["x.bin.001".to_owned(), "x.bin.002".into(), "x.bin.003".into()])]);
    }
}
