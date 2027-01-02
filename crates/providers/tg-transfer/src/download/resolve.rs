//! Turns a link or replied message into the message holding the file. `target`: chat and id of a source; `message`:
//! tries the bot, when the task's owner may read that chat, then the user session the task may borrow; `user`, `read`:
//! helpers; `bot_may_read`: by username the bot reads only groups and channels, never someone's private chat with it.

use rmlx_telegram::pool::Clients;
use rmlx_telegram::room;
use rmlx_types::{Source, TaskError, TgReaders};
use vaegram::Client;
use vaegram::enums::ChatType;
use vaegram::types::{Message, PeerRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reader {
    Bot,
    User,
}

pub(super) fn target(source: &Source) -> Option<(PeerRef, i32)> {
    match source {
        Source::TgMessage { chat, message, .. } => Some((PeerRef::Id(chat.chat), i32::try_from(*message).ok()?)),
        Source::TgPublic { username, message, .. } => {
            Some((PeerRef::Username(username.as_str().into()), i32::try_from(*message).ok()?))
        }
        _ => None,
    }
}

pub(super) fn user(clients: &Clients, readers: TgReaders) -> Option<&Client> {
    clients.user.as_ref().filter(|_| readers.bot_session)
}

pub(super) async fn read(client: &Client, chat: &PeerRef, id: i32) -> Result<Option<Message>, vaegram::Error> {
    Ok(client.get_messages(chat.clone(), &[id]).await?.into_iter().next().flatten())
}

pub(super) async fn message(
    clients: &Clients,
    readers: TgReaders,
    chat: &PeerRef,
    id: i32,
) -> Result<(Message, Reader), TaskError> {
    let mine = room::may_read(&clients.bot, chat, readers.bot).await;
    if !mine && user(clients, readers).is_none() {
        return Err(TaskError::failed("dl_tg.not_member", "the task's owner isn't in the chat"));
    }
    let bot = if mine { read(&clients.bot, chat, id).await } else { Ok(None) };
    let bot = bot.map(|found| found.filter(|m| bot_may_read(chat, m.chat.kind)));
    if let Ok(Some(message)) = bot {
        return Ok((message, Reader::Bot));
    }
    let Some(user) = user(clients, readers) else {
        return Err(match bot {
            Ok(_) => not_found(),
            Err(e) => TaskError::failed("dl_tg.need_session", e.to_string()),
        });
    };
    match read(user, chat, id).await {
        Ok(Some(message)) => Ok((message, Reader::User)),
        Ok(None) => Err(not_found()),
        Err(e) => {
            let error = e.to_string();
            Err(TaskError::with_args("dl_tg.no_access", &[("error", &error)], error.clone()))
        }
    }
}

fn bot_may_read(chat: &PeerRef, kind: ChatType) -> bool {
    !matches!(chat, PeerRef::Username(_)) || !matches!(kind, ChatType::Private | ChatType::Bot)
}

fn not_found() -> TaskError {
    TaskError::failed("dl_tg.not_found", "the message is missing or deleted")
}

#[cfg(test)]
mod tests {
    use rmlx_telegram::pool::{Clients, SPLIT};
    use rmlx_types::{BotReads, TaskError, TgReaders};
    use vaegram::enums::ChatType;
    use vaegram::test::TestBuilder;
    use vaegram::types::PeerRef;

    use super::{bot_may_read, message};

    #[test]
    fn the_bot_never_reads_a_users_private_chat_by_username() {
        let name = PeerRef::Username("someone".into());
        assert!(!bot_may_read(&name, ChatType::Private) && !bot_may_read(&name, ChatType::Bot));
        assert!(bot_may_read(&name, ChatType::Channel) && bot_may_read(&PeerRef::Id(-1_001), ChatType::Supergroup));
    }

    fn key(error: TaskError) -> String {
        match error {
            TaskError::Failed { key, .. } => key,
            TaskError::Cancelled => "cancelled".into(),
        }
    }

    #[tokio::test]
    async fn a_users_link_to_someone_elses_chat_is_never_read_by_the_bot() {
        let (bot, script) = TestBuilder::new().scripted();
        let clients = Clients {
            bot,
            user: None,
            split: SPLIT,
            helper_bots: Vec::new(),
            helper_users: Vec::new(),
            stream_bots: Vec::new(),
        };
        let member = TgReaders { bot: BotReads::Member(77), ..TgReaders::default() };
        for readers in [member, TgReaders::default()] {
            let refused = message(&clients, readers, &PeerRef::Id(88), 7).await.unwrap_err();
            assert_eq!((key(refused).as_str(), script.calls().len()), ("dl_tg.not_member", 0));
        }
        let own = message(&clients, member, &PeerRef::Id(77), 7).await.unwrap_err();
        assert_ne!(key(own), "dl_tg.not_member");
    }

    #[tokio::test]
    async fn the_user_session_reads_a_chat_the_bot_cant_only_with_the_authority() {
        let (bot, _) = TestBuilder::new().scripted();
        let (user, script) = TestBuilder::new().user(55, false).scripted();
        let clients = Clients {
            bot,
            user: Some(user),
            split: SPLIT,
            helper_bots: Vec::new(),
            helper_users: Vec::new(),
            stream_bots: Vec::new(),
        };
        let chat = PeerRef::Id(-5);
        let refused =
            message(&clients, TgReaders { bot: BotReads::Any, ..TgReaders::default() }, &chat, 7).await.unwrap_err();
        assert_eq!((key(refused).as_str(), script.calls().len()), ("dl_tg.need_session", 0));
        let borrowed = TgReaders { bot: BotReads::Any, bot_session: true, own_session: false };
        let tried = message(&clients, borrowed, &chat, 7).await.unwrap_err();
        assert_eq!(key(tried), "dl_tg.no_access");
        assert!(!script.calls().is_empty());
    }
}
