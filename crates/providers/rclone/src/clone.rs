//! The rclone cloner: server-side `copy` or `sync` between remotes of one config, using the bot's `RCLONE_PATH`
//! program. `send`: stat, transfer, count; `args`: the command, never `-L`; `capture`, `json`: read rclone output.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{
    Accept, CloneJob, Cloner, Content, Destination, Link, LinkKind, Provider, Settings, Source, TaskCtx, TaskError,
    Uploaded,
};
use serde_json::Value;

use crate::config::{Config, Target};
use crate::flags;
use crate::progress::{self, Ran};
use crate::upload::{command, link};

const ENGINE: &str = "RClone";
const DRIVE: [&str; 7] = ["--drive-acknowledge-abuse", "--tpslimit", "3", "--tpslimit-burst", "1", "--transfers", "3"];

pub(crate) fn cloner(host: &Host) -> Arc<dyn Cloner> {
    let program = host.tools.find("rclone").unwrap_or_else(|| "rclone".into());
    Arc::new(RcloneClone::new(program, Arc::clone(&host.settings)))
}

pub struct RcloneClone {
    program: PathBuf,
    bot: Arc<dyn Settings>,
}

impl fmt::Debug for RcloneClone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RcloneClone").field("program", &self.program).finish_non_exhaustive()
    }
}

impl RcloneClone {
    #[must_use]
    pub fn new(program: PathBuf, bot: Arc<dyn Settings>) -> Self {
        Self { program, bot }
    }

    async fn send(&self, job: &CloneJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let text = match &job.source {
            Source::RclonePath(text) => text.as_str(),
            _ => "",
        };
        let source = Target::parse(text)
            .ok_or_else(|| TaskError::with_args("dl_rclone.bad_path", &[("path", text)], "no remote:path"))?;
        let place = command::place(&job.dest, job.role, &*ctx.settings, &*self.bot)?;
        if source.own != place.target.own {
            return Err(TaskError::failed(
                "ul_rclone.same_config",
                "the source and the destination use different configs",
            ));
        }
        let config =
            Config::load(ctx, &source, job.authority.owner_cloud && place.owner_cloud, job.owner, job.role).await?;
        let name = if source.own { format!("rclone/{}.conf", job.owner.0) } else { "rclone.conf".to_owned() };
        let no_remote = [("path", name.as_str()), ("remote", place.target.remote.as_str())];
        if config.remote(&place.target.remote).is_none() {
            return Err(TaskError::with_args("dl_rclone.no_remote", &no_remote, "no such section"));
        }
        config.reach(ctx, &place.target, job.role).await?;

        let conf = config.path.display().to_string();
        let path = source.path.trim_matches('/');
        let source_arg = format!("{}:{path}", source.remote);
        let stat = ["lsjson", "--fast-list", "--stat", "--no-modtime", "--config", &conf, &source_arg];
        let (ran, out) = capture(&self.program, ctx, &config, &stat).await?;
        if !ran.ok {
            let error: String = ran.stderr.chars().take(4000).collect();
            let args = [("path", source_arg.as_str()), ("error", error.as_str())];
            return Err(TaskError::with_args("ul_rclone.stat_failed", &args, error.clone()));
        }
        let stat = json(&out)?;
        let is_dir = stat["IsDir"].as_bool().unwrap_or(false);
        let given = job.opts.name.as_deref().filter(|n| !n.is_empty());
        let last = path.rsplit('/').next().filter(|part| !part.is_empty());
        let name = given.or(last).unwrap_or(&source.remote).to_owned();
        let mime = if is_dir { "Folder" } else { stat["MimeType"].as_str().unwrap_or_default() };
        ctx.progress.update_detail(|d| {
            d.name.clone_from(&name);
            d.engine = ENGINE.into();
        });
        tracing::info!(%name, source = %source_arg, "Clone Started");

        let (remote, dest_path) = (place.target.remote.as_str(), place.target.path.trim_matches('/').to_owned());
        let under = |name: &str| {
            if dest_path.is_empty() { name.to_owned() } else { format!("{dest_path}/{name}") }
        };
        let copy_path = if is_dir { under(&name) } else { dest_path.clone() };
        let copy_dest = format!("{remote}:{copy_path}");
        let flags = flags::chosen(job.opts.rclone_flags.as_deref(), &*ctx.settings);
        let drive = config.get(&source.remote, "type") == Some("drive");
        let method = if job.opts.sync { "sync" } else { "copy" };
        let list = args(&*ctx.settings, method, &config.path, &source_arg, &copy_dest, &flags, drive);
        let ran = progress::transfer(&self.program, ctx, &config.path, list).await?;
        if !ran.ok {
            let error: String = ran.stderr.chars().take(4000).collect();
            tracing::error!(%error, "rclone clone failed");
            return Err(TaskError::with_args("ul_rclone.failed", &[("error", error.as_str())], error.clone()));
        }
        let final_path = if is_dir { copy_path } else { under(&name) };
        let destination = format!("{remote}:{final_path}");

        let files = ["lsf", "--fast-list", "-R", "--files-only", "--config", &conf, &destination];
        let dirs = ["lsf", "--fast-list", "-R", "--dirs-only", "--config", &conf, &destination];
        let sized = ["size", "--fast-list", "--json", "--config", &conf, &destination];
        let (files, dirs, sized) = tokio::try_join!(
            capture(&self.program, ctx, &config, &files),
            capture(&self.program, ctx, &config, &dirs),
            capture(&self.program, ctx, &config, &sized),
        )?;
        if let Some(failed) = [&files.0, &dirs.0, &sized.0].into_iter().find(|ran| !ran.ok) {
            let error: String = failed.stderr.chars().take(4000).collect();
            let args = [("path", destination.as_str()), ("error", error.as_str())];
            return Err(TaskError::with_args("ul_rclone.stat_failed", &args, error.clone()));
        }
        let lines = |out: &str| u32::try_from(out.lines().filter(|l| !l.is_empty()).count()).unwrap_or(u32::MAX);
        let (file_count, folder_count) = (lines(&files.1), lines(&dirs.1));
        let size = json(&sized.1)?["bytes"].as_u64().unwrap_or(0);

        ctx.progress.set_total(size);
        ctx.progress.set_done(size);
        let item = link::Uploaded { remote, path: &final_path, name: &name, folder: is_dir };
        let url = link::link(&self.program, ctx, &config, &item).await?;
        tracing::info!(%name, "Cloning Done");
        let links = url.map(|url| Link { name: name.clone(), url, kind: LinkKind::Cloud, size: Some(size) });
        Ok(Uploaded {
            links: links.into_iter().collect(),
            content: Some(if is_dir { Content::Folder } else { Content::Mime(mime.to_owned()) }),
            file_count,
            folder_count,
            path: Some(destination),
            ..Uploaded::default()
        })
    }
}

