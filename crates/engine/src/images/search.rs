//! `IMG_SEARCH`: image links from wallpaperflare, peapix and wallhaven. `images`: the stored `IMAGES`; `queries`:
//! splits the search setting; `find`: every link found, skipping failed sources; `get`: fetches a page, cutting off
//! oversized ones; `wallpaperflare`, `wallhaven`, `peapix`: parse each source.

use std::time::Duration;

use rmlx_net::header::{HeaderValue, USER_AGENT};
use rmlx_net::{Client, Method, Request, StatusCode, Url};
use rmlx_types::{OptionValue, Settings};
use serde::Deserialize;
use tracing::warn;

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BODY: usize = 2 << 20;

#[must_use]
pub fn images(settings: &dyn Settings) -> Vec<String> {
    strings(settings.get("IMAGES"))
}

fn strings(value: Option<OptionValue>) -> Vec<String> {
    match value {
        Some(OptionValue::List(items)) => items
            .into_iter()
            .filter_map(|i| match i {
                OptionValue::Str(s) => Some(s),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn queries(search: &str) -> Vec<String> {
    search
        .replace(['\'', '"'], "")
        .split(',')
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| q.replace(' ', "+"))
        .collect()
}

pub(crate) async fn find(settings: &dyn Settings, client: &Client) -> Vec<String> {
    let queries = match settings.get("IMG_SEARCH") {
        Some(OptionValue::Str(search)) => queries(&search),
        _ => Vec::new(),
    };
    let sources = strings(settings.get("IMG_SOURCES"));
    let on = |source: &str| sources.iter().any(|s| s == source);
    let pages = match settings.get("IMG_PAGE") {
        Some(OptionValue::Int(n)) => n.clamp(1, 50),
        _ => 1,
    };
    let mut found = Vec::new();
    if on("wallpaperflare") {
        for query in &queries {
            for page in 1..=pages {
                let url = format!(
                    "https://www.wallpaperflare.com/search?wallpaper={query}&width=1280&height=720&page={page}"
                );
                found.extend(get(client, &url).await.map(|body| wallpaperflare(&body)).unwrap_or_default());
            }
        }
    }
    if on("peapix") {
        found.extend(
            get(client, "https://peapix.com/bing/feed?country=us").await.map(|b| peapix(&b)).unwrap_or_default(),
        );
    }
    if on("wallhaven") {
        for query in &queries {
            for page in 1..=pages {
                let url = format!(
                    "https://wallhaven.cc/api/v1/search?q={query}&categories=111&purity=100&sorting=relevance&page={page}"
                );
                found.extend(get(client, &url).await.map(|body| wallhaven(&body)).unwrap_or_default());
            }
        }
    }
    found
}

async fn get(client: &Client, url: &str) -> Option<String> {
    let fetch = async {
        let mut request = Request::new(Method::GET, Url::parse(url).map_err(|e| e.to_string())?);
        request.headers_mut().insert(USER_AGENT, HeaderValue::from_static("Mozilla/5.0"));
        let mut response = client.execute(request).await.map_err(|e| e.to_string())?;
        if response.status() != StatusCode::OK {
            return Err(format!("status {}", response.status()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| rmlx_net::Error::from(e).to_string())? {
            if body.len() + chunk.len() > MAX_BODY {
                return Err(format!("over {MAX_BODY} bytes"));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(String::from_utf8_lossy(&body).into_owned())
    };
    let body = tokio::time::timeout(TIMEOUT, fetch).await.unwrap_or_else(|_| Err("timed out".into()));
    body.inspect_err(|error| warn!(url, error, "IMG_SEARCH: a source failed")).ok()
}

fn wallpaperflare(page: &str) -> Vec<String> {
    page.split("data-src=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .filter(|url| url.starts_with("https://c4.wallpaperflare.com/wallpaper"))
        .map(str::to_owned)
        .collect()
}

#[derive(Deserialize)]
struct Wallhaven {
    #[serde(default)]
    data: Vec<WallhavenItem>,
}

#[derive(Deserialize)]
struct WallhavenItem {
    path: Option<String>,
}

#[derive(Deserialize)]
struct PeapixItem {
    #[serde(rename = "fullUrl")]
    full_url: Option<String>,
}

fn wallhaven(body: &str) -> Vec<String> {
    let page: Wallhaven = serde_json::from_str(body).unwrap_or(Wallhaven { data: Vec::new() });
    page.data.into_iter().filter_map(|i| i.path).filter(|url| url.starts_with("https://")).collect()
}

fn peapix(body: &str) -> Vec<String> {
    let items: Vec<PeapixItem> = serde_json::from_str(body).unwrap_or_default();
    items.into_iter().filter_map(|i| i.full_url).filter(|url| url.starts_with("https://")).collect()
}

#[cfg(test)]
mod tests {
    use super::{peapix, queries, wallhaven, wallpaperflare};

    #[test]
    fn each_recorded_source_gives_its_image_links() {
        let page = include_str!("../../tests/fixtures/images/wallpaperflare.html");
        assert_eq!(
            wallpaperflare(page),
            [
                "https://c4.wallpaperflare.com/wallpaper/410/867/750/vector-forest-sunset-forest-sunset-forest-wallpaper-preview.jpg",
                "https://c4.wallpaperflare.com/wallpaper/543/763/lord-krishna-playing-flute-in-serene-sunset-landscape-with-cows-and-birds-wallpaper-preview.jpg",
            ]
        );
        assert_eq!(
            wallhaven(include_str!("../../tests/fixtures/images/wallhaven.json")),
            [
                "https://w.wallhaven.cc/full/zx/wallhaven-zxqkdy.jpg",
                "https://w.wallhaven.cc/full/8o/wallhaven-8ol9pk.jpg"
            ]
        );
        assert_eq!(
            peapix(include_str!("../../tests/fixtures/images/peapix.json")),
            [
                "https://img.peapix.com/31a0f5b1eb544593b810c7b815ba598c_1920.jpg",
                "https://img.peapix.com/ee9b4cb0bd6b443d963f1dd24afe049e_1920.jpg",
            ]
        );
        assert_eq!(queries(" 'anime', night sky ,,\"space\""), ["anime", "night+sky", "space"]);
    }
}
