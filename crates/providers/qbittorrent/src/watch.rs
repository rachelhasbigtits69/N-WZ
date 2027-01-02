//! Polls all torrents once per tick and hands each task its own by tag. `Watcher::watch`: a `Watch` that stops on
//! drop, polled at once; `close`: ends every watch when the daemon moves ports; `run`, `tick`: the loop.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{Notify, watch};

use crate::api::{Api, ApiError, Torrent};

pub(crate) type Seen = Option<Result<Option<Torrent>, ApiError>>;

#[derive(Debug)]
pub(crate) struct Watcher {
    api: Arc<Api>,
    live: Mutex<HashMap<String, watch::Sender<Seen>>>,
    wake: Notify,
}

#[derive(Debug)]
pub(crate) struct Watch {
    pub(crate) seen: watch::Receiver<Seen>,
    tag: String,
    watcher: Arc<Watcher>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.watcher.lock().remove(&self.tag);
    }
}

impl Watcher {
    pub(crate) fn new(api: Arc<Api>) -> Arc<Self> {
        Arc::new(Self { api, live: Mutex::default(), wake: Notify::new() })
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, watch::Sender<Seen>>> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn watch(self: &Arc<Self>, tag: &str) -> Watch {
        let (send, seen) = watch::channel(None);
        self.lock().insert(tag.to_owned(), send);
        self.wake.notify_one();
        Watch { seen, tag: tag.to_owned(), watcher: Arc::clone(self) }
    }

    pub(crate) fn close(&self) {
        self.lock().clear();
    }

    async fn tick(&self) {
        let listed = self.api.info().await;
        for (tag, send) in self.lock().iter() {
            let seen = match &listed {
                Ok(all) => Ok(all.iter().find(|t| t.tagged(tag)).cloned()),
                Err(error) => Err(error.clone()),
            };
            send.send_replace(Some(seen));
        }
    }

    pub(crate) async fn run(&self, period: Duration) {
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                () = self.wake.notified() => {}
            }
            if !self.lock().is_empty() {
                self.tick().await;
            }
        }
    }
}
