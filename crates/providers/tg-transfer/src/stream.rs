//! The `Streamer`: stream bots, else helper bots, read a message's file. `media`: metadata, never leasing a seat;
//! `read`: a byte range as a stream; `poster`: artwork up to 8 MiB; `Reading`: chunks in flight, dropping it cancels
//! and frees seats; `chunk`: one gated read with flood-wait handling; `gate`: `STREAM_GATE` limit.

mod plan;
mod pool;
#[cfg(test)]
mod read_tests;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::ops::Range;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::{
    StreamExt,
    stream::{FuturesOrdered, empty, unfold},
};
use rmlx_telegram::flood::{FloodError, retry};
use rmlx_telegram::lease::{Lease, Loads};
use rmlx_telegram::pool::Pool;
use rmlx_tools::Host;
use rmlx_types::{ByteStream, MsgRef, OptionValue, Profile, Settings, StreamError, StreamMedia, Streamer};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use vaegram::types::{Media, Message, Thumbnail};

use plan::{plan_chunks, shape};
use pool::{Locations, seats};

const POSTER_MAX: i64 = 8 << 20;

struct TgStreamer {
    settings: Arc<dyn Settings>,
    telegram: Option<Arc<Pool>>,
    loads: Loads,
    locations: Arc<Locations>,
    gate: Arc<Semaphore>,
}

fn gate(settings: &dyn Settings) -> usize {
    let gate = match settings.get("STREAM_GATE") {
        Some(OptionValue::Int(n)) if n > 0 => n.max(8),
        _ => 96,
    };
    usize::try_from(gate).unwrap_or(96)
}

pub(crate) fn streamer(host: &Host, telegram: Option<Arc<Pool>>, loads: Loads) -> Arc<dyn Streamer> {
    Arc::new(TgStreamer {
        settings: Arc::clone(&host.settings),
        telegram,
        loads,
        locations: Arc::new(Locations::default()),
        gate: Arc::new(Semaphore::new(gate(&*host.settings))),
    })
}

#[async_trait]
impl Streamer for TgStreamer {
    async fn media(&self, at: MsgRef) -> Result<StreamMedia, StreamError> {
        let Some(telegram) = &self.telegram else { return Err(StreamError::NoClient) };
        let clients = telegram.clients();
        let Some(seat) = seats(&clients).into_iter().min_by_key(|&seat| self.loads.load(seat)) else {
            return Err(StreamError::NoClient);
        };
        let Some(client) = clients.seat(seat) else { return Err(StreamError::NoClient) };
        match self.locations.message(seat, client, at).await {
            Ok(message) => media(&message).ok_or(StreamError::Gone),
            Err(StreamError::Gone) => {
                self.locations.forget(at);
                Err(StreamError::Gone)
            }
            Err(error) => Err(error),
        }
    }

    async fn read(&self, at: MsgRef, range: Range<u64>, profile: Profile) -> Result<ByteStream, StreamError> {
        let Some(telegram) = &self.telegram else { return Err(StreamError::NoClient) };
        let clients = telegram.clients();
        let shape = shape(profile, &*self.settings);
        let mut remaining = seats(&clients);
        let mut held = Vec::new();
        while held.len() < shape.clients {
            let Some(lease) = self.loads.lease_within(remaining.iter().copied(), shape.per_client) else { break };
            remaining.retain(|&seat| seat != lease.seat());
            held.push(lease);
        }
        let mut messages = Vec::new();
        for lease in &held {
            let Some(client) = clients.seat(lease.seat()) else { continue };
            match self.locations.message(lease.seat(), client, at).await {
                Ok(message) => messages.push(message),
                Err(StreamError::Gone) => {
                    self.locations.forget(at);
                    return Err(StreamError::Gone);
                }
                Err(error) => return Err(error),
            }
        }
        let Some(first) = messages.first() else { return Err(StreamError::NoClient) };
        let Some(size) = media(first).map(|found| found.size) else { return Err(StreamError::Gone) };
        let end = range.end.min(size);
        if range.start >= end {
            return Ok(empty().boxed());
        }
        Ok(unfold(
            Reading {
                plan: plan_chunks(range.start, end, &shape),
                next: 0,
                flight: FuturesOrdered::new(),
                messages,
                leases: held,
                gate: Arc::clone(&self.gate),
                locations: Arc::clone(&self.locations),
                at,
                start: range.start,
                end,
                window: shape.window,
            },
            |mut state| async move {
                loop {
                    while state.flight.len() < state.window && state.next < state.plan.len() {
                        let (off, len) = state.plan[state.next];
                        let message = Arc::clone(&state.messages[state.next % state.messages.len()]);
                        state.flight.push_back(Box::pin(chunk(
                            Arc::clone(&state.gate),
                            Arc::clone(&state.locations),
                            message,
                            Cut { at: state.at, start: state.start, end: state.end, off, len },
                        )));
                        state.next += 1;
                    }
                    if state.flight.is_empty() {
                        return None;
                    }
                    match state.flight.next().await {
                        Some(Ok(piece)) if !piece.is_empty() => return Some((Ok(piece), state)),
                        Some(Ok(_)) => continue,
                        Some(Err(error)) => {
                            state.next = state.plan.len();
                            state.flight = FuturesOrdered::new();
                            return Some((Err(error), state));
                        }
                        None => return None,
                    }
                }
            },
        )
        .boxed())
    }

