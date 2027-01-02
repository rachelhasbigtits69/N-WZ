//! `/m3u/{token}` playlist files. `m3u`: from a merge's parts or a listing's playable items; `host_base`: the
//! request's host only when plain; `one_line`: strips control characters; `span_secs`: entry length.

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use percent_encoding::utf8_percent_encode;

use super::playlist;
use crate::error;
use crate::state::Web;
use crate::stream::serve::{PERCENT, failed, secured};
use crate::stream::token_ok;

enum Body {
    Merge(playlist::Merge),
    List(playlist::Listing),
}

pub(super) async fn m3u(State(web): State<Web>, Path(token): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let path = parts.uri.path().to_owned();
    let unknown = || error::respond(&path, StatusCode::NOT_FOUND, "unknown link");
    if !token_ok(&token) {
        return secured(unknown());
    }
    let body = match playlist::merge(&web, &web.player, &token).await {
        Ok(Some(merged)) => Body::Merge(merged),
        Ok(None) => match playlist::listing(&web, &web.player, &token).await {
            Ok(Some(listing)) => Body::List(listing),
            Ok(None) => return secured(unknown()),
            Err(err) => return secured(failed(&err)),
        },
        Err(err) => return secured(failed(&err)),
    };
    let (title, entries): (&str, Vec<(&str, &str, i64)>) = match &body {
        Body::Merge(merged) => (
            merged.name.as_str(),
            merged
                .parts
                .iter()
                .map(|part| (part.token.as_str(), part.name.as_str(), span_secs(part.span, part.dur)))
                .collect(),
        ),
        Body::List(listing) => (
            listing.name.as_str(),
            listing
                .items
                .iter()
                .filter(|item| item.playable)
                .map(|item| (item.token.as_str(), item.name.as_str(), -1))
                .collect(),
        ),
    };
    if entries.is_empty() {
        return secured(error::respond(&path, StatusCode::NOT_FOUND, "Nothing playable"));
    }
    let base = web.core.stream_base().or_else(|| host_base(&parts.headers));
    let Some(base) = base else { return secured(unknown()) };
    let mut lines = String::from("#EXTM3U\n");
    for (item, name, secs) in entries {
        lines.push_str(&format!("#EXTINF:{secs},{}\n", one_line(name)));
        lines.push_str(&format!("{base}/stream/{item}\n"));
    }
    let mut title = one_line(title).replace('"', "");
    if title.is_empty() {
        title = token;
    }
    let mut response = (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("application/x-mpegurl")),
            (header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=300")),
        ],
        lines,
    )
        .into_response();
    let disposition = format!("inline; filename*=UTF-8''{}.m3u", utf8_percent_encode(&title, PERCENT));
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    secured(response)
}

fn span_secs(span: u64, dur: u64) -> i64 {
    match if span == 0 { dur } else { span } {
        0 => -1,
        secs => i64::try_from(secs).unwrap_or(-1),
    }
}

fn host_base(headers: &HeaderMap) -> Option<String> {
    let host = headers.get(header::HOST)?.to_str().ok()?;
    let plain = !host.is_empty()
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'-' | b'[' | b']'));
    plain.then(|| format!("http://{host}"))
}

fn one_line(text: &str) -> String {
    text.chars().map(|c| if (c as u32) < 32 || c as u32 == 127 { ' ' } else { c }).collect()
}
