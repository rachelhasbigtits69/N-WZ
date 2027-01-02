//! Polls the aria2 daemon with one `system.multicall` per tick, at once on a pushed notification. `Status`: one
//! download; `Poller`: `follow`, `notice`, `tick`, `run`; `Follow`: stops polling when dropped.

mod client;
mod notify;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

pub(crate) use client::{Rpc, RpcError};
pub(crate) use notify::{Notice, listen};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};

const KEYS: [&str; 16] = [
    "gid",
    "status",
    "totalLength",
    "completedLength",
    "downloadSpeed",
    "uploadLength",
    "uploadSpeed",
    "connections",
    "numSeeders",
    "seeder",
    "errorCode",
    "errorMessage",
    "followedBy",
    "dir",
    "files",
    "bittorrent",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Status {
    pub gid: String,
    pub status: String,
    #[serde(deserialize_with = "number")]
    pub total_length: u64,
    #[serde(deserialize_with = "number")]
    pub completed_length: u64,
    #[serde(deserialize_with = "number")]
    pub download_speed: u64,
    #[serde(deserialize_with = "number")]
    pub upload_length: u64,
    #[serde(deserialize_with = "number")]
    pub upload_speed: u64,
    #[serde(deserialize_with = "number")]
    pub connections: u64,
    #[serde(deserialize_with = "number")]
    pub num_seeders: u64,
    #[serde(deserialize_with = "flag")]
    pub seeder: bool,
    pub error_code: String,
    pub error_message: Option<String>,
    pub followed_by: Vec<String>,
    pub dir: String,
    pub files: Vec<File>,
    pub bittorrent: Option<Bittorrent>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct File {
    #[serde(deserialize_with = "number")]
    pub index: u64,
    pub path: String,
    #[serde(deserialize_with = "number")]
    pub length: u64,
    #[serde(deserialize_with = "flag")]
    pub selected: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct Bittorrent {
    pub info: Option<Info>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct Info {
    pub name: String,
}

fn number<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s.parse().unwrap_or(0),
        Value::Number(n) => n.as_u64().unwrap_or(0),
        _ => 0,
    })
}

fn flag<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(matches!(Value::deserialize(d)?, Value::String(s) if s == "true"))
}

pub(crate) type Polled = Option<Result<Status, RpcError>>;

#[derive(Debug)]
pub(crate) struct Poller {
    rpc: Rpc,
    live: Mutex<HashMap<String, watch::Sender<Polled>>>,
    wake: Notify,
}

#[derive(Debug)]
pub(crate) struct Follow {
    pub gid: String,
    pub polls: watch::Receiver<Polled>,
    poller: Arc<Poller>,
}

impl Drop for Follow {
    fn drop(&mut self) {
        self.poller.lock().remove(&self.gid);
    }
}

impl Poller {
    pub fn new(rpc: Rpc) -> Arc<Self> {
        Arc::new(Self { rpc, live: Mutex::default(), wake: Notify::new() })
    }

    pub fn rpc(&self) -> &Rpc {
        &self.rpc
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, watch::Sender<Polled>>> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn follow(self: &Arc<Self>, gid: &str) -> Follow {
        let (send, polls) = watch::channel(None);
        self.lock().insert(gid.to_owned(), send);
        self.wake.notify_one();
        Follow { gid: gid.to_owned(), polls, poller: Arc::clone(self) }
    }

    pub fn notice(&self, notice: &Notice) {
        if self.lock().contains_key(&notice.gid) {
            self.wake.notify_one();
        }
    }

    pub async fn tick(&self) -> Result<(), RpcError> {
        let gids: Vec<String> = self.lock().keys().cloned().collect();
        let calls = gids.iter().map(|gid| ("aria2.tellStatus", vec![json!(gid), json!(KEYS)])).collect();
        let answers = self.rpc.multicall(calls).await?;
        let live = self.lock();
        for (gid, answer) in gids.iter().zip(answers) {
            let polled = answer.and_then(|v| serde_json::from_value(v).map_err(|e| RpcError::Transport(e.to_string())));
            if let Some(send) = live.get(gid) {
                send.send_replace(Some(polled));
            }
        }
        Ok(())
    }

    pub async fn run(&self, period: Duration) {
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                () = self.wake.notified() => {}
            }
            if self.lock().is_empty() {
                continue;
            }
            if let Err(error) = self.tick().await {
                tracing::warn!(%error, "aria2 poll failed");
            }
        }
    }
}

#[cfg(test)]
mod tests;
