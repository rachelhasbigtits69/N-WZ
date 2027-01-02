//! Torrent-API search, reading settings on each call. `search`: constructor; `TorrentApi`: `get` (size capped, timed
//! out), `sites`, `search`; `call`: request URL by mode and site; `hit`, `text`, `count`: result mapping.

#[cfg(test)]
mod tests;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_net::{Client, Method, Request, Url};
use rmlx_tools::Host;
use rmlx_types::{Hit, OptionValue, Provider, Query, QueryMode, Role, Search, SearchKind, Settings, TaskError};
use serde_json::{Map, Value};

const MAX_HITS: usize = 300;
const MAX_BODY: usize = 5 << 20;
const TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn search(host: &Host) -> Arc<dyn Search> {
    Arc::new(TorrentApi::new(Arc::clone(&host.settings)))
}

pub struct TorrentApi {
    settings: Arc<dyn Settings>,
}

impl fmt::Debug for TorrentApi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TorrentApi").finish_non_exhaustive()
    }
}

impl TorrentApi {
    #[must_use]
    pub fn new(settings: Arc<dyn Settings>) -> Self {
        Self { settings }
    }

    fn link(&self) -> Result<String, TaskError> {
        let link = match self.settings.get("SEARCH_API_LINK") {
            Some(OptionValue::Str(link)) => link.trim().trim_end_matches('/').to_owned(),
            _ => String::new(),
        };
        if link.is_empty() { Err(TaskError::failed("dl_http.search_no_api", "no SEARCH_API_LINK")) } else { Ok(link) }
    }

    fn allow_private(&self) -> bool {
        self.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true))
    }

    async fn get(&self, url: Url) -> Result<Value, TaskError> {
        let fetch = async {
            let client = Client::guarded(Role::Sudo, self.allow_private()).map_err(|e| failed(e.to_string()))?;
            let mut response =
                client.execute(Request::new(Method::GET, url)).await.map_err(|e| failed(e.to_string()))?;
            if !response.status().is_success() {
                return Err(failed(format!("the server answered {}", response.status())));
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|e| failed(rmlx_net::Error::from(e).to_string()))? {
                if body.len() + chunk.len() > MAX_BODY {
                    return Err(failed(format!("the answer is over {} MiB", MAX_BODY >> 20)));
                }
                body.extend_from_slice(&chunk);
            }
            serde_json::from_slice(&body).map_err(|e| failed(e.to_string()))
        };
        tokio::time::timeout(TIMEOUT, fetch).await.unwrap_or(Err(failed("the request timed out".into())))
    }
}

impl Provider for TorrentApi {
    fn id(&self) -> &str {
        "torrent-api"
    }
}

#[async_trait]
impl Search for TorrentApi {
    fn kinds(&self) -> &[SearchKind] {
        &[SearchKind::Torrent]
    }

    async fn sites(&self) -> Result<Vec<String>, TaskError> {
        let link = self.link()?;
        let url = Url::parse(&format!("{link}/api/v1/sites")).map_err(|e| failed(e.to_string()))?;
        let body = self.get(url).await?;
        let Some(sites) = body.get("supported_sites").and_then(Value::as_array) else {
            return Err(failed("no supported_sites".into()));
        };
        Ok(sites.iter().filter_map(Value::as_str).map(str::to_owned).collect())
    }

    async fn search(&self, query: Query) -> Result<Vec<Hit>, TaskError> {
        if query.kind != SearchKind::Torrent {
            return Err(TaskError::failed("dl_http.search_failed", "not a torrent search"));
        }
        let link = self.link()?;
        let url = call(&link, &query)?;
        let body = self.get(url).await?;
        if let Some(error) = body.get("error") {
            let error = error.as_str().map_or_else(|| error.to_string(), str::to_owned);
            return Err(TaskError::with_args("dl_http.search_failed", &[("error", &error)], error.clone()));
        }
        let Some(data) = body.get("data").and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        if body.get("total").and_then(Value::as_u64) == Some(0) {
            return Ok(Vec::new());
        }
        let mut hits = Vec::new();
        for result in data {
            if hits.len() >= MAX_HITS {
                break;
            }
            if let Some(hit) = hit(result) {
                hits.push(hit);
            }
        }
        Ok(hits)
    }
}

fn call(link: &str, query: &Query) -> Result<Url, TaskError> {
    let mode = match query.mode {
        QueryMode::Search => "search",
        QueryMode::Trending => "trending",
        QueryMode::Recent => "recent",
    };
    let base = match &query.site {
        Some(_) => format!("{link}/api/v1/{mode}"),
        None => format!("{link}/api/v1/all/{mode}"),
    };
    let mut url = Url::parse(&base).map_err(|e| failed(e.to_string()))?;
    let mut pairs = url.query_pairs_mut();
    if let Some(site) = &query.site {
        pairs.append_pair("site", site);
    }
    if query.mode == QueryMode::Search {
        pairs.append_pair("query", &query.text);
    }
    if query.limit > 0 {
        pairs.append_pair("limit", &query.limit.to_string());
    }
    drop(pairs);
    if url.query() == Some("") {
        url.set_query(None);
    }
    Ok(url)
}

fn hit(result: &Value) -> Option<Hit> {
    let object = result.as_object()?;
    let mut hit = Hit {
        name: text(object, "name"),
        page: object.get("url").and_then(Value::as_str).map(str::to_owned),
        ..Hit::default()
    };
    match object.get("torrents").and_then(Value::as_array) {
        Some(subs) => {
            for sub in subs {
                let sub = sub.as_object()?;
                hit.extra.push(("Quality".into(), text(sub, "quality")));
                hit.extra.push(("Type".into(), text(sub, "type")));
                hit.extra.push(("Size".into(), text(sub, "size")));
                let (torrent, magnet) = (text(sub, "torrent"), text(sub, "magnet"));
                if !torrent.is_empty() {
                    hit.extra.push(("Torrent".into(), torrent));
                } else if !magnet.is_empty() {
                    hit.extra.push(("Magnet".into(), magnet));
                }
            }
        }
        None => {
            hit.extra.push(("Size".into(), text(object, "size")));
            if let (Some(seeders), Some(leechers)) = (count(object, "seeders"), count(object, "leechers")) {
                hit.seeders = Some(seeders);
                hit.leechers = Some(leechers);
            }
            let (torrent, magnet) = (text(object, "torrent"), text(object, "magnet"));
            if !torrent.is_empty() {
                hit.link = torrent;
            } else if !magnet.is_empty() {
                hit.magnet = Some(magnet.clone());
                hit.link = magnet;
            }
        }
    }
    Some(hit)
}

fn text(map: &Map<String, Value>, key: &str) -> String {
    match map.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

fn count(map: &Map<String, Value>, key: &str) -> Option<u32> {
    match map.get(key)? {
        Value::Number(n) => n.as_u64().and_then(|v| u32::try_from(v).ok()),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn failed(error: String) -> TaskError {
    TaskError::with_args("dl_http.search_failed", &[("error", &error)], error.clone())
}
