//! The crate's own view of one Telegram message, holding what a clone and its filter need. `Kind`: the media carried;
//! `Msg::of`: reads a VaeGram message; `text`, `kind`, `named`: test-only message builders.

use vaegram::types::{Media, Message};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    Document,
    Video,
    Audio,
    Photo,
    Animation,
    Voice,
    VideoNote,
    Text,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Msg {
    pub id: i32,
    pub chat: i64,
    pub group: Option<i64>,
    pub kind: Kind,
    pub name: String,
    pub caption: String,
    pub size: u64,
    pub protected: bool,
    pub skip: bool,
}

impl Msg {
    pub(crate) fn of(m: &Message) -> Self {
        let (kind, name, size) = match &m.media {
            Some(Media::Document(d)) => {
                (Kind::Document, d.file_name.clone().unwrap_or_default(), u64::try_from(d.file_size).unwrap_or(0))
            }
            Some(Media::Video(v)) => {
                (Kind::Video, v.file_name.clone().unwrap_or_default(), u64::try_from(v.file_size).unwrap_or(0))
            }
            Some(Media::Audio(a)) => {
                (Kind::Audio, a.file_name.clone().unwrap_or_default(), u64::try_from(a.file_size).unwrap_or(0))
            }
            Some(Media::Animation(a)) => {
                (Kind::Animation, a.file_name.clone().unwrap_or_default(), u64::try_from(a.file_size).unwrap_or(0))
            }
            Some(Media::Photo(p)) => (Kind::Photo, String::new(), u64::try_from(p.file_size).unwrap_or(0)),
            Some(Media::Voice(v)) => (Kind::Voice, String::new(), u64::try_from(v.file_size).unwrap_or(0)),
            Some(Media::VideoNote(v)) => (Kind::VideoNote, String::new(), u64::try_from(v.file_size).unwrap_or(0)),
            _ => (Kind::Text, String::new(), 0),
        };
        Self {
            id: m.id,
            chat: m.chat.id,
            group: m.media_group_id,
            kind,
            name,
            caption: m.caption().map_or_else(|| m.text().to_owned(), str::to_owned),
            size,
            protected: m.has_protected_content,
            skip: m.service.is_some() || (m.media.is_none() && m.text().is_empty() && m.caption().is_none()),
        }
    }
}

#[cfg(test)]
impl Msg {
    pub(crate) fn text(id: i32, chat: i64, text: &str) -> Self {
        Self {
            id,
            chat,
            group: None,
            kind: Kind::Text,
            name: String::new(),
            caption: text.to_owned(),
            size: 0,
            protected: false,
            skip: text.is_empty(),
        }
    }

    pub(crate) fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self.skip = false;
        self
    }

    pub(crate) fn named(mut self, name: &str) -> Self {
        self.name = name.to_owned();
        self
    }
}
