//! `rmlx health`: the running bot writes a heartbeat to `data/health` and the command checks it is recent. `clear`:
//! drops the last run's beat at start; `beat`: writes only if the store answers; `run`: the loop; `check`: the
//! command.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rmlx_store::Store;
use tokio_util::sync::CancellationToken;
use tracing::warn;

const BEAT: Duration = Duration::from_secs(10);
const STALE: u64 = 30;

pub fn file(data: &Path) -> PathBuf {
    data.join("health")
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn clear(data: &Path) {
    match fs::remove_file(file(data)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => warn!(%error, "the old heartbeat wasn't removed"),
        _ => {}
    }
}

pub async fn beat(store: &dyn Store, file: &Path) -> bool {
    if let Err(error) = store.ping().await {
        warn!(%error, "the store didn't answer; `rmlx health` fails until it does");
        return false;
    }
    if let Err(error) = tokio::fs::write(file, now().to_string()).await {
        warn!(%error, "the health file wasn't written");
        return false;
    }
    true
}

pub async fn run(store: &dyn Store, file: &Path, stop: &CancellationToken) {
    let mut every = tokio::time::interval(BEAT);
    while stop.run_until_cancelled(every.tick()).await.is_some() {
        beat(store, file).await;
    }
}

pub fn check(file: &Path, now: u64) -> Result<(), String> {
    let beat = fs::read_to_string(file).ok().and_then(|text| text.trim().parse::<u64>().ok());
    let beat = beat.ok_or("no heartbeat: the bot isn't running, or hasn't reached its store yet")?;
    let age = now.saturating_sub(beat);
    if age > STALE {
        return Err(format!("the last heartbeat is {age} s old: the runtime or the store has stalled"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{STALE, beat, check, clear, file, now};

    #[test]
    fn only_a_recent_heartbeat_is_healthy() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path());
        assert!(check(&path, now()).is_err(), "no heartbeat yet");
        fs::write(&path, "1000").unwrap();
        assert_eq!(check(&path, 1000 + STALE), Ok(()));
        assert!(check(&path, 1001 + STALE).unwrap_err().contains("stalled"));
        fs::write(&path, now().to_string()).unwrap();
        clear(dir.path());
        assert!(check(&path, now()).is_err(), "a start clears the last run's heartbeat");
        clear(dir.path());
    }

    #[tokio::test]
    async fn an_unreadable_store_writes_no_heartbeat() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path());
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        assert!(beat(&*store, &path).await);
        assert_eq!(check(&path, now()), Ok(()));

        fs::remove_file(&path).unwrap();
        store.close().await;
        assert!(!beat(&*store, &path).await);
        assert!(check(&path, now()).is_err());
    }
}
