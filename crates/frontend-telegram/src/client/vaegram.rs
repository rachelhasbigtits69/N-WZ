//! `Transport` over a VaeGram client, and its updates as `Incoming`. `Bot`: follows the pool's main bot across reloads;
//! `Telegram`: the swappable client; `listen`: forwards updates to the frontend; `text`, `keyboard`, `source`: convert
//! outgoing values, never parsing text as markup; `classic`: a message without rich parts, for captions and when
//! Telegram refuses the rich one, its in-text buttons moved below; `error`, `user`, `message`, `callback`: convert
//! incoming ones.

use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use rmlx_telegram::pool::Pool;
use rmlx_telegram::room::{self, Room, RoomKind};
use rmlx_types::{ChatRef, UserId};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::warn;
use vaegram::enums::{ChatAction, ChatType};
use vaegram::types::{
    BotCommand as VgCommand, ButtonStyle as VgStyle, CallbackOrigin, CallbackQuery, FileSource, InlineKeyboardButton,
    InlineKeyboardMarkup, InputMedia, InputRichMessage, LinkPreviewOptions, Media as VgMedia, MessageText, PeerRef,
    ReplyMarkup, Text, Upload, WebAppInfo,
};
use vaegram::{Client, Error, filters};

use crate::client::rich::{blocks, wanted};
use crate::client::transport::{
    BotCommand, Callback, ChatInfo, Document, Incoming, Me, Message, MessageRef, PhotoFile, Transport, TransportError,
    User,
};
use crate::dispatch::handler::Sessions;
use crate::ui::render::{Action, Button, ButtonStyle, Kind, Media, Photo, Piece, Rendered};

#[derive(Debug)]
pub struct Bot {
    pool: Arc<Pool>,
    transport: Arc<Telegram>,
    updates: mpsc::Sender<Incoming>,
}

impl Bot {
    pub fn new(pool: Arc<Pool>, updates: mpsc::Sender<Incoming>) -> Self {
        let bot = pool.clients().bot;
        listen(&bot, &updates);
        Self { pool, transport: Arc::new(Telegram::new(bot)), updates }
    }

    pub fn transport(&self) -> Arc<Telegram> {
        Arc::clone(&self.transport)
    }

    pub async fn run(&self, stop: &CancellationToken) {
        self.pool.run(stop, &|bot| self.follow(bot)).await;
    }

    fn follow(&self, bot: &Client) {
        listen(bot, &self.updates);
        self.transport.swap(bot.clone());
    }
}

#[async_trait]
impl Sessions for Bot {
    async fn reload(&self) -> Result<(), TransportError> {
        self.pool.reload(&|bot| self.follow(bot)).await.map_err(|e| TransportError::Failed(e.to_string()))
    }

    fn forget(&self, user: UserId) {
        self.pool.forget(user.0);
    }

    fn counts(&self) -> Option<(usize, usize)> {
        Some(self.pool.counts())
    }
}

const MESSAGE: usize = 4096;
const CAPTION: usize = 1024;
const ANSWER: usize = 200;
const RICH: usize = 30_000;
const TOO_LONG: [&str; 2] = ["MEDIA_CAPTION_TOO_LONG", "MESSAGE_TOO_LONG"];

#[derive(Debug)]
pub struct Telegram(RwLock<Client>);

impl Telegram {
    #[must_use]
    pub fn new(client: Client) -> Self {
        Self(RwLock::new(client))
    }

    pub fn swap(&self, client: Client) -> Client {
        std::mem::replace(&mut *self.0.write().unwrap_or_else(PoisonError::into_inner), client)
    }

