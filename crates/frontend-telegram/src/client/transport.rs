//! The frontend's one seam over Telegram: updates arrive as `Incoming`, and output goes through `Transport`, which
//! takes only `Rendered` values. `Message`, `Callback`: what an update carries; `Transport`: send, edit, delete, copy,
//! download, chat lookups and command menu; `FakeTransport`: records calls and plays back scripted chats, files and
//! failures.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::ChatRef;
use thiserror::Error;

use crate::ui::render::{Media, Rendered};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MessageRef {
    pub chat: ChatRef,
    pub id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    Message(Message),
    Callback(Callback),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub username: Option<String>,
    pub dc_id: Option<i32>,
    pub language_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub at: MessageRef,
    pub private: bool,
    pub sender: Option<User>,
    pub text: String,
    pub caption: Option<String>,
    pub document: Option<Document>,
    pub photo: Option<PhotoFile>,
    pub media: bool,
    pub file: Option<Document>,
    pub reply: Option<Box<Self>>,
    pub forwarded: bool,
    pub edited: bool,
}

impl Message {
    #[must_use]
    pub fn new(at: MessageRef, text: impl Into<String>) -> Self {
        Self {
            at,
            private: at.chat.chat > 0,
            sender: None,
            text: text.into(),
            caption: None,
            document: None,
            photo: None,
            media: false,
            file: None,
            reply: None,
            forwarded: false,
            edited: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub name: Option<String>,
    pub mime: Option<String>,
    pub size: u64,
    pub duration: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoFile {
    pub id: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotCommand {
    pub command: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Callback {
    pub id: i64,
    pub from: User,
    pub message: MessageRef,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Me {
    pub id: i64,
    pub username: Option<String>,
    pub premium: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChatInfo {
    pub title: String,
    pub username: Option<String>,
    pub invite_link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TransportError {
    #[error("flood wait of {0:?}")]
    Flood(Duration),
    #[error("the user blocked the bot")]
    Blocked,
    #[error("the user's account is deleted")]
    Deactivated,
    #[error("the chat or message can't be reached")]
    Gone,
    #[error("the file is over the {0}-byte limit")]
    TooBig(u64),
    #[error("Telegram refused the photo")]
    BadPhoto,
    #[error("Telegram refused the buttons")]
    BadButtons,
    #[error("{0}")]
    Failed(String),
}

#[async_trait]
pub trait Transport: Send + Sync + fmt::Debug {
    async fn send(&self, to: ChatRef, reply_to: Option<i64>, message: &Rendered) -> Result<MessageRef, TransportError>;

    async fn send_quiet(&self, to: ChatRef, message: &Rendered) -> Result<MessageRef, TransportError> {
        self.send(to, None, message).await
    }

    async fn edit(&self, message: MessageRef, rendered: &Rendered) -> Result<(), TransportError>;

    async fn edit_photo(&self, message: MessageRef, rendered: &Rendered) -> Result<(), TransportError>;

    async fn delete(&self, message: MessageRef) -> Result<(), TransportError>;

    async fn answer(&self, callback: i64, answer: &Rendered, alert: bool) -> Result<(), TransportError>;

    async fn copy(
        &self,
        from: MessageRef,
        to: ChatRef,
        forward: bool,
        silent: bool,
    ) -> Result<MessageRef, TransportError>;

    async fn copy_onto(&self, from: MessageRef, onto: MessageRef) -> Result<(), TransportError>;

    async fn download(&self, message: MessageRef, limit: u64) -> Result<Vec<u8>, TransportError>;

    async fn download_head(&self, message: MessageRef, bytes: u64) -> Result<Vec<u8>, TransportError>;

    async fn messages(&self, chat: i64, ids: &[i64]) -> Result<Vec<Option<Message>>, TransportError>;

    async fn is_member(&self, chat: i64, user: i64) -> Result<bool, TransportError>;

    async fn may_post(&self, chat: i64, user: i64) -> Result<bool, TransportError>;

    async fn chat(&self, chat: i64) -> Result<ChatInfo, TransportError>;

    async fn typing(&self, to: ChatRef) -> Result<(), TransportError>;

    async fn me(&self) -> Result<Me, TransportError>;

    async fn set_commands(&self, commands: &[BotCommand]) -> Result<(), TransportError>;

    async fn resolve_chat(&self, username: &str) -> Result<i64, TransportError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    Send { at: MessageRef, reply_to: Option<i64>, rendered: Rendered },
    Edit { message: MessageRef, rendered: Rendered },
    EditPhoto { message: MessageRef, rendered: Rendered },
    Commands(Vec<BotCommand>),
    Delete(MessageRef),
    Answer { callback: i64, rendered: Rendered, alert: bool },
    Copy { from: MessageRef, at: MessageRef, forward: bool, silent: bool },
    CopyOnto { from: MessageRef, onto: MessageRef },
    Typing(ChatRef),
}

#[derive(Debug)]
pub struct FakeTransport {
    state: Mutex<Fake>,
}

#[derive(Debug, Default)]
struct Fake {
    sent: Vec<Sent>,
    next_id: i64,
    me: Me,
    members: HashSet<(i64, i64)>,
    chats: HashMap<i64, ChatInfo>,
    messages: HashMap<(i64, i64), Message>,
    files: HashMap<(i64, i64), Vec<u8>>,
    failing: HashMap<i64, TransportError>,
    failing_next: HashMap<i64, TransportError>,
    refuse_photos: bool,
}

impl FakeTransport {
    #[must_use]
    pub fn new(me: Me) -> Self {
        Self { state: Mutex::new(Fake { me, next_id: 1000, ..Fake::default() }) }
    }

    fn state(&self) -> MutexGuard<'_, Fake> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn take(&self) -> Vec<Sent> {
        std::mem::take(&mut self.state().sent)
    }

    pub fn add_member(&self, chat: i64, user: i64) {
        self.state().members.insert((chat, user));
    }

    pub fn add_chat(&self, chat: i64, info: ChatInfo) {
        self.state().chats.insert(chat, info);
    }

    pub fn add_message(&self, message: Message) {
        self.state().messages.insert((message.at.chat.chat, message.at.id), message);
    }

    pub fn add_file(&self, message: MessageRef, data: Vec<u8>) {
        self.state().files.insert((message.chat.chat, message.id), data);
    }

    pub fn fail(&self, chat: i64, error: TransportError) {
        self.state().failing.insert(chat, error);
    }

    pub fn fail_next(&self, chat: i64, error: TransportError) {
        self.state().failing_next.insert(chat, error);
    }

    pub fn refuse_photos(&self) {
        self.state().refuse_photos = true;
    }

    fn check(&self, chat: i64) -> Result<MutexGuard<'_, Fake>, TransportError> {
        let mut state = self.state();
        state.failing_next.remove(&chat).map_or(Ok(()), Err)?;
        state.failing.get(&chat).map_or(Ok(()), |e| Err(e.clone()))?;
        Ok(state)
    }
}

impl Fake {
    fn post(&mut self, to: ChatRef, reply_to: Option<i64>, text: String) -> MessageRef {
        self.next_id += 1;
        let at = MessageRef { chat: to, id: self.next_id };
        let me = User { id: self.me.id, name: String::new(), username: self.me.username.clone(), ..User::default() };
        let reply = reply_to.and_then(|id| self.messages.get(&(to.chat, id))).cloned().map(Box::new);
        let message = Message { sender: Some(me), reply, ..Message::new(at, text) };
        self.messages.insert((to.chat, at.id), message);
        at
    }
}

#[async_trait]
impl Transport for FakeTransport {
    async fn send(&self, to: ChatRef, reply_to: Option<i64>, message: &Rendered) -> Result<MessageRef, TransportError> {
        let mut state = self.check(to.chat)?;
        if state.refuse_photos && matches!(message.media(), Some(Media::Photo(_))) {
            return Err(TransportError::BadPhoto);
        }
        let at = state.post(to, reply_to, message.text());
        state.sent.push(Sent::Send { at, reply_to, rendered: message.clone() });
        Ok(at)
    }

    async fn edit(&self, message: MessageRef, rendered: &Rendered) -> Result<(), TransportError> {
        let mut state = self.check(message.chat.chat)?;
        if let Some(stored) = state.messages.get_mut(&(message.chat.chat, message.id)) {
            stored.text = rendered.text();
        }
        state.sent.push(Sent::Edit { message, rendered: rendered.clone() });
        Ok(())
    }

    async fn edit_photo(&self, message: MessageRef, rendered: &Rendered) -> Result<(), TransportError> {
        let mut state = self.check(message.chat.chat)?;
        if state.refuse_photos {
            return Err(TransportError::BadPhoto);
        }
        if let Some(stored) = state.messages.get_mut(&(message.chat.chat, message.id)) {
            stored.text = rendered.text();
        }
        state.sent.push(Sent::EditPhoto { message, rendered: rendered.clone() });
        Ok(())
    }

    async fn delete(&self, message: MessageRef) -> Result<(), TransportError> {
        let mut state = self.check(message.chat.chat)?;
        state.messages.remove(&(message.chat.chat, message.id));
        state.sent.push(Sent::Delete(message));
        Ok(())
    }

    async fn answer(&self, callback: i64, answer: &Rendered, alert: bool) -> Result<(), TransportError> {
        self.state().sent.push(Sent::Answer { callback, rendered: answer.clone(), alert });
        Ok(())
    }

    async fn copy(
        &self,
        from: MessageRef,
        to: ChatRef,
        forward: bool,
        silent: bool,
    ) -> Result<MessageRef, TransportError> {
        let mut state = self.check(to.chat)?;
        let text = state.messages.get(&(from.chat.chat, from.id)).ok_or(TransportError::Gone)?.text.clone();
        let at = state.post(to, None, text);
        state.sent.push(Sent::Copy { from, at, forward, silent });
        Ok(at)
    }

    async fn copy_onto(&self, from: MessageRef, onto: MessageRef) -> Result<(), TransportError> {
        let mut state = self.check(onto.chat.chat)?;
        let text = state.messages.get(&(from.chat.chat, from.id)).ok_or(TransportError::Gone)?.text.clone();
        state.messages.get_mut(&(onto.chat.chat, onto.id)).ok_or(TransportError::Gone)?.text = text;
        state.sent.push(Sent::CopyOnto { from, onto });
        Ok(())
    }

    async fn download(&self, message: MessageRef, limit: u64) -> Result<Vec<u8>, TransportError> {
        let state = self.check(message.chat.chat)?;
        let data = state.files.get(&(message.chat.chat, message.id)).ok_or(TransportError::Gone)?;
        if data.len() as u64 > limit {
            return Err(TransportError::TooBig(limit));
        }
        Ok(data.clone())
    }

    async fn download_head(&self, message: MessageRef, bytes: u64) -> Result<Vec<u8>, TransportError> {
        let state = self.check(message.chat.chat)?;
        let data = state.files.get(&(message.chat.chat, message.id)).ok_or(TransportError::Gone)?;
        Ok(data[..data.len().min(usize::try_from(bytes).unwrap_or(usize::MAX))].to_vec())
    }

    async fn messages(&self, chat: i64, ids: &[i64]) -> Result<Vec<Option<Message>>, TransportError> {
        let state = self.check(chat)?;
        Ok(ids.iter().map(|id| state.messages.get(&(chat, *id)).cloned()).collect())
    }

    async fn is_member(&self, chat: i64, user: i64) -> Result<bool, TransportError> {
        Ok(self.check(chat)?.members.contains(&(chat, user)))
    }

    async fn may_post(&self, chat: i64, user: i64) -> Result<bool, TransportError> {
        self.is_member(chat, user).await
    }

    async fn chat(&self, chat: i64) -> Result<ChatInfo, TransportError> {
        self.check(chat)?.chats.get(&chat).cloned().ok_or(TransportError::Gone)
    }

    async fn typing(&self, to: ChatRef) -> Result<(), TransportError> {
        self.check(to.chat)?.sent.push(Sent::Typing(to));
        Ok(())
    }

    async fn me(&self) -> Result<Me, TransportError> {
        Ok(self.state().me.clone())
    }

    async fn set_commands(&self, commands: &[BotCommand]) -> Result<(), TransportError> {
        self.state().sent.push(Sent::Commands(commands.to_vec()));
        Ok(())
    }

    async fn resolve_chat(&self, username: &str) -> Result<i64, TransportError> {
        let name = username.trim().trim_start_matches('@');
        let state = self.state();
        let found =
            state.chats.iter().find(|(_, c)| c.username.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(name)));
        found.map(|(id, _)| *id).ok_or(TransportError::Gone)
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::ChatRef;

    use super::{FakeTransport, Me, Message, MessageRef, Sent, Transport, TransportError};
    use crate::ui::render::Rendered;

    const TOPIC: ChatRef = ChatRef { chat: -100, thread: Some(7) };

    async fn handler(transport: &dyn Transport, origin: &Message) -> Result<(), TransportError> {
        let sent = transport.send(origin.at.chat, Some(origin.at.id), &Rendered::new().bold("1")).await?;
        transport.edit(sent, &Rendered::from("2")).await
    }

    #[tokio::test]
    async fn output_reaches_the_fake_only_through_rendered_values() {
        let fake = FakeTransport::new(Me { id: 42, username: Some("bot".into()), premium: false });
        let origin = Message::new(MessageRef { chat: TOPIC, id: 5 }, "/ping");
        assert_eq!(origin.sender, None);
        fake.add_message(origin.clone());
        handler(&fake, &origin).await.unwrap();
        let at = MessageRef { chat: TOPIC, id: 1001 };
        assert_eq!(
            fake.take(),
            [
                Sent::Send { at, reply_to: Some(5), rendered: Rendered::new().bold("1") },
                Sent::Edit { message: at, rendered: Rendered::from("2") },
            ]
        );
        let [Some(sent), None] = &fake.messages(-100, &[1001, 1002]).await.unwrap()[..] else { panic!() };
        assert_eq!((sent.text.as_str(), sent.sender.as_ref().map(|u| u.id)), ("2", Some(42)));
        assert_eq!(sent.reply.as_deref(), Some(&origin));
        assert!(fake.take().is_empty());
    }

    #[tokio::test]
    async fn scripted_members_files_and_failures_play_back() {
        let fake = FakeTransport::new(Me::default());
        fake.add_member(-200, 9);
        assert_eq!((fake.is_member(-200, 9).await, fake.is_member(-200, 8).await), (Ok(true), Ok(false)));
        let doc = MessageRef { chat: TOPIC, id: 3 };
        fake.add_file(doc, vec![0; 10]);
        assert_eq!(fake.download(doc, 10).await.map(|d| d.len()), Ok(10));
        assert_eq!(fake.download(doc, 9).await, Err(TransportError::TooBig(9)));
        fake.fail(77, TransportError::Blocked);
        let pm = ChatRef { chat: 77, thread: None };
        assert_eq!(fake.send(pm, None, &Rendered::from("x")).await, Err(TransportError::Blocked));
        assert_eq!(fake.typing(pm).await, Err(TransportError::Blocked));
        assert!(fake.take().is_empty());
    }
}
