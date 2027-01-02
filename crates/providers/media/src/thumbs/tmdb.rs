//! `AUTO_THUMBNAIL`: a TMDB poster or backdrop for the file's title. `poster`: cached lookup and fetch; `link`: search
//! with retries, year picking the result; `pick`: posters for documents, backdrops for media; `clean`: title and year
//! from a file name.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use percent_encoding::percent_decode_str;
use regex::Regex;
use rmlx_net::{Client, Method, Request, StatusCode, Url, header};
use rmlx_types::{OptionValue, TaskCtx, TaskError};
use serde_json::Value;

use super::{Thumbs, fetch};

const SEARCH: &str = "https://api.themoviedb.org/3/search/multi";
const IMAGES: &str = "https://image.tmdb.org/t/p/original";
const CACHE: usize = 200;
const MAX_ANSWER: u64 = 4 * 1024 * 1024;

type Key = (String, Option<String>, bool);
static POSTERS: LazyLock<Mutex<HashMap<Key, String>>> = LazyLock::new(Mutex::default);

pub(super) async fn poster(thumbs: &Thumbs, name: &str, as_doc: bool, ctx: &TaskCtx) -> Result<PathBuf, TaskError> {
    let token = match ctx.settings.get("TMDB_ACCESS_TOKEN") {
        Some(OptionValue::Str(token)) if !token.trim().is_empty() => token.trim().to_owned(),
        _ => return Err(super::failed(&"no TMDB_ACCESS_TOKEN")),
    };
    let (title, year) = clean(name);
    if title.chars().count() < 2 {
        return Err(super::failed(&"no title to look up"));
    }
    let key = (title, year, as_doc);
    let cached = POSTERS.lock().unwrap_or_else(PoisonError::into_inner).get(&key).cloned();
    let url = match cached {
        Some(url) => url,
        None => {
            let client = thumbs.http.as_ref().ok_or_else(|| super::failed(&"no HTTP client"))?;
            let lookup = link(client, &token, &key.0, key.1.as_deref(), as_doc);
            let url = ctx.cancel.run_until_cancelled(lookup).await.ok_or(TaskError::Cancelled)?;
            let url = url.ok_or_else(|| super::failed(&format!("no TMDB poster for {}", key.0)))?;
            let mut posters = POSTERS.lock().unwrap_or_else(PoisonError::into_inner);
            if posters.len() > CACHE {
                posters.clear();
            }
            posters.insert(key, url.clone());
            url
        }
    };
    tracing::info!(%url, "auto thumbnail");
    fetch::image(thumbs, &url, ctx).await
}

async fn link(client: &Client, token: &str, title: &str, year: Option<&str>, as_doc: bool) -> Option<String> {
    let api_key = (token.len() < 50).then_some(token);
    let mut params = vec![("query", title), ("include_adult", "false"), ("language", "en-US"), ("page", "1")];
    params.extend(api_key.map(|key| ("api_key", key)));
    let search = Url::parse_with_params(SEARCH, &params).ok()?;
    for attempt in 1..=3 {
        let answer = match get(client, search.clone(), api_key.is_none().then_some(token)).await {
            Ok(answer) => answer,
            Err(retry) => {
                tracing::warn!(attempt, "TMDB request failed");
                tokio::time::sleep(retry).await;
                continue;
            }
        };
        let (status, body) = answer;
        match status {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED => {
                tracing::warn!("TMDB authentication failed, check TMDB_ACCESS_TOKEN");
                return None;
            }
            s if s.is_server_error() => {
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
            s => {
                tracing::warn!(status = %s, title, "TMDB refused the search");
                return None;
            }
        }
        let results: Vec<Value> = body["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["media_type"].as_str() != Some("person"))
            .cloned()
            .collect();
        let first = year
            .and_then(|year| {
                results.iter().find(|r| {
                    r["release_date"].as_str().or(r["first_air_date"].as_str()).is_some_and(|d| d.starts_with(year))
                })
            })
            .or(results.first())?;
        let kind = first["media_type"].as_str().unwrap_or("movie");
        let id = first["id"].as_u64()?;
        let mut params = vec![("include_image_language", "en,null")];
        params.extend(api_key.map(|key| ("api_key", key)));
        let images =
            Url::parse_with_params(&format!("https://api.themoviedb.org/3/{kind}/{id}/images"), &params).ok()?;
        if let Ok((StatusCode::OK, images)) = get(client, images, api_key.is_none().then_some(token)).await
            && let Some(path) = pick(&images, as_doc)
        {
            return Some(format!("{IMAGES}{path}"));
        }
        let (backdrop, poster) = (first["backdrop_path"].as_str(), first["poster_path"].as_str());
        let fallback = if as_doc { poster.or(backdrop) } else { backdrop.or(poster) };
        return fallback.map(|path| format!("{IMAGES}{path}"));
    }
    None
}

async fn get(client: &Client, url: Url, bearer: Option<&str>) -> Result<(StatusCode, Value), Duration> {
    let mut request = Request::new(Method::GET, url);
    let headers = request.headers_mut();
    headers.insert(header::ACCEPT, header::HeaderValue::from_static("application/json"));
    if let Some(value) = bearer.and_then(|t| header::HeaderValue::from_str(&format!("Bearer {t}")).ok()) {
        headers.insert(header::AUTHORIZATION, value);
    }
    let retry = Duration::from_secs(1);
    let response = tokio::time::timeout(Duration::from_secs(15), client.execute(request))
        .await
        .map_err(|_| retry)?
        .map_err(|_| retry)?;
    let status = response.status();
    let body = fetch::read_capped(response, MAX_ANSWER).await.map_err(|_| retry)?;
    Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

fn lang<'a>(items: &'a [Value], lang: Option<&str>) -> Option<&'a Value> {
    items.iter().find(|i| i["iso_639_1"].as_str() == lang)
}

fn pick(images: &Value, as_doc: bool) -> Option<&str> {
    let list = |key: &str| images[key].as_array().map(Vec::as_slice).unwrap_or_default();
    let (backdrops, posters) = (list("backdrops"), list("posters"));
    let order = if as_doc {
        [
            lang(posters, Some("en")),
            lang(posters, None),
            posters.first(),
            lang(backdrops, Some("en")),
            lang(backdrops, None),
        ]
    } else {
        [
            lang(backdrops, Some("en")),
            lang(backdrops, None),
            backdrops.first(),
            lang(posters, Some("en")),
            posters.first(),
        ]
    };
    order.into_iter().flatten().find_map(|i| i["file_path"].as_str())
}

fn re(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

static QUALITY: LazyLock<Option<Regex>> = LazyLock::new(|| {
    re(concat!(
        r"(?i)\b(?:\d{3,4}p|4k|x26[45]|h\.?26[45]|hevc|avc|xvid|divx|aac\d?|ac3|eac3|ddp?\d(?:\.\d)?",
        r"|dts(?:-hd)?|truehd|atmos|hdr\d*|10bit|8bit|web-?dl|web-?rip|blu-?ray|bd-?rip",
        r"|br-?rip|hd-?rip|dvd-?rip|hdts|cam-?rip|hdtv|remux|repack|esubs?|msubs?|subbed",
        r"|dubbed|dsnp|amzn|hmax|hotstar|mkv|mp4|m4v|avi|webm|mpe?g|rar|zip|7z|part\d+)\b",
    ))
});
static SITE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    re(concat!(
        r"(?i)^\W*(?:www\.)?[\w-]+\.(?:com|net|org|xyz|me|in|to|co|cc|info|tv|link|app|online",
        r"|site|club|work|icu|top|vip|pro|party|fun|cam|lol|sbs|ws)",
        r"(?:\s*[-\x{2013}\x{2014}]+\s*|\s+)",
    ))
});
static EPISODE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?i)\bS0*\d{1,2}\s?E\d{1,3}\b",
        r"(?i)\bSeason\s+\d{1,2}\b",
        r"(?i)\bS0*\d{1,2}\b",
        r"(?i)\b(?:E|EP|EPISODE)\s?\d{1,4}\b",
    ]
    .into_iter()
    .filter_map(re)
    .collect()
});

