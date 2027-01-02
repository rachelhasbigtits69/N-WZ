//! Converts stream and playlist documents into records with WZML-X's tokens. `stream`, `playlist`: one record;
//! `expired`, `poster`, `seconds`: field helpers.

use bson::{Bson, Document};
use rmlx_store::{Playlist, Poster, Stream};
use rmlx_types::MsgRef;

use super::int;

pub(crate) fn stream(token: &str, doc: &Document) -> Option<Stream> {
    let chat = int(doc.get("cid"))?;
    let message = int(doc.get("mid"))?;
    let playlist = doc.get("pl").and_then(Bson::as_str).filter(|pl| !pl.is_empty()).map(|pl| {
        let index = int(doc.get("pi")).unwrap_or_default();
        (pl.to_owned(), u32::try_from(index).unwrap_or_default())
    });
    Some(Stream {
        token: token.to_owned(),
        message: MsgRef { chat, message },
        expires: seconds(doc.get("exp")),
        poster: poster(doc),
        playlist,
    })
}

pub(crate) fn playlist(token: &str, doc: &Document) -> Option<Playlist> {
    let streams = doc.get("items")?.as_array()?.iter().filter_map(Bson::as_str).map(str::to_owned).collect();
    Some(Playlist {
        token: token.to_owned(),
        streams,
        expires: seconds(doc.get("exp")),
        name: doc.get("name").and_then(Bson::as_str).unwrap_or_default().to_owned(),
        merged: doc.get("merged").and_then(Bson::as_bool).unwrap_or_default(),
        durations: seconds_array(doc.get("durs")),
        trims: seconds_array(doc.get("trims")),
        poster: poster(doc),
    })
}

pub(crate) fn expired(doc: &Document, now: u64) -> bool {
    int(doc.get("exp")).is_some_and(|exp| exp > 0 && u64::try_from(exp).is_ok_and(|exp| exp <= now))
}

fn poster(doc: &Document) -> Option<Poster> {
    if let Some(url) = doc.get("purl").and_then(Bson::as_str).filter(|url| !url.is_empty()) {
        return Some(Poster::Url(url.to_owned()));
    }
    let chat = int(doc.get("pcid"))?;
    let message = int(doc.get("pmid"))?;
    Some(Poster::Message(MsgRef { chat, message }))
}

fn seconds(value: Option<&Bson>) -> u64 {
    int(value).map_or(0, |value| u64::try_from(value).unwrap_or_default())
}

fn seconds_array(value: Option<&Bson>) -> Vec<u64> {
    let Some(list) = value.and_then(Bson::as_array) else { return Vec::new() };
    list.iter().map(|one| seconds(Some(one))).collect()
}
