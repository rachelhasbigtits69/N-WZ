//! `rmlx migrate` and the WZML-X import before the first start loads config. `on_start`: imports when RMLX's database
//! is empty or an import stopped; `command`: the subcommand, `--dry-run` never opening RMLX's database; `save`:
//! owner-only config and report, never overwriting `config.toml`.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use rmlx_migrate::Imported;
use rmlx_store::Store;
use tracing::info;

const REPORT: &str = "migrate-report.txt";

#[derive(Debug, Clone, Copy, Default)]
pub struct Flags {
    pub dry_run: bool,
    pub force: bool,
}

impl Flags {
    pub fn parse(args: impl Iterator<Item = String>) -> anyhow::Result<Self> {
        let mut flags = Self::default();
        for arg in args {
            match arg.as_str() {
                "--dry-run" => flags.dry_run = true,
                "--force" => flags.force = true,
                other => anyhow::bail!("unknown flag {other:?}: rmlx migrate [--dry-run | --force]"),
            }
        }
        anyhow::ensure!(!(flags.dry_run && flags.force), "--dry-run and --force can't be used together");
        Ok(flags)
    }
}

pub struct Start<'a> {
    pub data: &'a Path,
    pub config: &'a Path,
    pub toml: &'a str,
    pub url: Option<&'a str>,
    pub token: Option<&'a str>,
    pub env: &'a HashMap<String, String>,
}

#[cfg_attr(not(feature = "mongo"), expect(dead_code, reason = "only a MongoDB build imports"))]
fn bot_id(token: Option<&str>) -> Option<&str> {
    let (id, _) = token?.split_once(':')?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

#[cfg_attr(not(feature = "mongo"), expect(dead_code, reason = "only a MongoDB build imports"))]
fn save(imported: Imported, start: &Start<'_>) -> anyhow::Result<String> {
    if let Some(toml) = imported.config_toml {
        private(start.config, &toml, true)?;
    }
    let report = imported.report.to_string();
    private(&start.data.join(REPORT), &report, false)?;
    info!("WZML-X data imported:\n{report}");
    Ok(report)
}

fn private(path: &Path, text: &str, new: bool) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true);
    if new {
        options.create_new(true);
    } else {
        options.create(true).truncate(true);
    }
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

#[cfg(feature = "mongo")]
async fn source(url: &str, bot: &str) -> anyhow::Result<rmlx_migrate::Wzmlx> {
    Ok(rmlx_migrate::Wzmlx::from_mongo(url, &[rmlx_migrate::partition(bot), bot.to_owned()]).await?)
}

pub async fn on_start(start: &Start<'_>, store: &Arc<dyn Store>) -> anyhow::Result<String> {
    #[cfg(feature = "mongo")]
    if let (Some(url), Some(bot)) = (start.url, bot_id(start.token))
        && rmlx_migrate::wanted(&**store).await?
    {
        let job =
            rmlx_migrate::Job { bot, toml: start.config.exists().then_some(start.toml), env: start.env, force: false };
        if let Some(imported) = rmlx_migrate::import(&source(url, bot).await?, Arc::clone(store), &job).await? {
            save(imported, start)?;
            return Ok(fs::read_to_string(start.config)?);
        }
    }
    #[cfg(not(feature = "mongo"))]
    let _ = (store, start.url, start.token, start.env);
    Ok(start.toml.to_owned())
}

pub async fn command(flags: Flags, start: &Start<'_>, store: Option<Arc<dyn Store>>) -> anyhow::Result<ExitCode> {
    #[cfg(not(feature = "mongo"))]
    {
        let _ = (flags, start, store);
        anyhow::bail!("`rmlx migrate` reads WZML-X's MongoDB, and this build has no `mongo` feature");
    }
    #[cfg(feature = "mongo")]
    {
        use anyhow::Context as _;
        let url = start.url.context("rmlx migrate needs DATABASE_URL: WZML-X's data is in its MongoDB")?;
        let bot = bot_id(start.token).context("rmlx migrate needs BOT_TOKEN to find this bot's WZML-X data")?;
        let wzmlx = source(url, bot).await?;
        let toml = start.config.exists().then_some(start.toml);
        let job = rmlx_migrate::Job { bot, toml, env: start.env, force: flags.force };
        let report = match store {
            None => {
                rmlx_migrate::dry_run(&wzmlx, &job, &start.data.join("migrate-dry-run")).await?.map(|r| r.to_string())
            }
            Some(store) => rmlx_migrate::import(&wzmlx, store, &job).await?.map(|i| save(i, start)).transpose()?,
        };
        let shown = report.unwrap_or_else(|| {
            "Nothing imported: no WZML-X data for this bot, or RMLX's database isn't empty (use --force)".into()
        });
        writeln!(io::stdout(), "{shown}")?;
        Ok(ExitCode::SUCCESS)
    }
}

#[cfg(test)]
mod tests {
    use super::Flags;

    #[test]
    fn flags_are_read() {
        let flags = |args: &[&str]| Flags::parse(args.iter().map(|&a| a.to_owned()));
        assert!(flags(&["--dry-run"]).unwrap().dry_run);
        assert!(flags(&["--force"]).unwrap().force);
        assert!(flags(&["--dry-run", "--force"]).is_err());
        assert!(flags(&["--yes"]).is_err());
    }
}
