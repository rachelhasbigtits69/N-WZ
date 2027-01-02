//! `rclone serve http` for the Rclone Link, started with the bot, restarted when its settings or the owner's
//! `rclone.conf` change; not under `DISABLE_RCLONE`. `Serve::run`: supervises it; `inputs`: what it is built from;
//! `too_old`: rclone before 1.61 binds one address only.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rmlx_store::Store;
use rmlx_tools::supervisor::Error;
use rmlx_tools::{Host, Supervisor};
use rmlx_types::OptionValue;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tracing::warn;

const VERSION_WAIT: Duration = Duration::from_secs(10);

const KEYS: [&str; 6] = [
    "RCLONE_SERVE_URL",
    "RCLONE_SERVE_PORT",
    "RCLONE_SERVE_USER",
    "RCLONE_SERVE_PASS",
    "FFMPEG_CORES",
    "DISABLE_RCLONE",
];

pub struct Serve<'a> {
    pub host: &'a Host,
    pub store: &'a dyn Store,
    pub run: PathBuf,
    pub downloads: PathBuf,
}

impl Serve<'_> {
    pub async fn run(self, mut changes: watch::Receiver<()>, tick: Duration, stop: &CancellationToken) {
        let clock: rmlx_tools::supervisor::Clock = Arc::new(Instant::now);
        let waited = Instant::now() + VERSION_WAIT;
        while rmlx_tools::versions::get("rclone") == "N/A" && Instant::now() < waited && !stop.is_cancelled() {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let version = rmlx_tools::versions::get("rclone");
        loop {
            let seen = self.inputs().await;
            let spec = rmlx_provider_rclone::serve::spec(self.host, seen.1.clone());
            let off = self.host.settings.get("DISABLE_RCLONE") == Some(OptionValue::Bool(true));
            let spec = spec.filter(|_| !off).filter(|_| {
                let old = too_old(version);
                if old {
                    warn!(version, "rclone serve needs rclone 1.61 or newer, which serves on two addresses");
                }
                !old
            });
            let daemon =
                spec.map(|spec| Supervisor::new(spec, self.run.clone(), self.downloads.clone(), Arc::clone(&clock)));
            let mut lease = None;
            loop {
                if let Some(daemon) = &daemon {
                    let kept = if lease.is_none() {
                        daemon.acquire().await.map(|held| lease = Some(held))
                    } else {
                        daemon.tick().await
                    };
                    match kept {
                        Ok(()) | Err(Error::Backoff(_)) => {}
                        Err(e) => warn!(error = %e, "rclone serve"),
                    }
                }
                tokio::select! {
                    () = stop.cancelled() => return,
                    changed = changes.changed() => match changed {
                        Err(_) => return,
                        Ok(()) if self.inputs().await != seen => break,
                        Ok(()) => {}
                    },
                    () = tokio::time::sleep(tick) => {}
                }
            }
        }
    }

    async fn inputs(&self) -> ([Option<OptionValue>; 6], String) {
        let conf = match self.store.file("rclone.conf").await {
            Ok(Some(path)) => tokio::fs::read_to_string(path).await.unwrap_or_default(),
            Ok(None) => String::new(),
            Err(e) => {
                warn!(error = %e, "rclone serve: the owner's rclone.conf wasn't read");
                String::new()
            }
        };
        (KEYS.map(|key| self.host.settings.get(key)), conf)
    }
}

fn too_old(version: &str) -> bool {
    let mut parts = version.split('.').map(|part| part.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(major), Some(minor)) => (major, minor) < (1, 61),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rclone_before_1_61_serves_one_address_only() {
        assert!(super::too_old("1.60.1"));
        assert!(!super::too_old("1.61.0"));
        assert!(!super::too_old("1.72.1"));
        assert!(!super::too_old("N/A"));
    }
}
