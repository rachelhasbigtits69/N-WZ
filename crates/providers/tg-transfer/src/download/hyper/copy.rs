//! HyperDL's copy of the message in the dump chat, which helpers read instead of the source. `into_dump`: the bot
//! copies it silently; `as_seen_by`: the copy as each helper reads it.

use futures_util::future::join_all;
use tracing::warn;
use vaegram::Client;
use vaegram::types::{Message, PeerRef};

use crate::download::resolve;

pub(super) async fn into_dump(bot: &Client, message: &Message, dump: i64) -> Result<i32, vaegram::Error> {
    if message.chat.id == dump {
        return Ok(message.id);
    }
    Ok(bot.copy_message(dump, message.chat.id, message.id).disable_notification().await?.id)
}

pub(super) async fn as_seen_by(helpers: &[Client], dump: i64, id: i32) -> Vec<Option<Message>> {
    let chat = PeerRef::Id(dump);
    join_all(helpers.iter().map(|helper| async {
        match resolve::read(helper, &chat, id).await {
            Ok(Some(message)) if message.media.is_some() => Some(message),
            Ok(_) => {
                warn!(dump, id, "a HyperDL helper finds no file in the dump chat's copy");
                None
            }
            Err(error) => {
                warn!(dump, %error, "a HyperDL helper can't read the dump chat");
                None
            }
        }
    }))
    .await
}