    fn client(&self) -> Client {
        self.0.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    async fn post(
        &self,
        to: ChatRef,
        reply_to: Option<i64>,
        r: &Rendered,
        quiet: bool,
    ) -> Result<VgMessage, TransportError> {
        let (client, r) = (self.client(), &*r.reachable());
        macro_rules! sent {
            ($request:expr, $keyboard:expr) => {{
                let mut request = $request;
                if let Some(topic) = to.thread {
                    request = request.message_thread_id(id(topic)?);
                }
                if let Some(reply) = reply_to.filter(|reply| *reply != 0) {
                    request = request.reply_to(id(reply)?);
                }
                if let Some(keyboard) = $keyboard {
                    request = request.reply_markup(keyboard);
                }
                if quiet {
                    request = request.disable_notification();
                }
                request.await
            }};
        }
        if r.media().is_none() && wanted(r.pieces()) {
            match sent!(client.send_rich_message(to.chat, rich(r)), keyboard(r.keyboard())) {
                Err(e) if refused(&e) => warn!(error = %e, "a rich message is sent again as a plain one"),
                done => return done.map_err(error),
            }
        }
        let (text, keyboard) = classic(r, if r.media().is_some() { CAPTION } else { MESSAGE });
        let sent = match r.media() {
            Some(Media::Document { name, data }) => {
                sent!(client.send_document(to.chat, Upload::bytes(name, data)).caption(text), keyboard)
            }
            Some(Media::Photo(photo)) => sent!(client.send_photo(to.chat, source(photo)?).caption(text), keyboard),
            None if quiet || r.no_preview() => {
                let mut preview = LinkPreviewOptions::new();
                preview.is_disabled = true;
                sent!(client.send_message(to.chat, text).link_preview_options(preview), keyboard)
            }
            None => sent!(client.send_message(to.chat, text), keyboard),
        };
        sent.map_err(|e| if e.is_file_reference_error() { TransportError::BadPhoto } else { error(e) })
    }
}

fn rich(r: &Rendered) -> InputRichMessage {
    InputRichMessage::blocks(blocks(&r.fitting(RICH))).no_autolink(true)
}

fn refused(e: &Error) -> bool {
    !e.is("MESSAGE_NOT_MODIFIED") && e.rpc().is_some_and(|rpc| rpc.code == 400)
}

fn classic(r: &Rendered, limit: usize) -> (Text, Option<InlineKeyboardMarkup>) {
    let taps = r.taps();
    let rows: Vec<Vec<Button>> = taps.chunks(2).map(<[Button]>::to_vec).chain(r.keyboard().iter().cloned()).collect();
    (text(&r.fitting(limit)), keyboard(&rows))
}

type VgMessage = vaegram::types::Message;

pub fn listen(client: &Client, updates: &mpsc::Sender<Incoming>) {
    for edited in [false, true] {
        let tx = updates.clone();
        let handler = move |m: VgMessage| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(Incoming::Message(message(&m, edited).await)).await;
                Ok(())
            }
        };
        if edited {
            client.on_edited_message(filters::all(), handler);
        } else {
            client.on_message(filters::all(), handler);
        }
    }
    let tx = updates.clone();
    client.on_callback_query(filters::all(), move |q: CallbackQuery| {
        let tx = tx.clone();
        async move {
            if let Some(callback) = callback(&q).await {
                let _ = tx.send(Incoming::Callback(callback)).await;
            }
            Ok(())
        }
    });
}

pub(crate) fn text(pieces: &[Piece]) -> Text {
    pieces.iter().fold(Text::new(), |text, piece| match piece {
        Piece::Plain(plain) => text.plain(plain.as_str()),
        Piece::Styled(kind, inner) => {
            let inner = self::text(inner);
            match kind {
                Kind::Bold | Kind::Heading => text.bold(inner),
                Kind::Italic => text.italic(inner),
                Kind::Underline => text.underline(inner),
                Kind::Strike => text.strike(inner),
                Kind::Spoiler => text.spoiler(inner),
                Kind::Code => text.code(inner),
                Kind::Pre(language) => text.pre(inner, language.as_str()),
                Kind::Link(url) | Kind::Tap(Action::Url(url) | Action::WebApp(url), _) => {
                    text.link(inner, url.as_str())
                }
                Kind::Rule | Kind::Tap(Action::Callback(_), _) => text,
                Kind::Mention(user) => text.mention(inner, *user),
                Kind::Blockquote { expandable } => text.blockquote(inner, *expandable),
            }
        }
    })
}

fn keyboard(rows: &[Vec<Button>]) -> Option<InlineKeyboardMarkup> {
    let button = |b: &Button| {
        let button = match &b.action {
            Action::Callback(data) => InlineKeyboardButton::callback(&b.text, data.to_string()),
            Action::Url(url) => InlineKeyboardButton::url(&b.text, url),
            Action::WebApp(url) => InlineKeyboardButton::web_app(&b.text, WebAppInfo::new(url)),
        };
        button.style(match b.style {
            ButtonStyle::Default => VgStyle::Default,
            ButtonStyle::Primary => VgStyle::Primary,
            ButtonStyle::Success => VgStyle::Success,
            ButtonStyle::Danger => VgStyle::Danger,
        })
    };
    (!rows.is_empty()).then(|| InlineKeyboardMarkup::new(rows.iter().map(|row| row.iter().map(button).collect())))
}

fn source(photo: &Photo) -> Result<FileSource<'static>, TransportError> {
    match photo {
        Photo::Url(url) => FileSource::url(url.as_str()),
        Photo::Id(id) => FileSource::file_id(id),
    }
    .map_err(|_| TransportError::BadPhoto)
}

