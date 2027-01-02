//! Which client reads the source chat: the bot, then the bot-wide user session and the owner's own, each only when the
//! task's authority allows it. `allowed`: which may read; `pick`: the first that finds the message.

use rmlx_types::{TaskError, TgReaders};
use vaegram::types::PeerRef;

use super::courier::Courier;
use super::message::Msg;

pub(crate) struct Seat<'a> {
    pub courier: &'a dyn Courier,
    pub allowed: bool,
}

pub(crate) fn allowed(readers: TgReaders, bot: bool) -> [bool; 3] {
    [bot, readers.bot_session, readers.own_session]
}

pub(crate) async fn pick<'a>(seats: &[Seat<'a>], chat: &PeerRef, id: i32) -> Result<(&'a dyn Courier, Msg), TaskError> {
    let mut error = String::from("You don't have access to this chat!");
    for seat in seats.iter().filter(|seat| seat.allowed) {
        match seat.courier.messages(chat, &[id]).await {
            Ok(found) => {
                if let Some(message) = found.into_iter().next().flatten() {
                    return Ok((seat.courier, message));
                }
            }
            Err(e) => error = e.to_string(),
        }
    }
    Err(TaskError::with_args("tg_clone.no_access", &[("error", error.as_str())], error.clone()))
}
