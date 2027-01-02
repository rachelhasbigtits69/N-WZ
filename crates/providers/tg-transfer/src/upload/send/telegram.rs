//! `Sender` over the `rmlx-telegram` clients. `Telegram`: implements it; `route`, `marked`, `post`: silent sends with
//! their buttons, replying or in the topic. A flood wait on the send itself is retried without uploading again; by
//! username the bot reads only groups and channels, by id only a chat the task's owner may read.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_telegram::lease::Seat;
use rmlx_telegram::pool::Pool;
use rmlx_telegram::room::{self, Rights, Room};
use rmlx_types::{BotReads, ChatRef, LeechKind};
use vaegram::enums::{ChatAction, ChatType, ParseMode};
use vaegram::types::{
    InlineKeyboardButton, InlineKeyboardMarkup, InputMedia, Media, Message, PeerRef, Text, UploadedFile,
};
use vaegram::{Client, Error};

use super::{Album, Label, Meter, Outgoing, Sender, Sent, Via, retry};

#[derive(Debug)]
pub(crate) struct Telegram {
    pool: Arc<Pool>,
}

impl Telegram {
    pub(crate) fn new(pool: Arc<Pool>) -> Self {
        Self { pool }
    }

    fn client(&self, via: Via) -> Client {
        let clients = self.pool.clients();
        match via {
            Via::Bot => clients.bot,
            Via::User => clients.user.unwrap_or(clients.bot),
            Via::Helper(seat) => clients.seat(seat).cloned().unwrap_or(clients.bot),
        }
    }
}

macro_rules! route {
    ($send:expr, $chat:expr, $reply:expr) => {{
        let send = $send.disable_notification();
        match ($reply, $chat.thread.and_then(|t| i32::try_from(t).ok())) {
            (Some(id), _) => send.reply_to(id),
            (None, Some(thread)) => send.message_thread_id(thread),
            (None, None) => send,
        }
    }};
}

macro_rules! marked {
    ($send:expr, $out:expr) => {{
        let button = |(text, data): &Label| InlineKeyboardButton::callback(*text, *data);
        match $out.buttons {
            [] => $send,
            row => $send.reply_markup(InlineKeyboardMarkup::new(vec![row.iter().map(button).collect()])),
        }
    }};
}

fn seconds(media: &rmlx_types::LeechMedia) -> i32 {
    media.duration.map_or(0, |d| i32::try_from(d.as_secs()).unwrap_or(i32::MAX))
}

fn dimension(value: Option<u32>) -> i32 {
    value.and_then(|v| i32::try_from(v).ok()).unwrap_or(0)
}

async fn post(
    client: &Client,
    out: &Outgoing<'_>,
    file: &UploadedFile,
    thumb: Option<&Path>,
) -> Result<Message, Error> {
    let (chat, caption, media) = (PeerRef::Id(out.chat.chat), out.caption.clone(), out.media);
    match media.kind {
        LeechKind::Video => {
            let mut send = client
                .send_video(chat, file)
                .caption(caption)
                .supports_streaming()
                .duration(seconds(media))
                .width(dimension(media.width))
                .height(dimension(media.height));
            if let Some(thumb) = thumb {
                send = send.thumb(thumb).cover(thumb);
            }
            route!(marked!(send, out), out.chat, out.reply).await
        }
        LeechKind::Audio => {
            let mut send = client.send_audio(chat, file).caption(caption).duration(seconds(media));
            if let Some(performer) = &media.performer {
                send = send.performer(performer);
            }
            if let Some(title) = &media.title {
                send = send.title(title);
            }
            if let Some(thumb) = thumb {
                send = send.thumb(thumb);
            }
            route!(marked!(send, out), out.chat, out.reply).await
        }
        LeechKind::Photo => route!(client.send_photo(chat, file).caption(caption), out.chat, out.reply).await,
        LeechKind::Document => {
            let mut send = client.send_document(chat, file).caption(caption);
            if let Some(thumb) = thumb {
                send = send.thumb(thumb);
            }
            route!(marked!(send, out), out.chat, out.reply).await
        }
    }
}

fn sent(message: &Message) -> Sent {
    let album = match &message.media {
        Some(Media::Video(_)) => Some(Album::Videos),
        Some(Media::Document(_)) => Some(Album::Documents),
        _ => None,
    };
    Sent { chat: message.chat.id, id: message.id, link: message.link(), album }
}

#[async_trait]
impl Sender for Telegram {
    fn session(&self) -> Option<u64> {
        let clients = self.pool.clients();
        clients.user.map(|_| clients.split)
    }

