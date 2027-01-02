//! The plugin marketplace read from `index.json` files, cached for 15 minutes. `Entry::source`: where to install from;
//! `market`: all indexes, first id wins, failures kept; `index_urls`, `read`: fetch list and parse one.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use super::{OFFICIAL, Source, Sources};
use crate::lifecycle::Error;

const TTL: Duration = Duration::from_secs(900);
const RAW: &str = "application/vnd.github.raw+json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub icon: String,
    pub tags: Vec<String>,
    pub url: Option<String>,
    pub sha256: Option<String>,
    pub repo: Option<String>,
    #[serde(skip)]
    pub index: String,
}

impl Entry {
    pub fn source(&self) -> Result<Source, Error> {
        match (&self.repo, &self.url) {
            (Some(repo), _) => match Source::parse(repo)? {
                github @ Source::Github { .. } => Ok(github),
                _ => Err(Error::Refused(format!("{}: repo {repo} is not owner/repo", self.id))),
            },
            (None, Some(url)) => Ok(Source::Url { url: url.clone(), sha256: self.sha256.clone() }),
            (None, None) => Err(Error::Refused(format!("{} has neither url nor repo", self.id))),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Market {
    pub entries: Vec<Entry>,
    pub problems: Vec<(String, String)>,
}

impl Sources {
    pub async fn market(&self, force: bool) -> Market {
        if !force
            && let Ok(cached) = self.market.lock()
            && let Some((at, market)) = cached.as_ref()
            && at.elapsed() < TTL
        {
            return market.clone();
        }
        let mut market = Market::default();
        let mut seen = HashSet::new();
        for url in self.index_urls() {
            let accept = if url.starts_with(self.api.as_str()) { RAW } else { "application/json" };
            let problem = match self.get(&url, accept).await {
                Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                    Ok(payload) => read(&payload, &url, &mut seen, &mut market.entries),
                    Err(e) => Some(format!("unreadable: {e}")),
                },
                Err(Error::Http(404)) => Some("HTTP 404 (no index file at that address)".into()),
                Err(Error::Http(code)) => Some(format!("HTTP {code}")),
                Err(e) => Some(format!("unreadable: {e}")),
            };
            if let Some(why) = problem {
                tracing::warn!("plugin index {url}: {why}");
                market.problems.push((url, why));
            }
        }
        if let Ok(mut cached) = self.market.lock() {
            *cached = Some((Instant::now(), market.clone()));
        }
        market
    }

    fn index_urls(&self) -> Vec<String> {
        let api = self.api.as_str().trim_end_matches('/');
        let mut urls = vec![format!("{api}/repos/{OFFICIAL}/contents/index.json")];
        for url in self.indexes.iter().map(|url| url.trim()) {
            if !url.is_empty() && !urls.iter().any(|known| known == url) {
                urls.push(url.into());
            }
        }
        urls
    }
}

fn read(payload: &Value, url: &str, seen: &mut HashSet<String>, entries: &mut Vec<Entry>) -> Option<String> {
    let items = match payload {
        Value::Array(items) => items,
        Value::Object(map) => match map.get("plugins") {
            Some(Value::Array(items)) => items,
            Some(_) => return Some("its plugins key is not a list".into()),
            None if map.contains_key("$schema") && (map.contains_key("properties") || map.contains_key("$defs")) => {
                return Some(
                    "that is the index SCHEMA, not an index. Point PLUGIN_INDEXES at a file holding a plugins list \
                     instead"
                        .into(),
                );
            }
            None => return Some("no plugins key in that file".into()),
        },
        _ => return Some("that URL is not a plugin index".into()),
    };
    let before = entries.len();
    for item in items.iter().filter(|item| item.is_object()) {
        let Ok(mut entry) = serde_json::from_value::<Entry>(item.clone()) else { continue };
        if entry.id.is_empty() {
            entry.id.clone_from(&entry.name);
        }
        if entry.id.is_empty() || seen.contains(&entry.id) {
            continue;
        }
        if entry.url.is_none() && entry.repo.is_none() {
            tracing::warn!("plugin index {url}: {} has neither url nor repo", entry.id);
            continue;
        }
        seen.insert(entry.id.clone());
        entry.index = url.into();
        entries.push(entry);
    }
    (entries.len() == before).then(|| "reachable, but it lists no plugins yet".into())
}