const BAD_PHOTO: [&str; 4] = ["PHOTO_INVALID_DIMENSIONS", "WEBPAGE_CURL_FAILED", "WEBPAGE_MEDIA_EMPTY", "MEDIA_EMPTY"];

fn id(id: i64) -> Result<i32, TransportError> {
    i32::try_from(id).map_err(|_| TransportError::Gone)
}

pub(crate) fn error(e: Error) -> TransportError {
    if let Some(wait) = e.flood_wait() {
        return TransportError::Flood(wait);
    }
    match &e {
        Error::PeerNotFound(_) | Error::ChatNotJoined => return TransportError::Gone,
        Error::InvalidKeyboard { .. } => return TransportError::BadButtons,
        Error::FileSize { limit, .. } => return TransportError::TooBig(*limit),
        _ => {}
    }
    match e.rpc() {
        Some(rpc) if rpc.is("USER_IS_BLOCKED") => TransportError::Blocked,
        Some(rpc) if rpc.is("INPUT_USER_DEACTIVATED") => TransportError::Deactivated,
        Some(rpc) if BAD_PHOTO.iter().any(|name| rpc.is(name)) => TransportError::BadPhoto,
        Some(rpc) if ["BUTTON_", "REPLY_MARKUP_"].iter().any(|start| rpc.name.starts_with(start)) => {
            TransportError::BadButtons
        }
        Some(rpc) if matches!(rpc.code, 400 | 403 | 404 | 406) => TransportError::Gone,
        _ => TransportError::Failed(e.to_string()),
    }
}

fn user(u: &vaegram::types::User) -> User {
    let name = match &u.last_name {
        Some(last) => format!("{} {last}", u.first_name),
        None => u.first_name.clone(),
    };
    User { id: u.id, name, username: u.username.clone(), dc_id: u.dc_id, language_code: u.language_code.clone() }
}

fn chat(m: &VgMessage) -> ChatRef {
    ChatRef { chat: m.chat.id, thread: m.message_thread_id.filter(|_| m.is_topic_message).map(i64::from) }
}

async fn message(m: &VgMessage, edited: bool) -> Message {
    let reply = m.reply_to_message().await.ok().flatten().map(|r| Box::new(shallow(&r, false)));
    Message { reply, ..shallow(m, edited) }
}

fn shallow(m: &VgMessage, edited: bool) -> Message {
    let (name, mime, size, duration) = match &m.media {
        Some(VgMedia::Document(d)) => (d.file_name.clone(), d.mime_type.as_str(), d.file_size, 0),
        Some(VgMedia::Video(v)) => (v.file_name.clone(), v.mime_type.as_str(), v.file_size, v.duration),
        Some(VgMedia::Audio(a)) => (a.file_name.clone(), a.mime_type.as_str(), a.file_size, a.duration),
        Some(VgMedia::Animation(a)) => (a.file_name.clone(), a.mime_type.as_str(), a.file_size, a.duration),
        Some(VgMedia::Voice(v)) => (None, v.mime_type.as_str(), v.file_size, v.duration),
        Some(VgMedia::VideoNote(v)) => (None, v.mime_type.as_str(), v.file_size, v.duration),
        _ => (None, "", -1, 0),
    };
    let duration = duration.unsigned_abs();
    let file = (size >= 0).then(|| Document { name, mime: Some(mime.to_owned()), size: size.unsigned_abs(), duration });
    let document = file.clone().filter(|_| matches!(m.media, Some(VgMedia::Document(_))));
    let photo = match &m.media {
        Some(VgMedia::Photo(p)) => Some(PhotoFile { id: p.file_id.clone(), size: p.file_size.unsigned_abs() }),
        _ => None,
    };
    Message {
        at: MessageRef { chat: chat(m), id: m.id.into() },
        private: m.chat.kind == ChatType::Private,
        sender: m.from_user.as_deref().map(user),
        text: m.text().to_owned(),
        caption: m.caption().map(str::to_owned),
        media: m.media.is_some() && document.is_none(),
        document,
        photo,
        file,
        reply: None,
        forwarded: m.forward_origin.is_some(),
        edited,
    }
}

async fn callback(q: &CallbackQuery) -> Option<Callback> {
    let CallbackOrigin::Message { chat, message_id, .. } = &q.origin else { return None };
    let thread = q.message().await.ok().flatten().and_then(|m| self::chat(&m).thread);
    Some(Callback {
        id: q.id,
        from: user(&q.from_user),
        message: MessageRef { chat: ChatRef { chat: chat.id, thread }, id: (*message_id).into() },
        data: q.data.clone(),
    })
}