    async fn poster(&self, at: MsgRef) -> Result<Bytes, StreamError> {
        let Some(telegram) = &self.telegram else { return Err(StreamError::NoClient) };
        let clients = telegram.clients();
        let Some(seat) = seats(&clients).into_iter().min_by_key(|&seat| self.loads.load(seat)) else {
            return Err(StreamError::NoClient);
        };
        let Some(client) = clients.seat(seat) else { return Err(StreamError::NoClient) };
        let message = match self.locations.message(seat, client, at).await {
            Ok(message) => message,
            Err(StreamError::Gone) => {
                self.locations.forget(at);
                return Err(StreamError::Gone);
            }
            Err(error) => return Err(error),
        };
        let thumb = match message.media.as_ref() {
            Some(Media::Photo(photo)) if photo.file_size <= POSTER_MAX => {
                let bytes = message.download().await.map_err(failed)?;
                return poster_bytes(bytes);
            }
            Some(Media::Document(m)) => largest(&m.thumbs),
            Some(Media::Video(m)) => largest(&m.thumbs),
            Some(Media::Audio(m)) => largest(&m.thumbs),
            Some(Media::Animation(m)) => largest(&m.thumbs),
            _ => return Err(StreamError::Gone),
        };
        let Some(thumb) = thumb.filter(|thumb| thumb.file_size <= POSTER_MAX) else {
            return Err(StreamError::Gone);
        };
        let bytes = client.download_media(thumb.file_id.as_str()).await.map_err(failed)?;
        poster_bytes(bytes)
    }
}

struct Reading {
    plan: Vec<(u64, u64)>,
    next: usize,
    flight: FuturesOrdered<Chunk>,
    messages: Vec<Arc<Message>>,
    #[allow(dead_code, reason = "held for its Drop: it frees the seats when the read ends")]
    leases: Vec<Lease>,
    gate: Arc<Semaphore>,
    locations: Arc<Locations>,
    at: MsgRef,
    start: u64,
    end: u64,
    window: usize,
}

type Chunk = Pin<Box<dyn Future<Output = Result<Bytes, StreamError>> + Send>>;

struct Cut {
    at: MsgRef,
    start: u64,
    end: u64,
    off: u64,
    len: u64,
}

async fn chunk(
    gate: Arc<Semaphore>,
    locations: Arc<Locations>,
    message: Arc<Message>,
    cut: Cut,
) -> Result<Bytes, StreamError> {
    let Ok(_permit) = gate.acquire().await else {
        return Err(StreamError::Failed("the read gate is closed".into()));
    };
    let cancel = CancellationToken::new();
    match retry(&cancel, Some(Duration::from_secs(30)), || async {
        message.download().offset(cut.off).limit(cut.len).await
    })
    .await
    {
        Ok(bytes) => {
            let lo = cut.start.max(cut.off) - cut.off;
            let hi = cut.end.min(cut.off.saturating_add(cut.len)) - cut.off;
            if lo >= hi {
                return Ok(Bytes::new());
            }
            if bytes.len() < hi as usize {
                return Err(StreamError::Failed("short read".into()));
            }
            Ok(Bytes::from(bytes).slice(lo as usize..hi as usize))
        }
        Err(FloodError::Telegram(error)) => {
            if error.flood_wait().is_none() {
                locations.forget(cut.at);
            }
            Err(StreamError::Failed(error.to_string()))
        }
        Err(FloodError::Cancelled) => Err(StreamError::Failed(FloodError::Cancelled.to_string())),
    }
}

fn largest(thumbs: &[Thumbnail]) -> Option<&Thumbnail> {
    thumbs.iter().max_by_key(|thumb| thumb.file_size)
}

fn failed(error: vaegram::Error) -> StreamError {
    StreamError::Failed(error.to_string())
}

fn poster_bytes(bytes: Vec<u8>) -> Result<Bytes, StreamError> {
    (!bytes.is_empty()).then(|| Bytes::from(bytes)).ok_or(StreamError::Gone)
}

fn media(message: &Message) -> Option<StreamMedia> {
    let (unique_id, name, size, mime, seconds) = match message.media.as_ref()? {
        Media::Document(m) => (&m.file_unique_id, m.file_name.as_deref(), m.file_size, m.mime_type.as_str(), None),
        Media::Video(m) => {
            (&m.file_unique_id, m.file_name.as_deref(), m.file_size, m.mime_type.as_str(), Some(m.duration))
        }
        Media::Audio(m) => {
            (&m.file_unique_id, m.file_name.as_deref(), m.file_size, m.mime_type.as_str(), Some(m.duration))
        }
        Media::Animation(m) => {
            (&m.file_unique_id, m.file_name.as_deref(), m.file_size, m.mime_type.as_str(), Some(m.duration))
        }
        Media::Voice(m) => (&m.file_unique_id, None, m.file_size, m.mime_type.as_str(), Some(m.duration)),
        Media::VideoNote(m) => (&m.file_unique_id, None, m.file_size, m.mime_type.as_str(), Some(m.duration)),
        Media::Sticker(m) => (&m.file_unique_id, None, m.file_size, m.mime_type.as_str(), None),
        Media::Photo(m) => (&m.file_unique_id, None, m.file_size, "image/jpeg", None),
        _ => return None,
    };
    let size = u64::try_from(size).unwrap_or(0);
    (size > 0).then(|| StreamMedia {
        unique_id: unique_id.to_owned(),
        name: name.filter(|n| !n.is_empty()).map(rmlx_tools::files::name).unwrap_or_default(),
        size,
        mime: mime.to_owned(),
        duration: seconds.and_then(|s| u64::try_from(s).ok()).filter(|&s| s > 0),
    })
}
