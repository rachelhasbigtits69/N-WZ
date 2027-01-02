//! `/api/tracks/{token}`. `tracks`: the route; `probe_tracks`: ffprobe over the file's head, retrying with a longer
//! one; `head`: one range read; `empty`: uncached empty answer on failure; `answer`: JSON with an ETag.

use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::StreamExt as _;
use rmlx_types::{MsgRef, Profile, StreamError, StreamProbe, Streamer, Tracks};

use crate::state::Web;
use crate::stream::find;
use crate::stream::serve::{failed, no_client, secured};

const FIRST: u64 = 1024 * 1024;
const LONG: u64 = 6 * 1024 * 1024;

pub(super) async fn tracks(State(web): State<Web>, Path(token): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let path = parts.uri.path().to_owned();
    let stream = match find(&web, &token, &path).await {
        Ok(stream) => stream,
        Err(answer) => return answer,
    };
    let message = stream.message;
    if let Some(tracks) = web.player.tracks(message, web.clock.now()) {
        return secured(answer(message, &tracks));
    }
    let Some(streamer) = web.streamer.as_deref() else { return secured(no_client()) };
    let Some(probe) = web.probe.as_deref() else { return secured(empty()) };
    match probe_tracks(streamer, probe, message).await {
        Ok(tracks) => {
            web.player.set_tracks(message, tracks.clone());
            secured(answer(message, &tracks))
        }
        Err(err @ (StreamError::Gone | StreamError::NoClient)) => secured(failed(&err)),
        Err(err) => {
            tracing::warn!(%err, "track probe failed for {}/{}", message.chat, message.message);
            secured(empty())
        }
    }
}

async fn probe_tracks(
    streamer: &dyn Streamer,
    probe: &dyn StreamProbe,
    message: MsgRef,
) -> Result<Tracks, StreamError> {
    let size = streamer.media(message).await?.size;
    let mut tracks = probe.tracks(head(streamer, message, size.min(FIRST)).await?).await?;
    if tracks.audio.is_empty() && tracks.subtitle.is_empty() && size > FIRST {
        tracks = probe.tracks(head(streamer, message, size.min(LONG)).await?).await?;
    }
    Ok(tracks)
}

async fn head(streamer: &dyn Streamer, message: MsgRef, len: u64) -> Result<Bytes, StreamError> {
    let mut pieces = streamer.read(message, 0..len, Profile::Probe).await?;
    let mut buf = Vec::with_capacity(len as usize);
    while let Some(piece) = pieces.next().await {
        buf.extend_from_slice(&piece?);
    }
    Ok(Bytes::from(buf))
}

fn empty() -> Response {
    (
        [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")],
        serde_json::to_string(&Tracks::default()).unwrap_or_default(),
    )
        .into_response()
}

fn answer(message: MsgRef, tracks: &Tracks) -> Response {
    let mut response = (
        [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "private, max-age=3600")],
        serde_json::to_string(tracks).unwrap_or_default(),
    )
        .into_response();
    if let Ok(etag) = HeaderValue::from_str(&format!("\"tracks-{}-{}\"", message.chat, message.message)) {
        response.headers_mut().insert(header::ETAG, etag);
    }
    response
}