fn sub(pattern: &str, text: &str, with: &str) -> String {
    re(pattern).map_or_else(|| text.to_owned(), |re| re.replace_all(text, with).into_owned())
}

fn clean(raw: &str) -> (String, Option<String>) {
    let mut title = percent_decode_str(raw).decode_utf8_lossy().into_owned();
    title = sub(r"https?://\S+", &title, " ");
    title = sub(r"(?i)\b(?:t|telegram)\.me/\S+", &title, " ");
    title = sub(r"\[[^\]]*\]", &title, " ");
    title = sub(r"[\[\](){}]", &title, " ");
    title = sub(r"\.\w{2,4}$", &title, "");
    if let Some(site) = SITE.as_ref() {
        title = site.replace(&title, "").into_owned();
    }
    title = sub(r"(?i)\bwww\S*", &title, " ").replace('_', " ");
    if QUALITY.as_ref().is_some_and(|q| q.is_match(&title)) {
        title = sub(r"-\w+$", &title, "");
    }
    title = sub(r"\s+", &title.replace('.', " "), " ").trim().to_owned();
    let split = |start: usize, end: usize| {
        let (head, tail) = (title[..start].trim(), title[end..].trim());
        if head.chars().count() > 1 { head.to_owned() } else { tail.to_owned() }
    };
    if let Some(m) = EPISODE.iter().find_map(|re| re.find(&title)) {
        return (final_clean(&split(m.start(), m.end())), None);
    }
    if let Some(year) = re(r"\b(?:19|20)\d{2}\b").and_then(|re| re.find_iter(&title).last()) {
        return (final_clean(&split(year.start(), year.end())), Some(year.as_str().to_owned()));
    }
    (final_clean(&title), None)
}

fn final_clean(title: &str) -> String {
    let base = sub(r"[\[\](){}]", title, " ");
    let stripped = QUALITY.as_ref().map_or_else(|| base.clone(), |q| q.replace_all(&base, " ").into_owned());
    Some(tidy(&stripped)).filter(|t| !t.is_empty()).unwrap_or_else(|| tidy(&base))
}

fn tidy(title: &str) -> String {
    sub(r"\s+", &sub(r"\s-+\s", title, " "), " ").trim_matches([' ', '-', '_', '.']).to_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{clean, pick};

    #[test]
    fn titles_clean_as_wzmlx_cleans_them() {
        assert_eq!(clean("Movie.Name.2019.1080p.mkv"), ("Movie Name".into(), Some("2019".into())));
        assert_eq!(clean("[Group] Show_Name_S01E02_720p.mkv"), ("Show Name".into(), None));
        assert_eq!(clean("www.site.com - Film%20Title (2001) WEB-DL.mp4"), ("Film Title".into(), Some("2001".into())));
    }

    #[test]
    fn documents_prefer_posters_and_media_backdrops() {
        let images = json!({
            "backdrops": [{"iso_639_1": "fr", "file_path": "/b-fr"}, {"iso_639_1": "en", "file_path": "/b-en"}],
            "posters": [{"iso_639_1": null, "file_path": "/p-none"}],
        });
        assert_eq!(pick(&images, true), Some("/p-none"));
        assert_eq!(pick(&images, false), Some("/b-en"));
    }
}