impl Provider for RcloneClone {
    fn id(&self) -> &str {
        "rclone"
    }

    fn requires(&self) -> &[&str] {
        &["rclone"]
    }
}

#[async_trait]
impl Cloner for RcloneClone {
    fn accepts(&self, source: &Source, dest: &Destination) -> Accept {
        match (source, dest) {
            (Source::RclonePath(_), Destination::Rclone { .. }) => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn copy(&self, job: &CloneJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let out = self.send(job, ctx).await;
        ctx.progress.set_speed(0);
        out
    }
}

#[must_use]
fn args(
    settings: &dyn Settings,
    method: &str,
    config: &Path,
    source: &str,
    dest: &str,
    flags: &str,
    drive: bool,
) -> Vec<String> {
    let mut args = flags::transfer(method, config, source, dest, settings);
    args.extend(flags::parse(flags).into_iter().filter(|flag| !command::follows_links(flag)));
    if drive && flags.is_empty() {
        args.extend(DRIVE.map(str::to_owned));
    }
    args
}

async fn capture(program: &Path, ctx: &TaskCtx, config: &Config, list: &[&str]) -> Result<(Ran, String), TaskError> {
    let mut out = String::new();
    let owned = list.iter().map(|a| (*a).to_owned()).collect();
    let ran = progress::run(program, ctx, &config.path, owned, |line| {
        out.push_str(line);
        out.push('\n');
    })
    .await?;
    Ok((ran, out))
}

fn json(text: &str) -> Result<Value, TaskError> {
    serde_json::from_str(text).map_err(|e| {
        let error = e.to_string();
        TaskError::with_args("dl_rclone.json", &[("error", error.as_str())], error.clone())
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rmlx_types::{OptionValue, Settings};

    use super::{DRIVE, args};

    struct With(Vec<(&'static str, OptionValue)>);

    impl Settings for With {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())
        }
    }

    #[test]
    fn copy_and_sync_argument_lists() {
        let (none, conf) = (With(vec![]), Path::new("c.conf"));
        let copy = args(&none, "copy", conf, "gd:Films", "gd:Mirrors/x", "", true).join(" ");
        assert_eq!(
            copy,
            "copy --fast-list --config c.conf -P gd:Films gd:Mirrors/x --retries-sleep 3s --ignore-case \
             --low-level-retries 1 -M --exclude *.{aria2,!qB} --drive-acknowledge-abuse --tpslimit 3 \
             --tpslimit-burst 1 --transfers 3"
        );
        let sync = args(&none, "sync", conf, "gd:Films", "gd:Mirrors", "", true);
        assert_eq!(&sync[..2], ["sync", "--fast-list"]);
        assert_eq!(&sync[sync.len() - DRIVE.len()..], DRIVE);
        let flagged = args(&none, "copy", conf, "gd:Films", "gd:Mirrors", "--transfers:4|-L", true);
        assert_eq!(&flagged[flagged.len() - 1..], ["--transfers=4"]);
        assert!(!flagged.iter().any(|a| a.contains("acknowledge-abuse") || a.starts_with("--tpslimit")));
        for list in [sync, flagged] {
            assert!(!list.iter().any(|a| a == "-L" || a.contains("copy-links")), "never -L");
        }
    }
}
