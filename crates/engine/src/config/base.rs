//! The cloudflared tunnel's public URL, held in memory only and never stored. `Tunnel::watch`: rereads the URL file
//! every few seconds; `read`: a missing or empty file keeps the last URL; `trimmed`: drops trailing slashes.

use std::path::Path;
use std::sync::RwLock;

use tokio_util::sync::CancellationToken;
use tracing::info;

#[derive(Debug, Default)]
pub struct Tunnel(RwLock<Option<String>>);

impl Tunnel {
    #[must_use]
    pub fn get(&self) -> Option<String> {
        self.0.read().ok().and_then(|url| url.clone())
    }

    pub fn read(&self, path: &Path) {
        let url = std::fs::read_to_string(path).ok().and_then(|text| trimmed(text.trim()));
        if let Some(url) = url {
            self.set(&url);
        }
    }

    pub async fn watch(&self, path: &Path, stop: &CancellationToken) {
        loop {
            self.read(path);
            if stop.run_until_cancelled(tokio::time::sleep(std::time::Duration::from_secs(5))).await.is_none() {
                return;
            }
        }
    }

    fn set(&self, url: &str) {
        if let Ok(mut held) = self.0.write()
            && held.as_deref() != Some(url)
        {
            info!(url, "tunnel URL");
            *held = Some(url.to_owned());
        }
    }
}

#[must_use]
pub fn trimmed(url: &str) -> Option<String> {
    let url = url.trim_end_matches('/');
    (!url.is_empty()).then(|| url.to_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use tokio_util::sync::CancellationToken;

    use super::Tunnel;

    #[tokio::test(start_paused = true)]
    async fn the_tunnel_file_replaces_base_url_within_one_tick() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tunnel_url.txt");
        let tunnel = Arc::new(Tunnel::default());
        let stop = CancellationToken::new();
        let watching = tokio::spawn({
            let (tunnel, path, stop) = (tunnel.clone(), path.clone(), stop.clone());
            async move { tunnel.watch(&path, &stop).await }
        });
        assert_eq!(tunnel.get(), None, "no file yet");
        std::fs::write(&path, "https://a.trycloudflare.com/\n").unwrap();
        for _ in 0..10 {
            tokio::time::advance(Duration::from_secs(5)).await;
            tokio::task::yield_now().await;
            if tunnel.get().is_some() {
                break;
            }
        }
        assert_eq!(tunnel.get().as_deref(), Some("https://a.trycloudflare.com"));
        std::fs::write(&path, "").unwrap();
        for _ in 0..10 {
            tokio::time::advance(Duration::from_secs(5)).await;
            tokio::task::yield_now().await;
        }
        assert_eq!(tunnel.get().as_deref(), Some("https://a.trycloudflare.com"), "an empty file keeps the URL");
        stop.cancel();
        watching.await.unwrap();
    }
}
