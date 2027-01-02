//! HatchZip: extracts in place, freeing the archive as files come out, for a disk without room for both. `judge`:
//! refuses links, escaping paths, a started extraction and totals over the limit before anything changes; `extract`:
//! has the whole archive checked first; `Watch`: progress lines, and whether a stopped run used the archive up.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use async_trait::async_trait;
use rmlx_tools::process::{self, Finished, Run};
use rmlx_tools::{Host, files, versions};
use rmlx_types::{Accept, ExtractJob, Extractor, FileEntry, FileSet, Provider, TaskCtx, TaskError};
use serde_json::Value;

use super::extract::{entries, links, written};
use super::{arg, cpu_limit, stdin};
use crate::{failed, gib, over_limit, read, unsafe_entry, wrong_password};

#[derive(Debug)]
pub(crate) struct HatchZip(PathBuf);

impl HatchZip {
    pub(crate) fn new(host: &Host) -> Option<Self> {
        host.tools.find("hatchzip").map(Self)
    }

    async fn run(
        &self,
        mut args: Vec<OsString>,
        job: &ExtractJob,
        ctx: &TaskCtx,
        on_line: impl FnMut(&str) + Send,
    ) -> Result<Finished, TaskError> {
        let stdin = stdin(job.password.as_ref(), 1);
        if !stdin.is_empty() {
            args.push("--password-stdin".into());
        }
        let dir = std::path::absolute(&ctx.folder).map_err(failed)?;
        let run = Run { args, stdin, cpu: cpu_limit(&*ctx.settings), ..Run::new(&self.0, dir) };
        let ran = ctx.cancel.run_until_cancelled(process::run(run, on_line)).await;
        ran.ok_or(TaskError::Cancelled)?.map_err(failed)
    }
}

impl Provider for HatchZip {
    fn id(&self) -> &str {
        "hatchzip"
    }
}

#[async_trait]
impl Extractor for HatchZip {
    fn handles(&self, _: &FileEntry) -> Accept {
        Accept::Yes(1)
    }

    async fn extract(&self, job: &ExtractJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let archive = arg(ctx, &job.archive.path)?;
        let mut listing = String::new();
        let listed =
            self.run(vec!["list".into(), "--json".into(), archive.clone()], job, ctx, |l| listing.push_str(l)).await?;
        if !listed.status.success() {
            return Err(refused(&listed));
        }
        judge(&listing, job.limit)?;
        ctx.progress.update_detail(|d| d.engine = format!("HatchZip v{}", versions::get("HatchZip")));
        let into = ctx.folder.join(&job.into);
        fs::create_dir_all(&into).map_err(failed)?;
        let before: BTreeSet<PathBuf> = files::walk(&into).map_err(failed)?.into_iter().collect();
        let keep = gib(&*ctx.settings, "STORAGE_LIMIT").unwrap_or(0).to_string();
        let mut watch = Watch { size: read::archive_size(&ctx.folder, &job.archive.path), ..Watch::default() };
        let ran = self
            .run(args(archive, arg(ctx, &job.into)?, keep.into()), job, ctx, |line| {
                ctx.progress.advance(watch.line(line));
            })
            .await;
        match ran {
            Ok(done) if done.status.success() => {}
            Err(TaskError::Cancelled) => return Err(TaskError::Cancelled),
            stopped if watch.used_up => {
                let detail = stopped.map_or_else(|e| e.to_string(), |done| detail(&done));
                return Err(TaskError::failed("archive.used_up", detail));
            }
            stopped => return Err(stopped.map_or_else(|e| e, |done| refused(&done))),
        }
        if let Some(link) = links(&into).first() {
            return Err(unsafe_entry(format!("HatchZip left the link {}", link.display())));
        }
        Ok(entries(&ctx.folder, written(&into, &before).map_err(failed)?))
    }
}

fn args(archive: OsString, into: OsString, keep_free: OsString) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["extract".into(), archive, "-o".into(), into];
    args.extend(["--yes", "--progress-json", "--verify-first", "--keep-both", "--no-checksum-file"].map(Into::into));
    args.extend(["--keep-free".into(), keep_free]);
    args
}

fn detail(done: &Finished) -> String {
    format!("{}: {}", done.status, done.stderr.trim())
}

fn refused(done: &Finished) -> TaskError {
    match done.status.code() {
        Some(4) => TaskError::failed("archive.damaged", detail(done)),
        Some(5) => wrong_password(detail(done)),
        _ => failed(detail(done)),
    }
}

fn judge(listing: &str, limit: Option<u64>) -> Result<(), TaskError> {
    let listing: Value = serde_json::from_str(listing).map_err(failed)?;
    let archive = &listing["archives"][0];
    if archive["state"] != "fresh" {
        return Err(failed("an extraction of this archive was already started"));
    }
    let mut total = 0u64;
    for entry in archive["entries"].as_array().ok_or_else(|| failed("HatchZip listed no entries"))? {
        let path = entry["path"].as_str().unwrap_or_default();
        read::safe(path)?;
        if entry["kind"] != "file" && entry["kind"] != "directory" {
            return Err(unsafe_entry(format!("{path} is a link")));
        }
        let size = entry["size_bytes"].as_u64().ok_or_else(|| failed(format!("the size of {path} is unknown")))?;
        total = total.saturating_add(size);
    }
    match limit {
        Some(limit) if total > limit => Err(over_limit(limit)),
        _ => Ok(()),
    }
}

#[derive(Debug, Default)]
struct Watch {
    size: u64,
    counted: u64,
    used_up: bool,
}

impl Watch {
    fn line(&mut self, line: &str) -> u64 {
        let event: Value = serde_json::from_str(line).unwrap_or_default();
        match event["event"].as_str() {
            Some("extracting") => {
                self.used_up = true;
                let (done, total) = (event["bytes_done"].as_u64(), event["total_bytes"].as_u64());
                let share =
                    u128::from(self.size) * u128::from(done.unwrap_or(0)) / u128::from(total.unwrap_or(0).max(1));
                let now = u64::try_from(share).unwrap_or(self.size).min(self.size).max(self.counted);
                now - std::mem::replace(&mut self.counted, now)
            }
            Some("error") => {
                self.used_up = event["progress_saved"].as_bool().unwrap_or(self.used_up);
                0
            }
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests;
