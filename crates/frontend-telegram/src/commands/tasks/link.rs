//! Finds the link for `/mirror` or `/leech`. `find`: the command's link, else the replied message, downloading a
//! replied `.torrent`, `.nzb` or `.dlc` within a size limit; `file_source`: its source kind; `too_big`: the oversize
//! reply.

use rmlx_engine::args::link::classify;
use rmlx_types::Source;

use crate::client::transport::{Document, Message, Transport, TransportError};
use crate::ui::render::{Rendered, Tr};

pub const FILE_LIMIT: u64 = 10 << 20;

#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    Source(Source),
    Usage,
    TooBig,
}

pub async fn find(transport: &dyn Transport, message: &Message, link: &str) -> Result<Link, TransportError> {
    let classified = |link: &str| classify(link).map_or(Link::Usage, Link::Source);
    if !link.is_empty() {
        return Ok(classified(link));
    }
    let Some(reply) = &message.reply else { return Ok(Link::Usage) };
    if let Some(file) = reply.document.as_ref().and_then(file_source) {
        if reply.document.as_ref().is_some_and(|d| d.size > FILE_LIMIT) {
            return Ok(Link::TooBig);
        }
        return match transport.download(reply.at, FILE_LIMIT).await {
            Ok(bytes) => Ok(Link::Source(file(bytes))),
            Err(TransportError::TooBig(_)) => Ok(Link::TooBig),
            Err(e) => Err(e),
        };
    }
    if reply.document.is_some() || reply.media {
        return Ok(Link::Source(Source::TgMessage { chat: reply.at.chat, message: reply.at.id, last: None }));
    }
    Ok(classified(reply.text.split('\n').next().unwrap_or_default().trim()))
}

fn file_source(document: &Document) -> Option<fn(Vec<u8>) -> Source> {
    let name = document.name.as_deref().unwrap_or_default();
    if document.mime.as_deref() == Some("application/x-bittorrent") || name.ends_with(".torrent") {
        Some(Source::TorrentFile)
    } else if name.ends_with(".dlc") {
        Some(Source::DlcFile)
    } else if name.ends_with(".nzb") {
        Some(Source::NzbFile)
    } else {
        None
    }
}

#[must_use]
pub fn too_big(tr: &Tr) -> Rendered {
    Rendered::from(tr.get("tg_tasks.file_too_big", &[("limit", &format!("{} MiB", FILE_LIMIT >> 20))]))
}

#[cfg(test)]
mod tests {
    use rmlx_types::{ChatRef, Secret, Source};

    use super::{FILE_LIMIT, Link, find, too_big};
    use crate::client::transport::{Document, FakeTransport, Me, Message, MessageRef, TransportError};
    use crate::testing::{BOT, Harness, OWNER};

    const TOPIC: ChatRef = ChatRef { chat: -100, thread: Some(7) };

    fn command(reply: Option<Message>) -> Message {
        Message { reply: reply.map(Box::new), ..Message::new(MessageRef { chat: TOPIC, id: 9 }, "/m") }
    }

    fn reply(text: &str) -> Message {
        Message::new(MessageRef { chat: TOPIC, id: 8 }, text)
    }

    fn document(name: &str, mime: Option<&str>, size: u64) -> Message {
        let document = Document { name: Some(name.into()), mime: mime.map(Into::into), size, duration: 0 };
        Message { document: Some(document), caption: Some("http://a.b".into()), ..reply("") }
    }

    async fn found(fake: &FakeTransport, message: &Message, link: &str) -> Result<Link, TransportError> {
        find(fake, message, link).await
    }

    #[tokio::test]
    async fn the_link_comes_from_the_command_then_the_reply() {
        let fake = FakeTransport::new(Me { id: BOT, ..Me::default() });
        let url = |s: &str| Link::Source(Source::Url(Secret::new(s)));
        let replied = command(Some(reply("https://b.c/x\nhttps://d.e/y")));
        assert_eq!(found(&fake, &replied, "https://a.b/f").await, Ok(url("https://a.b/f")));
        assert_eq!(found(&fake, &replied, "").await, Ok(url("https://b.c/x")));
        assert_eq!(
            found(&fake, &command(Some(reply("  remote:x  "))), "").await,
            Ok(Link::Source(Source::RclonePath("remote:x".into())))
        );
        assert_eq!(found(&fake, &command(None), "").await, Ok(Link::Usage));
        assert_eq!(found(&fake, &command(None), "not a link").await, Ok(Link::Usage));

        let captioned = Message { caption: Some("https://a.b/f".into()), ..reply("") };
        assert_eq!(found(&fake, &command(Some(captioned)), "").await, Ok(Link::Usage));
        let video = Message { media: true, caption: Some("https://a.b/f".into()), ..reply("") };
        let at = Link::Source(Source::TgMessage { chat: TOPIC, message: 8, last: None });
        assert_eq!(found(&fake, &command(Some(video)), "").await, Ok(at.clone()));
        assert_eq!(
            found(&fake, &command(Some(document("a.mkv", Some("video/x-matroska"), 1 << 30))), "").await,
            Ok(at)
        );
    }

    #[tokio::test]
    async fn a_replied_torrent_nzb_or_dlc_is_downloaded_up_to_the_limit() {
        let fake = FakeTransport::new(Me::default());
        let at = MessageRef { chat: TOPIC, id: 8 };
        fake.add_file(at, vec![1, 2, 3]);
        let cases = [
            (document("a.torrent", None, 3), Source::TorrentFile(vec![1, 2, 3])),
            (document("a", Some("application/x-bittorrent"), 3), Source::TorrentFile(vec![1, 2, 3])),
            (document("a.nzb", None, 3), Source::NzbFile(vec![1, 2, 3])),
            (document("a.dlc", None, 3), Source::DlcFile(vec![1, 2, 3])),
        ];
        for (replied, source) in cases {
            assert_eq!(found(&fake, &command(Some(replied)), "").await, Ok(Link::Source(source)));
        }
        let big = document("big.torrent", None, 20 << 20);
        assert_eq!(found(&fake, &command(Some(big)), "").await, Ok(Link::TooBig));
        fake.add_file(at, vec![0; usize::try_from(FILE_LIMIT).unwrap() + 1]);
        let lying = document("small.torrent", None, 3);
        assert_eq!(found(&fake, &command(Some(lying)), "").await, Ok(Link::TooBig));
    }

    #[tokio::test]
    async fn link_pages() {
        let h = Harness::new("").await;
        let tr = h.ctx.tr(h.actor(OWNER).await.user).await;
        insta::assert_snapshot!("link_too_big", too_big(&tr));
    }
}