#[async_trait]
impl Transport for Telegram {
    async fn send(&self, to: ChatRef, reply_to: Option<i64>, message: &Rendered) -> Result<MessageRef, TransportError> {
        let sent = self.post(to, reply_to, message, false).await?;
        Ok(MessageRef { chat: to, id: sent.id.into() })
    }

    async fn send_quiet(&self, to: ChatRef, message: &Rendered) -> Result<MessageRef, TransportError> {
        let sent = self.post(to, None, message, true).await?;
        Ok(MessageRef { chat: to, id: sent.id.into() })
    }

    async fn edit(&self, message: MessageRef, rendered: &Rendered) -> Result<(), TransportError> {
        let (client, id, rendered) = (self.client(), id(message.id)?, &*rendered.reachable());
        let edit = async |limit| {
            let (text, keyboard) = classic(rendered, limit);
            let mut request = client.edit_message_text(message.chat.chat, id, text);
            if rendered.no_preview() {
                let mut preview = LinkPreviewOptions::new();
                preview.is_disabled = true;
                request = request.link_preview_options(preview);
            }
            if let Some(keyboard) = keyboard {
                request = request.reply_markup(keyboard);
            }
            request.await
        };
        if wanted(rendered.pieces()) {
            let mut request = client.edit_message_text(message.chat.chat, id, MessageText::from(rich(rendered)));
            if let Some(keyboard) = keyboard(rendered.keyboard()) {
                request = request.reply_markup(keyboard);
            }
            match request.await {
                Err(e) if e.is("MESSAGE_NOT_MODIFIED") => return Ok(()),
                Err(e) if refused(&e) => {}
                done => return done.map(drop).map_err(error),
            }
        }
        let edited = match edit(MESSAGE).await {
            Err(e) if TOO_LONG.iter().any(|name| e.is(name)) => edit(CAPTION).await,
            edited => edited,
        };
        match edited {
            Err(e) if e.is("MESSAGE_NOT_MODIFIED") => Ok(()),
            done => done.map(drop).map_err(error),
        }
    }

    async fn edit_photo(&self, message: MessageRef, rendered: &Rendered) -> Result<(), TransportError> {
        let Some(Media::Photo(photo)) = rendered.media() else {
            return Err(TransportError::Failed("edit_photo without a photo".into()));
        };
        let (client, rendered) = (self.client(), &*rendered.reachable());
        let (text, keyboard) = classic(rendered, CAPTION);
        let media = InputMedia::photo(source(photo)?).caption(text);
        let mut request = client.edit_message_media(message.chat.chat, id(message.id)?, media);
        if let Some(keyboard) = keyboard {
            request = request.reply_markup(keyboard);
        }
        match request.await {
            Err(e) if e.is("MESSAGE_NOT_MODIFIED") => Ok(()),
            Err(e) if e.is_file_reference_error() => Err(TransportError::BadPhoto),
            done => done.map(drop).map_err(error),
        }
    }

    async fn delete(&self, message: MessageRef) -> Result<(), TransportError> {
        self.client().delete_messages(message.chat.chat, &[id(message.id)?]).await.map(drop).map_err(error)
    }

    async fn answer(&self, callback: i64, answer: &Rendered, alert: bool) -> Result<(), TransportError> {
        let client = self.client();
        let mut request = client.answer_callback_query(callback);
        let text = text(&Rendered::from(answer.text()).fitting(ANSWER)).as_str().to_owned();
        if !text.is_empty() {
            request = request.text(text);
        }
        if alert {
            request = request.alert();
        }
        request.await.map(drop).map_err(error)
    }

    async fn copy(
        &self,
        from: MessageRef,
        to: ChatRef,
        forward: bool,
        silent: bool,
    ) -> Result<MessageRef, TransportError> {
        let (client, ids) = (self.client(), [id(from.id)?]);
        macro_rules! sent {
            ($request:expr) => {{
                let mut request = $request;
                if let Some(topic) = to.thread {
                    request = request.message_thread_id(id(topic)?);
                }
                if silent {
                    request = request.disable_notification();
                }
                request.await.map_err(error)
            }};
        }
        let sent = if forward {
            let sent = sent!(client.forward_messages(to.chat, from.chat.chat, &ids))?;
            sent.into_iter().next().ok_or(TransportError::Gone)?
        } else {
            sent!(client.copy_message(to.chat, from.chat.chat, ids[0]))?
        };
        Ok(MessageRef { chat: to, id: sent.id.into() })
    }

