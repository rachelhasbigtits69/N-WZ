//! The file a message holds and what its caption needs. `File::of`: reads it, `-n` renaming; `safe_name`: the sender
//! picks the name, so only its last component is kept, without control characters or leading dots, at most 255 bytes.

use rmlx_types::{FileKind, SourceDetails};
use vaegram::types::{Media, Message};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct File {
    pub(super) unique_id: String,
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) kind: FileKind,
    pub(super) details: SourceDetails,
}

impl File {
    pub(super) fn of(message: &Message, rename: Option<&str>) -> Option<Self> {
        let (unique_id, name, mime, size) = match message.media.as_ref()? {
            Media::Document(m) => (&m.file_unique_id, m.file_name.as_deref(), Some(&m.mime_type), m.file_size),
            Media::Video(m) => (&m.file_unique_id, m.file_name.as_deref(), Some(&m.mime_type), m.file_size),
            Media::Audio(m) => (&m.file_unique_id, m.file_name.as_deref(), Some(&m.mime_type), m.file_size),
            Media::Animation(m) => (&m.file_unique_id, m.file_name.as_deref(), Some(&m.mime_type), m.file_size),
            Media::Voice(m) => (&m.file_unique_id, None, Some(&m.mime_type), m.file_size),
            Media::VideoNote(m) => (&m.file_unique_id, None, Some(&m.mime_type), m.file_size),
            Media::Sticker(m) => (&m.file_unique_id, None, Some(&m.mime_type), m.file_size),
            Media::Photo(m) => (&m.file_unique_id, None, None, m.file_size),
            _ => return None,
        };
        let kind = match mime.map(|m| m.split('/').next().unwrap_or_default()) {
            Some("video") => FileKind::Video,
            Some("audio") => FileKind::Audio,
            Some("image") | None => FileKind::Image,
            Some(_) => FileKind::Other,
        };
        Some(Self {
            unique_id: unique_id.clone(),
            name: safe_name(rename.or(name)),
            size: u64::try_from(size).unwrap_or(0),
            kind,
            details: SourceDetails {
                filename: name.map(str::to_owned),
                caption: message.caption().map(str::to_owned),
                mime: mime.cloned(),
            },
        })
    }
}

pub(super) fn safe_name(name: Option<&str>) -> String {
    match name.and_then(|n| n.rsplit(['/', '\\']).next()).map(str::trim) {
        Some(name) if !name.is_empty() && name != "." && name != ".." => rmlx_tools::files::name(name),
        _ => "None".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::safe_name;

    #[test]
    fn a_sender_name_never_leaves_the_task_folder() {
        assert_eq!(safe_name(Some("movie.mkv")), "movie.mkv");
        assert_eq!(safe_name(Some("../../etc/passwd")), "passwd");
        assert_eq!(safe_name(Some("C:\\Windows\\x.dll")), "x.dll");
        assert_eq!(safe_name(Some("a\u{7}b.mkv")), "ab.mkv");
        assert_eq!(safe_name(Some(&"x".repeat(300))).len(), 255);
        for bad in [None, Some(""), Some(".."), Some("a/.."), Some("dir/")] {
            assert_eq!(safe_name(bad), "None", "{bad:?}");
        }
    }
}
