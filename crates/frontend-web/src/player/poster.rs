//! `/poster/{token}` artwork. `source`: playlist's or stream's poster, else the stream itself; `redirect`: only to
//! another site's page; `fetch`: reads from Telegram, capped, remembering misses; `reply`, `miss`: the answers.

use std::sync::Arc;
use std::time::SystemTime;

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use rmlx_net::Url;
use rmlx_store::Poster;
use rmlx_types::{MsgRef, StreamError};

use super::cache::Caches;
use crate::error;
use crate::state::Web;
use crate::stream::serve::{kept, no_client, secured};
use crate::stream::token_ok;

const POSTER_MAX: usize = 8 * 1024 * 1024;

pub(super) async fn poster(State(web): State<Web>, Path(token): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let path = parts.uri.path().to_owned();
    if !token_ok(&token) {
        return secured(error::respond(&path, StatusCode::NOT_FOUND, "unknown link"));
    }
    let caches = Arc::clone(&web.player);
    let message = match source(&web, &token).await {
        Some(Source::Url(url)) => return secured(redirect(&web, &parts.headers, &url, &path)),
        Some(Source::Message(message)) => message,
        None => return secured(error::respond(&path, StatusCode::NOT_FOUND, "unknown link")),
    };
    let now = web.clock.now();
    match caches.poster(&token, now) {
        Some(Some(bytes)) => secured(reply(&parts.headers, &token, bytes)),
        Some(None) => secured(error::respond(&path, StatusCode::NOT_FOUND, "no artwork")),
        None => secured(fetch(&web, &caches, &token, &path, &parts.headers, message, now).await),
    }
}

enum Source {
    Url(String),
    Message(MsgRef),
}

async fn source(web: &Web, token: &str) -> Option<Source> {
    if let Ok(Some(list)) = web.core.playlist(token).await {
        return match list.poster {
            Some(Poster::Url(url)) => Some(Source::Url(url)),
            Some(Poster::Message(message)) => Some(Source::Message(message)),
            None => {
                for item in &list.streams {
                    if let Ok(Some(stream)) = web.core.stream_resolve(item).await {
                        return Some(Source::Message(stream.message));
                    }
                }
                None
            }
        };
    }
    let stream = web.core.stream_resolve(token).await.ok().flatten()?;
    Some(match stream.poster {
        Some(Poster::Url(url)) => Source::Url(url),
        Some(Poster::Message(message)) => Source::Message(message),
        None => Source::Message(stream.message),
    })
}

fn redirect(web: &Web, headers: &HeaderMap, url: &str, path: &str) -> Response {
    let host = |url: &str| Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_owned));
    let here = headers.get(header::HOST).and_then(|value| value.to_str().ok()).map(|value| format!("http://{value}"));
    let own = |other: &str| {
        [here.clone(), web.core.base_url()].iter().flatten().any(|url| host(url).as_deref() == Some(other))
    };
    let web_page = url.starts_with("http://") || url.starts_with("https://");
    if !web_page || host(url).is_none_or(|host| own(&host)) {
        return error::respond(path, StatusCode::NOT_FOUND, "unknown link");
    }
    (StatusCode::FOUND, [(header::LOCATION, url.to_owned())]).into_response()
}

async fn fetch(
    web: &Web,
    caches: &Arc<Caches>,
    token: &str,
    path: &str,
    headers: &HeaderMap,
    message: MsgRef,
    now: SystemTime,
) -> Response {
    let Some(streamer) = web.streamer.as_deref() else { return no_client() };
    match streamer.poster(message).await {
        Ok(bytes) if !bytes.is_empty() && bytes.len() <= POSTER_MAX => {
            caches.set_poster(token, Some(bytes.clone()), now);
            reply(headers, token, bytes)
        }
        Ok(_) => miss(caches, token, path, now),
        Err(StreamError::NoClient) => no_client(),
        Err(err) => {
            tracing::debug!(%err, "poster unavailable for {token}");
            miss(caches, token, path, now)
        }
    }
}

fn miss(caches: &Arc<Caches>, token: &str, path: &str, now: std::time::SystemTime) -> Response {
    caches.set_poster(token, None, now);
    error::respond(path, StatusCode::NOT_FOUND, "no artwork")
}

fn reply(headers: &HeaderMap, token: &str, data: Bytes) -> Response {
    let tag = format!("\"poster-{token}-{}\"", data.len());
    kept(headers, &tag, "image/jpeg", data)
}
