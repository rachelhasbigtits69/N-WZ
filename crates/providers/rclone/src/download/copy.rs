//! `rclone copy` into the task folder. `args`: with `-L`, task flags, Drive throttling when none; `copy`: runs it,
//! using service accounts where they apply.

use std::path::Path;

use rmlx_types::{DownloadJob, Settings, TaskCtx, TaskError};

use crate::config::{Config, Target};
use crate::service_accounts::{self, Accounts};
use crate::{flags, progress};

const DRIVE: [&str; 9] = [
    "--drive-acknowledge-abuse",
    "--drive-chunk-size",
    "128M",
    "--tpslimit",
    "1",
    "--tpslimit-burst",
    "1",
    "--transfers",
    "1",
];

#[must_use]
fn args(settings: &dyn Settings, config: &Path, source: &str, dest: &Path, flags: &str, drive: bool) -> Vec<String> {
    let mut args = flags::transfer("copy", config, source, &dest.display().to_string(), settings);
    args.push("-L".into());
    if drive && flags.is_empty() {
        args.extend(DRIVE.map(str::to_owned));
    }
    args.extend(flags::parse(flags));
    args
}

pub(super) async fn copy(
    program: &Path,
    job: &DownloadJob,
    ctx: &TaskCtx,
    config: &Config,
    target: &Target,
    path: &str,
    dest: &Path,
) -> Result<(), TaskError> {
    let flags = flags::chosen(job.opts.rclone_flags.as_deref(), &*ctx.settings);
    let drive = config.get(&target.remote, "type") == Some("drive");
    let mut accounts = Accounts::prepare(ctx, config, target).await?;
    let conf = accounts.as_ref().map_or_else(|| config.path.clone(), |a| a.config.clone());
    let ran = service_accounts::rotate(accounts.as_mut(), &target.remote, |remote| {
        let args = args(&*ctx.settings, &conf, &format!("{remote}:{path}"), dest, &flags, drive);
        let conf = conf.clone();
        async move { progress::transfer(program, ctx, &conf, args).await }
    })
    .await?;
    if ran.ok {
        return Ok(());
    }
    let error = match ran.stderr.as_str() {
        "" if service_accounts::wanted(ctx, config, target) => {
            "Mostly your service accounts don't have access to this drive!".to_owned()
        }
        stderr => stderr.chars().take(4000).collect(),
    };
    tracing::error!(%error, "rclone copy failed");
    Err(progress::failed(&error))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rmlx_types::{OptionValue, Settings};

    use super::args;

    struct NoSettings;

    impl Settings for NoSettings {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }

    #[test]
    fn a_download_follows_links_and_throttles_drive_only_without_flags() {
        let (conf, dest) = (Path::new("c.conf"), Path::new("out"));
        let drive = args(&NoSettings, conf, "gd:a", dest, "", true).join(" ");
        assert_eq!(
            drive,
            "copy --fast-list --config c.conf -P gd:a out --retries-sleep 3s --ignore-case --low-level-retries 1 -M \
             --exclude *.{aria2,!qB} -L --drive-acknowledge-abuse --drive-chunk-size 128M --tpslimit 1 \
             --tpslimit-burst 1 --transfers 1"
        );
        let flagged = args(&NoSettings, conf, "gd:a", dest, "--transfers:4", true);
        assert_eq!(flagged[flagged.len() - 2..], ["-L", "--transfers=4"]);
        assert!(!args(&NoSettings, conf, "s3:a", dest, "", false).iter().any(|a| a.starts_with("--drive")));
    }
}
