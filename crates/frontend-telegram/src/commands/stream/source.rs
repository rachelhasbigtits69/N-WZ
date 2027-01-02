//! Where `/stream` files come from. Security rule: a named chat is read only for Sudo or Owner, the caller's PM,
//! `USER_SESSION_CHATS`, a chat the caller belongs to, or a public username. `Item`: one message's media; `named`:
//! reads a link's messages after the check; `allowed`, `may_read`, `listed`: the rule; `resolve`: link or reply to
//! messages.

use rmlx_types::{OptionValue, Role, Settings};

use super::args::{Args, LinkChat, TgLink};
use crate::client::transport::{Message, MessageRef};
use crate::dispatch::handler::{Call, Ctx};
use crate::ui::render::untold;

const MAX_BATCH: i64 = 50;

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub at: MessageRef,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub duration: u64,
}

impl Item {
    #[must_use]
    fn of(message: &Message) -> Option<Self> {
        if let Some(file) = &message.file {
            return Some(Self {
                at: message.at,
                name: file.name.clone().unwrap_or_default(),
                mime: file.mime.clone().unwrap_or_default(),
                size: file.size,
                duration: u64::from(file.duration),
            });
        }
        message.photo.as_ref().map(|photo| Self {
            at: message.at,
            name: String::new(),
            mime: String::new(),
            size: photo.size,
            duration: 0,
        })
    }

    #[must_use]
    pub fn playable(&self) -> bool {
        self.mime.starts_with("video/") || self.mime.starts_with("audio/")
    }
}

#[derive(Debug, PartialEq)]
pub enum Refused {
    BadLink,
    Private,
    NoAccess(String),
}

#[derive(Debug, PartialEq)]
pub struct Found {
    pub items: Vec<Item>,
    pub asked: usize,
}

pub async fn named(ctx: &Ctx, call: &Call, link: &TgLink) -> Result<Vec<Message>, Refused> {
    let chat = allowed(ctx, call, link).await?;
    let found = ctx.transport.messages(chat, &link.ids(MAX_BATCH)).await;
    let found = found.map_err(|e| Refused::NoAccess(untold(&call.tr, &e)))?;
    let mut messages: Vec<Message> = found.into_iter().flatten().collect();
    if messages.is_empty() {
        return Err(Refused::NoAccess(call.tr.get("tg_stream.no_access", &[])));
    }
    messages.sort_by_key(|message| message.at.id);
    Ok(messages)
}

async fn allowed(ctx: &Ctx, call: &Call, link: &TgLink) -> Result<i64, Refused> {
    let username = match &link.chat {
        LinkChat::Username(name) => Some(name.as_str()),
        LinkChat::Id(_) => None,
    };
    let chat = match &link.chat {
        LinkChat::Id(id) => *id,
        LinkChat::Username(name) => {
            ctx.transport.resolve_chat(name).await.map_err(|e| Refused::NoAccess(untold(&call.tr, &e)))?
        }
    };
    if !may_read(ctx, call, chat, username).await {
        return Err(Refused::Private);
    }
    Ok(chat)
}

async fn may_read(ctx: &Ctx, call: &Call, chat: i64, username: Option<&str>) -> bool {
    if call.role.is_some_and(|role| role >= Role::Sudo) {
        return true;
    }
    if listed(ctx, chat, username) {
        return true;
    }
    if username.is_some() && chat < 0 {
        return true;
    }
    let Some(caller) = call.message.sender.as_ref().map(|sender| sender.id) else { return false };
    chat == caller || ctx.transport.is_member(chat, caller).await.unwrap_or(false)
}

fn listed(ctx: &Ctx, chat: i64, username: Option<&str>) -> bool {
    let Some(OptionValue::List(chats)) = ctx.config.get("USER_SESSION_CHATS") else { return false };
    chats
        .iter()
        .filter_map(|entry| match entry {
            OptionValue::Str(name) => Some(name.trim().trim_start_matches('@').to_lowercase()),
            _ => None,
        })
        .any(|name| name == chat.to_string() || username.is_some_and(|u| name == u.to_lowercase()))
}

pub async fn resolve(ctx: &Ctx, call: &Call, args: &Args) -> Result<Found, Refused> {
    if let Some(text) = args.link.as_deref() {
        let Some(link) = TgLink::parse(text) else { return Err(Refused::BadLink) };
        let items = named(ctx, call, &link).await?.iter().filter_map(Item::of).collect();
        let asked = usize::try_from(link.count()).unwrap_or(0);
        return Ok(Found { items, asked });
    }
    let items = call.message.reply.as_deref().and_then(Item::of).into_iter().collect();
    Ok(Found { items, asked: 1 })
}

#[cfg(test)]
mod tests {
    use rmlx_types::{ChatRef, Role};

    use super::{Found, Refused};
    use crate::client::transport::{ChatInfo, Document, Message, MessageRef};
    use crate::commands::stream::args::Args;
    use crate::testing::{Harness, OWNER, call};

    const USER: i64 = 901;
    const CHAT: i64 = -100_1234;

    fn media(chat: i64, id: i64) -> Message {
        let file =
            Document { name: Some("x.mkv".into()), mime: Some("video/x-matroska".into()), size: 10, duration: 60 };
        Message { file: Some(file), ..Message::new(MessageRef { chat: ChatRef { chat, thread: None }, id }, "") }
    }

    async fn resolve(h: &Harness, from: i64, link: &str) -> Result<Found, Refused> {
        let mut call = call(h, from, "stream", link).await;
        if from == OWNER {
            call.role = Some(Role::Owner);
        }
        let args = Args::parse(&[link]);
        super::resolve(&h.ctx, &call, &args).await
    }

    #[tokio::test]
    async fn a_named_message_is_read_only_from_a_chat_the_caller_may_see() {
        let h = Harness::new("").await;
        h.fake.add_message(media(CHAT, 5));
        let link = "https://t.me/c/1234/5";

        assert_eq!(resolve(&h, USER, link).await, Err(Refused::Private));

        h.fake.add_member(CHAT, USER);
        let found = resolve(&h, USER, link).await.unwrap();
        assert_eq!((found.items.len(), found.asked), (1, 1));
        assert_eq!(found.items[0].at, MessageRef { chat: ChatRef { chat: CHAT, thread: None }, id: 5 });
        assert_eq!(found.items[0].name, "x.mkv");
        assert!(found.items[0].playable());

        h.fake.add_message(media(USER, 9));
        let found = resolve(&h, USER, "https://t.me/901/9").await.unwrap();
        assert_eq!(found.items[0].at.chat.chat, USER);

        let found = resolve(&h, OWNER, link).await.unwrap();
        assert_eq!(found.items[0].at.id, 5);

        h.fake.add_chat(555, ChatInfo { username: Some("someuser".into()), ..ChatInfo::default() });
        assert_eq!(resolve(&h, USER, "https://t.me/someuser/5").await, Err(Refused::Private));
    }
}
