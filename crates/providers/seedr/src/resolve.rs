//! The `-seedr` resolver: Seedr downloads the torrent in the cloud and the finished folder's files go to the direct
//! downloader. `Seedr`: implements `Resolver`; `resolve`: adds, polls, lists the files; `release`: deletes the folder
//! once the task is done with it; `Held`: a folder kept until then. URLs are never logged: they may carry a key.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{
    Accept, DirectFile, OptionValue, Provider, Resolution, Resolved, Resolver, Settings, Source, TaskCtx, TaskError,
};

use crate::client::{Client, Failure, Http, Transport, credentials};
use crate::cloud::{self, Cleanup};

const POLL: Duration = Duration::from_secs(5);
const MISSING: u32 = 36;

struct Held {
    client: Arc<Client>,
    folder: String,
}

struct Seedr {
    bot: Arc<dyn Settings>,
    transport: Arc<dyn Transport>,
    held: Mutex<HashMap<String, Held>>,
    next: AtomicU64,
}

impl Seedr {
    fn new(bot: Arc<dyn Settings>, transport: Arc<dyn Transport>) -> Self {
        Self { bot, transport, held: Mutex::new(HashMap::new()), next: AtomicU64::new(0) }
    }

    #[cfg(test)]
    fn with(bot: Arc<dyn Settings>, transport: Arc<dyn Transport>) -> Self {
        Self::new(bot, transport)
    }
}

pub(crate) fn resolver(host: &Host) -> Arc<dyn Resolver> {
    Arc::new(Seedr::new(host.settings.clone(), Arc::new(Http::new())))
}

impl Provider for Seedr {
    fn id(&self) -> &str {
        "seedr"
    }
}

#[async_trait]
impl Resolver for Seedr {
    fn accepts(&self, source: &Source) -> Accept {
        match source {
            Source::Magnet(_) | Source::Url(_) => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn resolve(&self, source: &Source, ctx: &TaskCtx) -> Result<Resolution, TaskError> {
        let link = match source {
            Source::Magnet(magnet) => magnet.clone(),
            Source::Url(secret) => secret.expose().to_owned(),
            _ => String::new(),
        };
        cloud::check(&link)?;
        let (email, password) = credentials(&*ctx.settings, &*self.bot)?;
        let client = Arc::new(Client::connect(Arc::clone(&self.transport), &email, &password).await?);
        match source {
            Source::Magnet(magnet) => tracing::info!(
                link = %format!("{}...", magnet.chars().take(60).collect::<String>()),
                "Adding Seedr Torrent"
            ),
            _ => tracing::info!("Adding Seedr Torrent"),
        }
        let added = client.add_torrent(&link).await?;
        let mut guard = Cleanup::new(Arc::clone(&client), added.id.clone());
        let mut watch = cloud::watch(&client, &added).await?;
        let mut missing = 0;
        let mut name = String::new();
        let folder = loop {
            tokio::select! {
                _ = ctx.cancel.cancelled() => return Err(TaskError::Cancelled),
                _ = tokio::time::sleep(POLL) => {}
            }
            let seen = watch.poll(&client).await?;
            if let Some(torrent) = &seen.torrent {
                missing = 0;
                name = torrent.name.clone();
                ctx.progress.update_detail(|d| {
                    d.engine = "Seedr".into();
                    if !torrent.name.is_empty() {
                        d.name = torrent.name.clone();
                    }
                });
                ctx.progress.set_total(torrent.size);
                ctx.progress.set_done((torrent.size as f64 * torrent.progress / 100.0).round() as u64);
                ctx.progress.set_speed(torrent.rate.round() as u64);
            }
            if let Some(folder) = seen.folder {
                break folder;
            }
            if seen.torrent.is_none() {
                missing += 1;
                if missing >= MISSING {
                    return Err(Failure("Seedr torrent not found in the account!".into()).into());
                }
            }
        };
        guard.folder(folder.clone());
        let files = cloud::files(&client, &folder).await?;
        if files.is_empty() {
            return Err(Failure("Seedr torrent has no files to download!".into()).into());
        }
        let total: u64 = files.iter().map(|file| file.size).sum();
        if total > 0 {
            ctx.progress.set_total(total);
        }
        ctx.progress.update_detail(|d| {
            let name = if watch.title.is_empty() { name.as_str() } else { watch.title.as_str() };
            if !name.is_empty() {
                d.name = name.to_owned();
            }
        });
        let direct = files
            .into_iter()
            .map(|file| DirectFile {
                url: file.url,
                headers: Vec::new(),
                name: Some(file.name),
                size: Some(file.size),
                path: if file.path.is_empty() { None } else { Some(file.path) },
            })
            .collect();
        guard.disarm();
        let release = if ctx.settings.get("SEEDR_DELETE_FOLDER") == Some(OptionValue::Bool(true)) {
            let handle = format!("seedr-{}", self.next.fetch_add(1, Ordering::Relaxed));
            if let Ok(mut held) = self.held.lock() {
                held.insert(handle.clone(), Held { client: Arc::clone(&client), folder: folder.clone() });
            }
            Some(handle)
        } else {
            None
        };
        Ok(Resolution { resolved: Resolved::Direct(direct), release })
    }

    async fn release(&self, handle: &str) {
        let Some(held) = self.held.lock().ok().and_then(|mut held| held.remove(handle)) else {
            return;
        };
        if let Err(error) = held.client.delete("folder", &held.folder).await {
            tracing::warn!(folder = held.folder, "Seedr: deleting the folder failed: {error}");
        }
    }
}

#[cfg(test)]
mod tests;
