//! The `Courier` seam over one VaeGram client: every Telegram call the cloner makes, so a fake can stand in.
//! `messages`, `group`: fetch; `copy`, `copy_group`, `forward`: silent sends; `room`, `may_post`, `may_read`: who may
//! post and read where; `Telegram`: the real implementation, which by username reads only groups and channels, never a
//! user's private chat.

#[cfg(test)]
pub(crate) mod testing;

use async_trait::async_trait;
use rmlx_telegram::room::{self, Room};
use rmlx_types::{BotReads, ChatRef};
use vaegram::enums::ChatType;
use vaegram::types::{Message, PeerRef};
use vaegram::{Client, Error};

use super::message::Msg;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sent {
    pub chat: i64,
    pub id: i32,
    pub link: Option<String>,
}

#[async_trait]
pub(crate) trait Courier: Send + Sync {
    async fn messages(&self, chat: &PeerRef, ids: &[i32]) -> Result<Vec<Option<Msg>>, Error>;
    async fn group(&self, chat: &PeerRef, id: i32) -> Result<Vec<Msg>, Error>;
    async fn copy(&self, to: ChatRef, from: i64, id: i32) -> Result<Sent, Error>;
    async fn copy_group(&self, to: ChatRef, from: i64, first: i32) -> Result<Sent, Error>;
    async fn forward(&self, to: ChatRef, from: i64, ids: &[i32]) -> Result<Vec<Sent>, Error>;
    async fn room(&self, chat: &PeerRef) -> Result<Room, Error>;
    async fn may_post(&self, room: Room, who: i64) -> Result<bool, Error>;
    async fn may_read(&self, chat: &PeerRef, bot: BotReads) -> bool;
}

macro_rules! route {
    ($send:expr, $to:expr) => {{
        let send = $send.disable_notification();
        match $to.thread.and_then(|t| i32::try_from(t).ok()) {
            Some(thread) => send.message_thread_id(thread),
            None => send,
        }
    }};
}

fn sent(m: &Message) -> Sent {
    Sent { chat: m.chat.id, id: m.id, link: m.link() }
}

#[derive(Debug, Clone)]
pub(crate) struct Telegram(pub(crate) Client);

#[async_trait]
impl Courier for Telegram {
    async fn messages(&self, chat: &PeerRef, ids: &[i32]) -> Result<Vec<Option<Msg>>, Error> {
        let by_name = matches!(chat, PeerRef::Username(_));
        let found = self.0.get_messages(chat.clone(), ids).await?;
        let public = |m: &&Message| !by_name || !matches!(m.chat.kind, ChatType::Private | ChatType::Bot);
        Ok(found.iter().map(|m| m.as_ref().filter(public).map(Msg::of)).collect())
    }

    async fn group(&self, chat: &PeerRef, id: i32) -> Result<Vec<Msg>, Error> {
        Ok(self.0.get_media_group(chat.clone(), id).await?.iter().map(Msg::of).collect())
    }

    async fn copy(&self, to: ChatRef, from: i64, id: i32) -> Result<Sent, Error> {
        Ok(sent(&route!(self.0.copy_message(to.chat, from, id), to).await?))
    }

    async fn copy_group(&self, to: ChatRef, from: i64, first: i32) -> Result<Sent, Error> {
        let group = route!(self.0.copy_media_group(to.chat, from, first), to).await?;
        group.first().map(sent).ok_or_else(|| Error::Unexpected("the copy sent no message"))
    }

    async fn forward(&self, to: ChatRef, from: i64, ids: &[i32]) -> Result<Vec<Sent>, Error> {
        let forward = self.0.forward_messages(to.chat, from, ids);
        let moved = match to.thread.and_then(|t| i32::try_from(t).ok()) {
            Some(thread) => forward.message_thread_id(thread).await,
            None => forward.await,
        }?;
        Ok(moved.iter().map(sent).collect())
    }

    async fn room(&self, chat: &PeerRef) -> Result<Room, Error> {
        Room::of(&self.0, chat).await
    }

    async fn may_post(&self, room: Room, who: i64) -> Result<bool, Error> {
        Ok(room.rights(&self.0, PeerRef::Id(who)).await?.post)
    }

    async fn may_read(&self, chat: &PeerRef, bot: BotReads) -> bool {
        room::may_read(&self.0, chat, bot).await
    }
}
