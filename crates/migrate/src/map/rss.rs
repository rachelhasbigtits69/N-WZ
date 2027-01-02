//! Turns WZML-X RSS documents into feeds. `feed`: one title, needing a link; `text`, `lists`: its fields and include
//! or exclude filters.

use bson::{Bson, Document};
use rmlx_store::RssFeed;
use rmlx_types::{Secret, UserId};

pub(crate) fn feed(user: UserId, title: &str, doc: &Document) -> Option<RssFeed> {
    let link = doc.get("link").and_then(Bson::as_str).filter(|link| !link.is_empty())?;
    Some(RssFeed {
        user,
        title: title.to_owned(),
        link: Secret::new(link),
        last_link: text(doc.get("last_feed")),
        last_title: text(doc.get("last_title")),
        include: lists(doc.get("inf")),
        exclude: lists(doc.get("exf")),
        paused: doc.get("paused").and_then(Bson::as_bool).unwrap_or_default(),
        command: text(doc.get("command")),
        sensitive: doc.get("sensitive").and_then(Bson::as_bool).unwrap_or_default(),
        tag: doc.get("tag").and_then(Bson::as_str).map(str::to_owned),
    })
}

fn text(value: Option<&Bson>) -> Option<String> {
    value.and_then(Bson::as_str).filter(|text| !text.is_empty()).map(str::to_owned)
}

fn lists(value: Option<&Bson>) -> Vec<Vec<String>> {
    let Some(groups) = value.and_then(Bson::as_array) else { return Vec::new() };
    groups
        .iter()
        .map(|group| {
            group
                .as_array()
                .map_or(Vec::new(), |words| words.iter().filter_map(Bson::as_str).map(str::to_owned).collect())
        })
        .collect()
}
