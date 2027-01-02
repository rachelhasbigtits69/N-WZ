//! A group or channel as one client sees it; the single place deciding who may post or read there. `Room::of`: fetch
//! the chat; `rights`: what a member may do; `posts`: send permission; `member`: whether someone is in a chat;
//! `may_read`: whether the bot reads a chat for a task, refusing when Telegram won't tell. Tasks send and read only
//! where their owner could.

use rmlx_types::BotReads;
use vaegram::enums::{ChatMemberStatus, ChatType};
use vaegram::types::PeerRef;
use vaegram::{Client, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    pub id: i64,
    pub kind: RoomKind,
    pub open: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomKind {
    Private,
    Group,
    Channel,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rights {
    pub post: bool,
    pub manage: bool,
}

impl Room {
    pub async fn of(client: &Client, chat: &PeerRef) -> Result<Self, Error> {
        let chat = client.get_chat(chat.clone()).await?;
        let kind = match chat.kind {
            ChatType::Private | ChatType::Bot => RoomKind::Private,
            ChatType::Channel => RoomKind::Channel,
            _ => RoomKind::Group,
        };
        let open = chat.permissions.as_ref().is_none_or(|p| p.can_send_messages);
        Ok(Self { id: chat.id, kind, open })
    }

    pub async fn rights(self, client: &Client, who: PeerRef) -> Result<Rights, Error> {
        let member = client.get_chat_member(self.id, who).await?;
        let admin = member.privileges.as_ref();
        let may_send = member.permissions.as_ref().map(|p| p.can_send_messages);
        let post = posts(member.status, member.is_member, self, admin.is_some_and(|a| a.can_post_messages), may_send);
        let owner = member.status == ChatMemberStatus::Owner;
        let manage = owner || admin.is_some_and(|a| a.can_manage_chat && a.can_delete_messages);
        Ok(Rights { post, manage })
    }
}

pub async fn member(client: &Client, chat: i64, who: i64) -> Result<bool, Error> {
    match client.get_chat_member(chat, who).await {
        Ok(m) => Ok(belongs(m.status, m.is_member)),
        Err(e) if e.is("USER_NOT_PARTICIPANT") => Ok(false),
        Err(e) => Err(e),
    }
}

pub async fn may_read(client: &Client, chat: &PeerRef, bot: BotReads) -> bool {
    match (chat, bot) {
        (_, BotReads::Any) | (PeerRef::Username(_), _) => true,
        (PeerRef::Id(chat), BotReads::Member(who)) => {
            *chat == who || (*chat < 0 && member(client, *chat, who).await.unwrap_or(false))
        }
        _ => false,
    }
}

fn belongs(status: ChatMemberStatus, member: bool) -> bool {
    match status {
        ChatMemberStatus::Left | ChatMemberStatus::Banned => false,
        ChatMemberStatus::Restricted => member,
        _ => true,
    }
}

fn posts(status: ChatMemberStatus, member: bool, room: Room, admin_posts: bool, may_send: Option<bool>) -> bool {
    let channel = room.kind == RoomKind::Channel;
    match status {
        ChatMemberStatus::Owner => true,
        ChatMemberStatus::Administrator => !channel || admin_posts,
        ChatMemberStatus::Member => !channel && room.open,
        ChatMemberStatus::Restricted => member && !channel && room.open && may_send == Some(true),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use vaegram::enums::ChatMemberStatus::{Administrator, Banned, Left, Member, Owner, Restricted};

    use rmlx_types::BotReads;
    use vaegram::test::TestBuilder;
    use vaegram::types::PeerRef;

    use super::{Room, RoomKind, belongs, may_read, posts};

    #[tokio::test]
    async fn the_bot_reads_for_a_user_only_their_own_chats() {
        let (bot, script) = TestBuilder::new().scripted();
        let reads = async |chat: PeerRef, as_| may_read(&bot, &chat, as_).await;
        assert!(reads(PeerRef::Id(77), BotReads::Member(77)).await, "their own chat with the bot");
        assert!(reads(PeerRef::Username("chan".into()), BotReads::Public).await);
        assert!(reads(PeerRef::Id(-5), BotReads::Any).await);
        assert!(!reads(PeerRef::Id(88), BotReads::Member(77)).await, "another user's");
        assert!(!reads(PeerRef::Id(-5), BotReads::Public).await);
        assert_eq!(script.calls().len(), 0);
        assert!(!reads(PeerRef::Id(-5), BotReads::Member(77)).await, "Telegram gave no answer");
        assert!(belongs(Member, true) && belongs(Restricted, true));
        assert!(!belongs(Restricted, false) && !belongs(Left, false) && !belongs(Banned, false));
    }

    #[test]
    fn only_members_who_may_send_post() {
        let room = |kind, open| Room { id: -5, kind, open };
        let (group, locked, channel) =
            (room(RoomKind::Group, true), room(RoomKind::Group, false), room(RoomKind::Channel, true));
        let cases = [
            (Owner, true, channel, false, None, true),
            (Administrator, true, channel, false, None, false),
            (Administrator, true, channel, true, None, true),
            (Administrator, true, locked, false, None, true),
            (Member, true, group, false, None, true),
            (Member, true, locked, false, None, false),
            (Member, true, channel, false, None, false),
            (Restricted, true, group, false, Some(false), false),
            (Restricted, true, group, false, Some(true), true),
            (Restricted, false, group, false, Some(true), false),
            (Left, false, group, false, None, false),
            (Banned, false, group, false, None, false),
        ];
        for (status, member, room, admin_posts, may_send, want) in cases {
            assert_eq!(posts(status, member, room, admin_posts, may_send), want, "{status:?} {room:?}");
        }
    }
}
