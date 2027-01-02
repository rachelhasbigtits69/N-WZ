//! Swaps the new binary in, keeping `rmlx.bak`, and restores it if the new one doesn't answer `--version` correctly.
//! `replace`: the rename; `install`: swap and probe; `rollback`: `rmlx rollback`, itself reversible, with the database of before
//! the update when the older program can't read today's.

use std::fs;
use std::io;
use std::path::Path;

use rmlx_types::UpdateError;
use semver::Version;
use tracing::warn;

use super::Probe;

fn replace(current: &Path, with: &Path, keep: &Path) -> io::Result<()> {
    match fs::remove_file(keep) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    #[cfg(unix)]
    {
        fs::hard_link(current, keep)?;
        fs::rename(with, current)
    }
    #[cfg(not(unix))]
    {
        fs::rename(current, keep)?;
        fs::rename(with, current).inspect_err(|_| {
            let _ = fs::rename(keep, current);
        })
    }
}

pub(super) async fn install(exe: &Path, version: &str, probe: &Probe) -> Result<(), UpdateError> {
    let (new, bak) = (exe.with_extension("new"), exe.with_extension("bak"));
    replace(exe, &new, &bak).map_err(|e| {
        warn!(error = %e, "update swap");
        let _ = fs::remove_file(&new);
        UpdateError::Swap
    })?;
    let answer = probe(exe.to_owned()).await;
    if answer.as_deref().and_then(|line| line.split_whitespace().nth(1)) == Some(version) {
        return Ok(());
    }
    warn!(?answer, "the new binary didn't answer its version: putting the old one back");
    if let Err(e) = fs::rename(&bak, exe) {
        warn!(error = %e, "update revert");
    }
    Err(UpdateError::Swap)
}

fn exchange(exe: &Path) -> io::Result<()> {
    let (bak, old) = (exe.with_extension("bak"), exe.with_extension("new"));
    replace(exe, &bak, &old)?;
    fs::rename(&old, &bak)
}

pub(crate) async fn rollback(exe: &Path, data: &Path, probe: &Probe) -> anyhow::Result<bool> {
    let bak = exe.with_extension("bak");
    anyhow::ensure!(bak.is_file(), "there is no {} to roll back to", bak.display());
    exchange(exe)?;
    let answer = probe(exe.to_owned()).await;
    let version = answer.as_deref().and_then(|line| Version::parse(line.split_whitespace().nth(1)?).ok());
    let done = match version {
        Some(back) => {
            rmlx_store::roll_back(data, |by| Version::parse(by).is_ok_and(|by| by > back)).map_err(Into::into)
        }
        None => Err(anyhow::anyhow!("{} doesn't run", bak.display())),
    };
    if done.is_err() {
        exchange(exe)?;
    }
    done
}