    async fn copy_onto(&self, from: MessageRef, onto: MessageRef) -> Result<(), TransportError> {
        let client = self.client();
        let source = client.get_messages(from.chat.chat, &[id(from.id)?]).await.map_err(error)?;
        let source = source.into_iter().flatten().next().ok_or(TransportError::Gone)?;
        let text = Text::from_html(&source.html_text());
        let mut request = client.edit_message_text(onto.chat.chat, id(onto.id)?, text);
        if let Some(ReplyMarkup::Inline(keyboard)) = source.reply_markup() {
            request = request.reply_markup(keyboard);
        }
        match request.await {
            Err(e) if e.is("MESSAGE_NOT_MODIFIED") => Ok(()),
            done => done.map(drop).map_err(error),
        }
    }

    async fn download(&self, message: MessageRef, limit: u64) -> Result<Vec<u8>, TransportError> {
        let client = self.client();
        let found = client.get_messages(message.chat.chat, &[id(message.id)?]).await.map_err(error)?;
        let found = found.into_iter().flatten().next().ok_or(TransportError::Gone)?;
        let size = match &found.media {
            Some(VgMedia::Document(document)) => document.file_size,
            Some(VgMedia::Photo(photo)) => photo.file_size,
            _ => return Err(TransportError::Gone),
        };
        if u64::try_from(size).unwrap_or(u64::MAX) > limit {
            return Err(TransportError::TooBig(limit));
        }
        let (mut stream, mut data) = (found.download().stream(), Vec::new());
        while let Some(part) = stream.next().await.map_err(error)? {
            data.extend_from_slice(&part);
            if data.len() as u64 > limit {
                return Err(TransportError::TooBig(limit));
            }
        }
        Ok(data)
    }

    async fn download_head(&self, message: MessageRef, bytes: u64) -> Result<Vec<u8>, TransportError> {
        let client = self.client();
        let found = client.get_messages(message.chat.chat, &[id(message.id)?]).await.map_err(error)?;
        let found = found.into_iter().flatten().next().ok_or(TransportError::Gone)?;
        found.download().limit(bytes).await.map_err(error)
    }

    async fn messages(&self, chat: i64, ids: &[i64]) -> Result<Vec<Option<Message>>, TransportError> {
        let ids = ids.iter().map(|i| id(*i)).collect::<Result<Vec<_>, _>>()?;
        let found = self.client().get_messages(chat, &ids).await.map_err(error)?;
        let mut messages = Vec::with_capacity(found.len());
        for m in found {
            messages.push(match m {
                Some(m) => Some(message(&m, false).await),
                None => None,
            });
        }
        Ok(messages)
    }

    async fn is_member(&self, chat: i64, user: i64) -> Result<bool, TransportError> {
        room::member(&self.client(), chat, user).await.map_err(error)
    }

    async fn may_post(&self, chat: i64, user: i64) -> Result<bool, TransportError> {
        let client = self.client();
        let room = Room::of(&client, &PeerRef::Id(chat)).await.map_err(error)?;
        if room.kind == RoomKind::Private {
            return Ok(room.id == user);
        }
        room.rights(&client, PeerRef::Id(user)).await.map(|rights| rights.post).map_err(error)
    }

    async fn chat(&self, chat: i64) -> Result<ChatInfo, TransportError> {
        let found = self.client().get_chat(chat).await.map_err(error)?;
        Ok(ChatInfo {
            title: found.title.or(found.first_name).unwrap_or_default(),
            username: found.username,
            invite_link: found.invite_link,
        })
    }

    async fn typing(&self, to: ChatRef) -> Result<(), TransportError> {
        let client = self.client();
        let mut request = client.send_chat_action(to.chat, ChatAction::Typing);
        if let Some(topic) = to.thread {
            request = request.message_thread_id(id(topic)?);
        }
        request.await.map(drop).map_err(error)
    }

    async fn me(&self) -> Result<Me, TransportError> {
        let me = self.client().get_me().await.map_err(error)?;
        Ok(Me { id: me.id, username: me.username, premium: me.is_premium })
    }

    async fn set_commands(&self, commands: &[BotCommand]) -> Result<(), TransportError> {
        let commands = commands.iter().map(|c| VgCommand::new(c.command.as_str(), c.description.as_str()));
        self.client().set_bot_commands(commands).await.map_err(error)
    }

    async fn resolve_chat(&self, username: &str) -> Result<i64, TransportError> {
        self.client().get_chat(username.trim().trim_start_matches('@')).await.map(|chat| chat.id).map_err(error)
    }
}

#[cfg(test)]
mod tests;
