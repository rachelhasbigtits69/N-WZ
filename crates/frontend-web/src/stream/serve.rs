//! The 200, 206, 304 and 416 answers of `/stream` and `/dl`. `serve`: ETag, HEAD, then range; `secured`: every answer
//! is sandboxed, nosniff and referrer-free; `inline`: only media plays inline; `disposition`, `media_headers`,
//! `shelf`, `etag_hit`: headers; `failed`, `no_client`: errors.

use std::io;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::TryStreamExt as _;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rmlx_types::{MsgRef, Profile, StreamError, StreamMedia, Streamer};

use super::range::{self, Range};
use crate::error;

pub(crate) const PERCENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~');
const BYTES: HeaderValue = HeaderValue::from_static("bytes");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Play,
    Download,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Target {
    pub message: MsgRef,
    pub expires: u64,
}

pub(crate) fn secured(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

pub(crate) fn kept(headers: &HeaderMap, tag: &str, mime: &'static str, data: Bytes) -> Response {
    let mut common = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(tag) {
        common.insert(header::ETAG, value);
    }
    common.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    if headers.get(header::IF_NONE_MATCH).and_then(|value| value.to_str().ok()) == Some(tag) {
        return (StatusCode::NOT_MODIFIED, common, Body::empty()).into_response();
    }
    common.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    (common, data).into_response()
}

pub(crate) fn failed(err: &StreamError) -> Response {
    match err {
        StreamError::Gone => error::respond("/stream/", StatusCode::NOT_FOUND, "file is gone"),
        StreamError::NoClient => no_client(),
        StreamError::Failed(cause) => {
            tracing::warn!(%cause, "stream failed");
            error::respond("/stream/", StatusCode::BAD_GATEWAY, "stream failed")
        }
    }
}

pub(crate) fn no_client() -> Response {
    let mut response = error::respond("/stream/", StatusCode::SERVICE_UNAVAILABLE, "no streaming client is available");
    response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("10"));
    response
}

fn shelf(expires: u64, now: u64) -> String {
    if expires == 0 {
        return "private, max-age=86400, immutable".into();
    }
    let left = expires.saturating_sub(now);
    if left == 0 { "no-store".into() } else { format!("private, max-age={}, must-revalidate", left.min(86400)) }
}

fn etag_hit(header: &str, tag: &str) -> bool {
    header.split(',').any(|part| {
        let part = part.trim();
        part == "*" || part.strip_prefix("W/").unwrap_or(part) == tag
    })
}

fn inline(kind: Kind, mime: &str) -> bool {
    kind == Kind::Play && ["video/", "audio/", "image/"].iter().any(|prefix| mime.starts_with(prefix))
}

fn disposition(inline: bool, name: &str) -> String {
    let kind = if inline { "inline" } else { "attachment" };
    if name.is_empty() {
        return kind.into();
    }
    format!("{kind}; filename*=UTF-8''{}", utf8_percent_encode(name, PERCENT))
}

fn media_headers(media: &StreamMedia, shelf: &str, inline: bool) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::ACCEPT_RANGES, BYTES);
    let octet = HeaderValue::from_static("application/octet-stream");
    headers.insert(
        header::CONTENT_TYPE,
        if media.mime.is_empty() { octet } else { HeaderValue::from_str(&media.mime).unwrap_or(octet) },
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition(inline, &media.name)).unwrap_or(HeaderValue::from_static("attachment")),
    );
    if let Ok(cache) = HeaderValue::from_str(shelf) {
        headers.insert(header::CACHE_CONTROL, cache);
    }
    if !media.unique_id.is_empty()
        && let Ok(etag) = HeaderValue::from_str(&format!("\"{}\"", media.unique_id))
    {
        headers.insert(header::ETAG, etag);
    }
    headers
}

fn unsatisfiable(size: u64) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::ACCEPT_RANGES, BYTES);
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(0u64));
    if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
        headers.insert(header::CONTENT_RANGE, value);
    }
    (StatusCode::RANGE_NOT_SATISFIABLE, headers, Body::empty()).into_response()
}

pub(crate) async fn serve(
    streamer: &dyn Streamer,
    target: Target,
    now: u64,
    kind: Kind,
    method: &Method,
    headers: &HeaderMap,
) -> Response {
    let media = match streamer.media(target.message).await {
        Ok(media) => media,
        Err(err) => return secured(failed(&err)),
    };
    let shelf = shelf(target.expires, now);
    let inline = inline(kind, &media.mime);

    if !media.unique_id.is_empty()
        && let Some(if_none_match) = headers.get(header::IF_NONE_MATCH).and_then(|value| value.to_str().ok())
        && headers.get(header::RANGE).is_none()
        && etag_hit(if_none_match, &format!("\"{}\"", media.unique_id))
    {
        let mut answer = HeaderMap::new();
        answer.insert(header::ACCEPT_RANGES, BYTES);
        if let Ok(etag) = HeaderValue::from_str(&format!("\"{}\"", media.unique_id)) {
            answer.insert(header::ETAG, etag);
        }
        if let Ok(cache) = HeaderValue::from_str(&shelf) {
            answer.insert(header::CACHE_CONTROL, cache);
        }
        return secured((StatusCode::NOT_MODIFIED, answer, Body::empty()).into_response());
    }

    if method == Method::HEAD {
        let mut answer = media_headers(&media, &shelf, inline);
        answer.insert(header::CONTENT_LENGTH, HeaderValue::from(media.size));
        return secured((StatusCode::OK, answer, Body::empty()).into_response());
    }

    let size = media.size;
    let (status, start, len, content_range) =
        match range::parse_range(headers.get(header::RANGE).and_then(|value| value.to_str().ok()), size) {
            Range::Unsatisfiable => return secured(unsatisfiable(size)),
            Range::Full => (StatusCode::OK, 0, size, None),
            Range::Part(start, end) => {
                (StatusCode::PARTIAL_CONTENT, start, end - start + 1, Some(format!("bytes {start}-{end}/{size}")))
            }
        };
    let profile = match kind {
        Kind::Play => Profile::Playback,
        Kind::Download => Profile::Bulk,
    };
    match streamer.read(target.message, start..start + len, profile).await {
        Ok(bytes) => {
            let mut answer = media_headers(&media, &shelf, inline);
            answer.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
            if let Some(content_range) = content_range
                && let Ok(value) = HeaderValue::from_str(&content_range)
            {
                answer.insert(header::CONTENT_RANGE, value);
            }
            let body = Body::from_stream(bytes.map_err(io::Error::other));
            secured((status, answer, body).into_response())
        }
        Err(err) => secured(failed(&err)),
    }
}