    async fn send(&self, out: &Outgoing<'_>, meter: &Meter) -> Result<Sent, Error> {
        let client = self.client(out.via);
        let file = client.upload_stream(out.body.open(meter).await?, out.body.len, out.name).await?;
        let message = match retry(|| post(&client, out, &file, out.thumb)).await {
            Err(e) if out.thumb.is_some() && e.is("PHOTO_INVALID_DIMENSIONS") => {
                retry(|| post(&client, out, &file, None)).await
            }
            done => done,
        }?;
        Ok(sent(&message))
    }

    async fn photos(&self, chat: ChatRef, reply: Option<i32>, photos: &[PathBuf]) -> Result<Vec<Sent>, Error> {
        let client = self.client(Via::Bot);
        let peer = PeerRef::Id(chat.chat);
        let caption = |p: &Path| Text::parse(&p.file_name().unwrap_or_default().to_string_lossy(), ParseMode::Disabled);
        if let [photo] = photos {
            let send = client.send_photo(peer, photo).caption(caption(photo));
            return Ok(vec![sent(&route!(send, chat, reply).await?)]);
        }
        let media = photos.iter().map(|p| InputMedia::photo(p.as_path()).caption(caption(p)));
        Ok(route!(client.send_media_group(peer, media), chat, reply).await?.iter().map(sent).collect())
    }

    async fn album(&self, via: Via, chat: ChatRef, reply: Option<i32>, ids: &[i32]) -> Result<Vec<Sent>, Error> {
        let client = self.client(via);
        let peer = PeerRef::Id(chat.chat);
        let messages: Vec<Message> = client.get_messages(peer.clone(), ids).await?.into_iter().flatten().collect();
        let media: Vec<InputMedia<'_>> = messages
            .iter()
            .filter_map(|m| {
                let caption = Text::from_html(&m.html_text());
                match m.media.as_ref()? {
                    Media::Video(video) => Some(InputMedia::video(video).caption(caption)),
                    Media::Document(document) => Some(InputMedia::document(document).caption(caption)),
                    _ => None,
                }
            })
            .collect();
        if media.len() != ids.len() {
            return Err(Error::Unexpected("a message of the album is gone or holds no video or document"));
        }
        Ok(route!(client.send_media_group(peer, media), chat, reply).await?.iter().map(sent).collect())
    }

    async fn delete(&self, via: Via, chat: i64, ids: &[i32]) -> Result<(), Error> {
        self.client(via).delete_messages(PeerRef::Id(chat), ids).await
    }

    async fn save_image(&self, from: (PeerRef, BotReads), id: i32, max: u64, to: &Path) -> Result<bool, Error> {
        let (chat, reads) = from;
        let by_name = matches!(chat, PeerRef::Username(_));
        let client = self.client(Via::Bot);
        if !room::may_read(&client, &chat, reads).await {
            return Ok(false);
        }
        let Some(message) = client.get_messages(chat, &[id]).await?.into_iter().next().flatten() else {
            return Ok(false);
        };
        if by_name && matches!(message.chat.kind, ChatType::Private | ChatType::Bot) {
            return Ok(false);
        }
        let fits = match &message.media {
            Some(Media::Photo(_)) => true,
            Some(Media::Document(d)) => u64::try_from(d.file_size).is_ok_and(|size| size <= max),
            _ => false,
        };
        if fits {
            message.download().save(to).await?;
        }
        Ok(fits)
    }

    fn seats(&self) -> Vec<Seat> {
        self.pool.clients().seats().collect()
    }

    async fn room(&self, via: Via, chat: &PeerRef) -> Result<Room, Error> {
        Room::of(&self.client(via), chat).await
    }

    async fn rights(&self, via: Via, room: Room, who: Option<i64>) -> Result<Rights, Error> {
        room.rights(&self.client(via), who.map_or(PeerRef::Me, PeerRef::Id)).await
    }

    async fn typing(&self, chat: i64) -> Result<(), Error> {
        self.client(Via::Bot).send_chat_action(chat, ChatAction::Typing).await
    }

    async fn copy(&self, from: i64, id: i32, to: ChatRef) -> Result<Sent, Error> {
        let client = self.client(Via::Bot);
        let copy = client.copy_message(to.chat, from, id);
        let message = match to.thread.and_then(|t| i32::try_from(t).ok()) {
            Some(thread) => copy.message_thread_id(thread).await,
            None => copy.await,
        }?;
        Ok(sent(&message))
    }
}
