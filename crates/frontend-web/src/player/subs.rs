//! `/subs/{token}/{track}` subtitles as WebVTT. `subs`: serves the cache or converts, one conversion per track at a
//! time, failing with 502 before the body starts; `Converting`: the streaming run, holding the lock; `track_of`:
//! validates the track number.

use std::io;
use std::pin::Pin;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::Stream;
use futures_util::StreamExt as _;
use futures_util::stream;
use rmlx_types::{MsgRef, Profile, StreamError};
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::OwnedMutexGuard;

use super::cache::{Caches, VTT_ENTRY_MAX};
use crate::error;
use crate::state::Web;
use crate::stream::find;
use crate::stream::serve::{failed, kept, no_client, secured};

pub(super) async fn subs(
    State(web): State<Web>,
    Path((token, track)): Path<(String, String)>,
    request: Request,
) -> Response {
    let (parts, _) = request.into_parts();
    let path = parts.uri.path().to_owned();
    let stream = match find(&web, &token, &path).await {
        Ok(stream) => stream,
        Err(answer) => return answer,
    };
    let Some(index) = track_of(&track) else {
        return secured(error::respond(&path, StatusCode::NOT_FOUND, "bad track"));
    };
    let Some(probe) = web.probe.as_deref() else {
        return secured(error::respond(&path, StatusCode::NOT_FOUND, "track unavailable"));
    };
    let Some(streamer) = web.streamer.as_deref() else { return secured(no_client()) };
    let caches = Arc::clone(&web.player);
    let key = (stream.message, index);
    if let Some(cached) = caches.vtt(key) {
        return secured(reply(&parts.headers, key, &cached));
    }
    let lock = caches.lock_for(key);
    let held = Arc::clone(&lock).lock_owned().await;
    if let Some(cached) = caches.vtt(key) {
        return secured(reply(&parts.headers, key, &cached));
    }
    let media = match streamer.media(stream.message).await {
        Ok(media) => media,
        Err(err) => return secured(failed(&err)),
    };
    let input = match streamer.read(stream.message, 0..media.size, Profile::Bulk).await {
        Ok(input) => input,
        Err(err) => return secured(failed(&err)),
    };
    let mut lines = match probe.subtitles(input, index).await {
        Ok(lines) => lines,
        Err(err) => return secured(failed(&err)),
    };
    let first = match lines.next().await {
        Some(Ok(line)) => line,
        Some(Err(err)) => return secured(failed(&err)),
        None => {
            return secured(
                (
                    [(header::CONTENT_TYPE, "text/vtt; charset=utf-8"), (header::CACHE_CONTROL, "no-store")],
                    Body::empty(),
                )
                    .into_response(),
            );
        }
    };
    let converting = Converting {
        _lock: lock,
        _held: held,
        lines,
        first: Some(first),
        buf: Some(Vec::new()),
        dead: false,
        caches,
        key,
    };
    let body = Body::from_stream(stream::unfold(converting, |mut live| async move {
        if live.dead {
            return None;
        }
        let line = match live.first.take() {
            Some(line) => line,
            None => match live.lines.next().await {
                Some(Ok(line)) => line,
                Some(Err(err)) => {
                    live.dead = true;
                    return Some((Err(io::Error::other(err)), live));
                }
                None => {
                    if let Some(buf) = live.buf.take().filter(|buf| !buf.is_empty()) {
                        live.caches.keep_vtt(live.key, Bytes::from(buf));
                    }
                    return None;
                }
            },
        };
        if let Some(buf) = live.buf.as_mut() {
            buf.extend_from_slice(line.as_bytes());
            buf.push(b'\n');
            if buf.len() > VTT_ENTRY_MAX {
                live.buf = None;
            }
        }
        let mut frame = String::with_capacity(line.len() + 1);
        frame.push_str(&line);
        frame.push('\n');
        Some((Ok(Bytes::from(frame)), live))
    }));
    secured(
        ([(header::CONTENT_TYPE, "text/vtt; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], body)
            .into_response(),
    )
}

fn track_of(track: &str) -> Option<u32> {
    let digits = track.strip_suffix(".vtt").unwrap_or(track);
    let index: u32 = digits.parse().ok()?;
    (digits.len() <= 2 && digits.bytes().all(|b| b.is_ascii_digit()) && index <= 31).then_some(index)
}

fn reply(headers: &HeaderMap, key: (MsgRef, u32), data: &Bytes) -> Response {
    let tag = format!("\"{}-{}-{}-{}\"", key.0.chat, key.0.message, key.1, data.len());
    kept(headers, &tag, "text/vtt; charset=utf-8", data.clone())
}

struct Converting {
    _lock: Arc<AsyncMutex<()>>,
    _held: OwnedMutexGuard<()>,
    lines: Pin<Box<dyn Stream<Item = Result<String, StreamError>> + Send>>,
    first: Option<String>,
    buf: Option<Vec<u8>>,
    dead: bool,
    caches: Arc<Caches>,
    key: (MsgRef, u32),
}
