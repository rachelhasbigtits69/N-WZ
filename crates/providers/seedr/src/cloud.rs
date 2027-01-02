//! Seedr torrent flow shared by `-seedr` and `/seedrlink`. `check`: refuses anything but a magnet or http(s) link;
//! `watch`: snapshots the account so an existing folder is never taken for the torrent's; `Watch::poll`: `look`, seeing
//! nothing while a few requests in a row fail; `look`: torrent state, then its finished folder; `match_folder`: picks
//! that folder by name or novelty; `files`: walks it depth-first; `Cleanup`: `Drop` deletes torrent and folder when a
//! resolve is cancelled or fails; `disarm`: keeps them.

use std::collections::HashSet;
use std::sync::Arc;

use rmlx_types::Secret;
use serde_json::Value;

use crate::client::{Added, Client, Failure};

pub(crate) fn takes(link: &str) -> bool {
    link.to_ascii_lowercase().starts_with("magnet:?") || link.starts_with("http://") || link.starts_with("https://")
}

pub(crate) fn check(link: &str) -> Result<(), Failure> {
    if takes(link) { Ok(()) } else { Err(Failure("Seedr only accepts magnet links or .torrent URLs!".into())) }
}

pub(crate) struct Torrent {
    pub name: String,
    pub size: u64,
    pub progress: f64,
    pub rate: f64,
}

pub(crate) struct Seen {
    pub torrent: Option<Torrent>,
    pub folder: Option<String>,
}

pub(crate) struct Watch {
    id: String,
    pub(crate) title: String,
    known: HashSet<String>,
    names: HashSet<String>,
    failed: u32,
}

const FAILURES: u32 = 12;

pub(crate) async fn watch(client: &Client, added: &Added) -> Result<Watch, Failure> {
    let answer = client.list("0").await?;
    let known = answer
        .get("folders")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|folder| text(folder.get("id")))
        .collect();
    let mut names = HashSet::new();
    if !added.title.is_empty() {
        names.insert(added.title.clone());
    }
    Ok(Watch { id: added.id.clone(), title: added.title.clone(), known, names, failed: 0 })
}

impl Watch {
    pub(crate) async fn poll(&mut self, client: &Client) -> Result<Seen, Failure> {
        let seen = self.look(client).await;
        self.failed = if seen.is_ok() { 0 } else { self.failed + 1 };
        match seen {
            Err(error) if self.failed < FAILURES => {
                tracing::warn!("Seedr didn't say how the torrent is doing: {error}");
                Ok(Seen { torrent: None, folder: None })
            }
            seen => seen,
        }
    }

    async fn look(&mut self, client: &Client) -> Result<Seen, Failure> {
        let answer = client.list("0").await?;
        let torrent = answer
            .get("torrents")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|t| {
                text(t.get("id")).is_some_and(|id| id == self.id)
                    || text(t.get("user_torrent_id")).is_some_and(|id| id == self.id)
            })
            .map(|t| {
                let torrent = Torrent {
                    name: t.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    size: number(t.get("size")) as u64,
                    progress: number(t.get("progress")),
                    rate: number(t.get("download_rate")),
                };
                if !torrent.name.is_empty() {
                    self.names.insert(torrent.name.clone());
                }
                let warning = match t.get("warnings") {
                    None | Some(Value::Null) => String::new(),
                    Some(Value::String(text)) => text.trim().to_owned(),
                    Some(other) => other.to_string(),
                };
                if !warning.is_empty() && warning != "[]" && warning != "{}" {
                    tracing::warn!(torrent = %self.id, %warning, "Seedr torrent warning");
                }
                torrent
            });
        let folder = answer
            .get("folders")
            .and_then(Value::as_array)
            .and_then(|folders| match_folder(folders, &self.names, &self.known, torrent.is_none()));
        let folder = match folder {
            Some(id) => {
                let contents = client.list(&id).await?;
                ["files", "folders"]
                    .into_iter()
                    .any(|key| contents.get(key).and_then(Value::as_array).is_some_and(|a| !a.is_empty()))
                    .then_some(id)
            }
            None => None,
        };
        Ok(Seen { torrent, folder })
    }
}

