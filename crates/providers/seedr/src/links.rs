//! Provider side of `/seedrlink`: Seedr downloads the torrent in the cloud and the user gets direct links, the folder
//! staying in their account. `SeedrFlow`: implements `SeedrLinks`; `flow`: adds, polls, sends status lines, deletes
//! torrent and folder on failure; `rounded`: progress as shown. Only polls with the torrent gone count toward giving
//! up. Links and file URLs are never logged: they may carry a key.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{Link, LinkKind, SeedrLinks, Settings, TaskError};

use crate::client::{Client, Failure, Http, Transport, credentials};
use crate::cloud::{self, Cleanup};

const POLL: Duration = Duration::from_secs(3);
const MISSING: u32 = 36;
const STALLED: u32 = 400;

struct SeedrFlow {
    bot: Arc<dyn Settings>,
    transport: Arc<dyn Transport>,
}

impl fmt::Debug for SeedrFlow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SeedrFlow")
    }
}

impl SeedrFlow {
    fn new(bot: Arc<dyn Settings>, transport: Arc<dyn Transport>) -> Self {
        Self { bot, transport }
    }

    #[cfg(test)]
    fn with(bot: Arc<dyn Settings>, transport: Arc<dyn Transport>) -> Self {
        Self::new(bot, transport)
    }
}

pub(crate) fn links(host: &Host) -> Arc<dyn SeedrLinks> {
    Arc::new(SeedrFlow::new(host.settings.clone(), Arc::new(Http::new())))
}

#[async_trait]
impl SeedrLinks for SeedrFlow {
    async fn links(
        &self,
        link: &str,
        settings: &dyn Settings,
        progress: &(dyn Fn(String) + Send + Sync),
    ) -> Result<Vec<Link>, TaskError> {
        let (email, password) = credentials(settings, &*self.bot)?;
        match flow(&self.transport, &email, &password, link, progress).await {
            Ok(links) => Ok(links),
            Err(failure) => {
                tracing::error!("SeedrLink error: {failure}");
                Err(failure.into())
            }
        }
    }
}

async fn flow(
    transport: &Arc<dyn Transport>,
    email: &str,
    password: &str,
    link: &str,
    progress: &(dyn Fn(String) + Send + Sync),
) -> Result<Vec<Link>, Failure> {
    let client = Arc::new(Client::connect(Arc::clone(transport), email, password).await?);
    tracing::info!("Adding Seedr Torrent");
    let added = client.add_torrent(link).await?;
    if !added.title.is_empty() {
        progress(format!("added\t{}", added.title));
    }
    let mut guard = Cleanup::new(Arc::clone(&client), added.id.clone());
    let mut watch = cloud::watch(&client, &added).await?;
    let mut stall = 0;
    let mut missing = 0;
    let mut last_progress = -1.0;
    let mut last_line = String::new();
    let folder = loop {
        tokio::time::sleep(POLL).await;
        stall += 1;
        if stall >= STALLED {
            return Err(Failure("Seedr cloud download stalled with no progress!".into()));
        }
        let seen = watch.poll(&client).await?;
        if let Some(torrent) = &seen.torrent {
            missing = 0;
            if torrent.progress != last_progress {
                last_progress = torrent.progress;
                stall = 0;
            }
            let name = if !torrent.name.is_empty() {
                torrent.name.as_str()
            } else if !watch.title.is_empty() {
                watch.title.as_str()
            } else {
                "Torrent"
            };
            let line = format!("download\t{}\t{name}", rounded(torrent.progress));
            if line != last_line {
                last_line = line.clone();
                progress(line);
            }
        }
        if let Some(folder) = seen.folder {
            progress("links".to_owned());
            break folder;
        }
        if seen.torrent.is_none() {
            missing += 1;
            if missing >= MISSING {
                return Err(Failure("Torrent not found on Seedr account!".into()));
            }
        }
    };
    guard.folder(folder.clone());
    let files = cloud::files(&client, &folder).await?;
    if files.is_empty() {
        return Err(Failure("No downloadable files found in Seedr folder!".into()));
    }
    let links = files
        .into_iter()
        .map(|file| Link {
            name: file.name,
            url: file.url.expose().to_owned(),
            kind: LinkKind::Cloud,
            size: Some(file.size),
        })
        .collect();
    guard.disarm();
    Ok(links)
}

fn rounded(progress: f64) -> String {
    let mut text = format!("{progress:.2}");
    if text.ends_with('0') && !text.ends_with(".0") {
        text.pop();
    }
    text
}

#[cfg(test)]
mod tests;
