//! Builds the playlist and merge bodies. `listing`: resolvable, readable streams; `merge`: a merged playlist's parts;
//! `assemble`: the shared timeline with cuts; `trims_for`: stored trims, else split-part overlap. Partial results are
//! cached only briefly.

use std::sync::Arc;
use std::time::Duration;

use rmlx_store::Playlist;
use rmlx_types::{StreamError, StreamMedia};
use serde::Serialize;

use super::cache::{BuildKey, Caches};
use super::trims::split_trims;
use crate::state::Web;

const PARTIAL_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize)]
pub(super) struct Item {
    pub(super) token: String,
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) mime: String,
    pub(super) playable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Listing {
    pub(super) name: String,
    pub(super) items: Vec<Item>,
    pub(super) poster: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Part {
    pub(super) token: String,
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) mime: String,
    pub(super) dur: u64,
    pub(super) trim: u64,
    pub(super) start: u64,
    pub(super) span: u64,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Merge {
    pub(super) token: String,
    pub(super) name: String,
    pub(super) mime: String,
    pub(super) size: u64,
    pub(super) duration: u64,
    pub(super) count: usize,
    pub(super) partial: bool,
    pub(super) parts: Vec<Part>,
}

struct Kept {
    token: String,
    name: String,
    size: u64,
    mime: String,
    dur: u64,
    trim: u64,
}

impl Kept {
    fn new(index: usize, token: &str, media: StreamMedia, doc: &Playlist) -> Self {
        Self {
            token: token.to_owned(),
            name: if media.name.is_empty() { "Untitled".into() } else { media.name },
            size: media.size,
            mime: media.mime,
            dur: doc.durations.get(index).copied().unwrap_or(0),
            trim: doc.trims.get(index).copied().unwrap_or(0),
        }
    }
}

fn named(name: &str) -> String {
    if name.is_empty() { "Untitled".into() } else { name.to_owned() }
}

pub(super) async fn listing(web: &Web, caches: &Caches, token: &str) -> Result<Option<Listing>, StreamError> {
    let doc = match web.core.playlist(token).await {
        Ok(Some(doc)) => doc,
        Ok(None) => {
            caches.drop_list(token);
            return Ok(None);
        }
        Err(err) => return Err(StreamError::Failed(err.to_string())),
    };
    let now = web.clock.now();
    if let Some(hit) = caches.list(token, now) {
        return Ok(Some(hit));
    }
    let lock = caches.lock_build(BuildKey::List(token.to_owned()));
    let _held = Arc::clone(&lock).lock_owned().await;
    if let Some(hit) = caches.list(token, now) {
        return Ok(Some(hit));
    }
    let Some(streamer) = web.streamer.as_deref() else { return Err(StreamError::NoClient) };
    let mut items = Vec::with_capacity(doc.streams.len());
    let mut whole = true;
    for item in &doc.streams {
        let stream = match web.core.stream_resolve(item).await {
            Ok(Some(stream)) => stream,
            _ => {
                whole = false;
                continue;
            }
        };
        match streamer.media(stream.message).await {
            Ok(media) => items.push(Item {
                token: item.clone(),
                name: named(&media.name),
                size: media.size,
                mime: media.mime.clone(),
                playable: media.mime.starts_with("video/") || media.mime.starts_with("audio/"),
            }),
            Err(StreamError::NoClient) => return Err(StreamError::NoClient),
            Err(err) => {
                tracing::error!(%err, "playlist probe failed for {item}");
                whole = false;
            }
        }
    }
    let name = if doc.name.is_empty() {
        items.first().map_or_else(|| "Playlist".into(), |first| first.name.clone())
    } else {
        doc.name.clone()
    };
    let listing = Listing { name, poster: doc.poster.is_some() || !items.is_empty(), items };
    let until = if whole { None } else { Some(now + PARTIAL_TTL) };
    caches.set_list(token, listing.clone(), until);
    Ok(Some(listing))
}

pub(super) async fn merge(web: &Web, caches: &Caches, token: &str) -> Result<Option<Merge>, StreamError> {
    let doc = match web.core.playlist(token).await {
        Ok(Some(doc)) => doc,
        Ok(None) => {
            caches.drop_merge(token);
            return Ok(None);
        }
        Err(err) => return Err(StreamError::Failed(err.to_string())),
    };
    if !doc.merged {
        caches.drop_merge(token);
        return Ok(None);
    }
    let now = web.clock.now();
    if let Some(hit) = caches.merge(token, now) {
        return Ok(Some(hit));
    }
    let lock = caches.lock_build(BuildKey::Merge(token.to_owned()));
    let _held = Arc::clone(&lock).lock_owned().await;
    if let Some(hit) = caches.merge(token, now) {
        return Ok(Some(hit));
    }
    let Some(streamer) = web.streamer.as_deref() else { return Err(StreamError::NoClient) };
    let mut kept: Vec<Kept> = Vec::with_capacity(doc.streams.len());
    let mut partial = false;
    for (index, item) in doc.streams.iter().enumerate() {
        let stream = match web.core.stream_resolve(item).await {
            Ok(Some(stream)) => stream,
            _ => {
                partial = true;
                continue;
            }
        };
        match streamer.media(stream.message).await {
            Ok(media) => kept.push(Kept::new(index, item, media, &doc)),
            Err(StreamError::NoClient) => return Err(StreamError::NoClient),
            Err(err) => {
                tracing::error!(%err, "merge probe failed for {item}");
                partial = true;
            }
        }
    }
    if kept.is_empty() {
        return Ok(None);
    }
    let merged = assemble(token, &doc.name, &kept, partial);
    caches.set_merge(token, merged.clone(), partial.then_some(now + PARTIAL_TTL));
    Ok(Some(merged))
}

fn assemble(token: &str, doc_name: &str, kept: &[Kept], partial: bool) -> Merge {
    let cuts = trims_for(kept);
    let mut parts = Vec::with_capacity(kept.len());
    let mut at = 0;
    let mut size = 0;
    for (part, trim) in kept.iter().zip(cuts) {
        let span = part.dur.saturating_sub(trim);
        parts.push(Part {
            token: part.token.clone(),
            name: part.name.clone(),
            size: part.size,
            mime: part.mime.clone(),
            dur: part.dur,
            trim,
            start: at,
            span,
        });
        at += span;
        size += part.size;
    }
    let first = &parts[0];
    Merge {
        token: token.to_owned(),
        name: if doc_name.is_empty() { first.name.clone() } else { doc_name.to_owned() },
        mime: first.mime.clone(),
        size,
        duration: at,
        count: parts.len(),
        partial,
        parts,
    }
}

fn trims_for(kept: &[Kept]) -> Vec<u64> {
    let cuts: Vec<u64> = kept.iter().map(|part| part.trim).collect();
    if cuts.iter().any(|cut| *cut != 0) {
        return cuts;
    }
    let names: Vec<&str> = kept.iter().map(|part| part.name.as_str()).collect();
    split_trims(&names).unwrap_or(cuts)
}

#[cfg(test)]
mod tests {
    use super::{Kept, assemble};

    fn part(dur: u64, trim: u64, name: &str) -> Kept {
        Kept { token: format!("t{name}"), name: name.into(), size: 100, mime: "video/mp4".into(), dur, trim }
    }

    #[test]
    fn a_merges_parts_share_one_timeline() {
        let kept = [part(600, 0, "One.mp4"), part(600, 4, "Two.mp4"), part(300, 4, "Three.mp4")];
        let merged = assemble("tok", "Show", &kept, false);
        let starts: Vec<u64> = merged.parts.iter().map(|part| part.start).collect();
        let spans: Vec<u64> = merged.parts.iter().map(|part| part.span).collect();
        assert_eq!(starts, [0, 600, 1196]);
        assert_eq!(spans, [600, 596, 296]);
        assert_eq!(merged.duration, 1492);
        assert_eq!(merged.count, 3);
        assert_eq!(merged.size, 300);
        assert!(!merged.partial);
    }
}