fn match_folder(
    folders: &[Value],
    names: &HashSet<String>,
    known: &HashSet<String>,
    torrent_gone: bool,
) -> Option<String> {
    let named = |folder: &Value| -> Option<String> {
        let id = text(folder.get("id"))?;
        let name = folder.get("name").and_then(Value::as_str)?;
        names.contains(name).then_some(id)
    };
    let unseen = folders
        .iter()
        .filter(|folder| text(folder.get("id")).is_none_or(|id| !known.contains(&id)))
        .collect::<Vec<_>>();
    for folder in &unseen {
        if let Some(id) = named(folder) {
            return Some(id);
        }
    }
    for folder in folders {
        if let Some(id) = named(folder) {
            return Some(id);
        }
    }
    if torrent_gone
        && unseen.len() == 1
        && let Some(id) = text(unseen[0].get("id"))
    {
        return Some(id);
    }
    None
}

pub(crate) struct File {
    pub url: Secret,
    pub name: String,
    pub path: String,
    pub size: u64,
}

pub(crate) async fn files(client: &Client, folder: &str) -> Result<Vec<File>, Failure> {
    enum Item {
        Folder(String, String),
        File { id: String, name: String, path: String, size: u64 },
    }
    let mut out = Vec::new();
    let mut stack = vec![Item::Folder(folder.to_owned(), String::new())];
    while let Some(item) = stack.pop() {
        match item {
            Item::Folder(id, prefix) => {
                let answer = client.list(&id).await?;
                let mut items = Vec::new();
                for sub in answer.get("folders").and_then(Value::as_array).into_iter().flatten() {
                    if let (Some(id), Some(name)) = (text(sub.get("id")), sub.get("name").and_then(Value::as_str)) {
                        items.push(Item::Folder(id, format!("{prefix}/{name}")));
                    }
                }
                for file in answer.get("files").and_then(Value::as_array).into_iter().flatten() {
                    let id = text(file.get("folder_file_id"));
                    let name = file.get("name").and_then(Value::as_str);
                    if let (Some(id), Some(name)) = (id, name) {
                        items.push(Item::File {
                            id,
                            name: name.to_owned(),
                            path: prefix.trim_matches('/').to_owned(),
                            size: number(file.get("size")) as u64,
                        });
                    }
                }
                stack.extend(items.into_iter().rev());
            }
            Item::File { id, name, path, size } => {
                let url = client.fetch_file(&id).await?;
                out.push(File { url, name, path, size });
            }
        }
    }
    Ok(out)
}

pub(crate) struct Cleanup {
    client: Arc<Client>,
    torrent: String,
    folder: Option<String>,
    armed: bool,
}

impl Cleanup {
    pub(crate) fn new(client: Arc<Client>, torrent: String) -> Self {
        Self { client, torrent, folder: None, armed: true }
    }

    pub(crate) fn folder(&mut self, folder: String) {
        self.folder = Some(folder);
    }

    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
        let client = Arc::clone(&self.client);
        let torrent = self.torrent.clone();
        let folder = self.folder.clone();
        handle.spawn(async move {
            if let Err(error) = client.delete("torrent", &torrent).await {
                tracing::warn!(torrent, "Seedr cleanup: deleting the torrent failed: {error}");
            }
            if let Some(folder) = folder
                && let Err(error) = client.delete("folder", &folder).await
            {
                tracing::warn!(folder, "Seedr cleanup: deleting the folder failed: {error}");
            }
        });
    }
}

fn text(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Number(number)) => Some(number.to_string()),
        Some(Value::String(text)) => Some(text.clone()),
        _ => None,
    }
}

fn number(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Number(number)) => number.as_f64().unwrap_or(0.0),
        Some(Value::Bool(true)) => 1.0,
        Some(Value::String(text)) => text.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}
