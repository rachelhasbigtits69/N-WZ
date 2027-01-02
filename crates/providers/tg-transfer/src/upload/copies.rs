//! Copies after upload: ghost mode, BotPM, the `-up` chat and the user's dump chats; a failed copy is logged and the
//! rest continue. `finish`: copies each sent file; `bot_pm`: the owner's PM if enabled, or if `SAFE_MODE` hides a
//! group's links; `extras`: distinct extra chats, skipping ones the user can't post in; `own_dumps`: the user's chats,
//! none when the task named its chat with `-ud`. Limit: a user's dumps equal to the bot's count as none.

use rmlx_types::{ChatRef, Destination, OptionValue, Settings, TaskCtx, TgTarget, UploadJob, Uploaded};
use tracing::warn;

use super::send::{Sender, Via, retry};
use super::target::{self, peer};

pub(crate) async fn finish(
    sender: &dyn Sender,
    job: &UploadJob,
    ctx: &TaskCtx,
    bot: &dyn Settings,
    chat: ChatRef,
    posted: &[Via],
    uploaded: &mut Uploaded,
) {
    let Destination::Telegram { chat: named, copy, pm: owner } = &job.dest else { return };
    let group = job.origin.telegram().map(|(chat, _)| chat).filter(|chat| chat.chat < 0);
    let pm = bot_pm(job, ctx, bot);
    let own_pm = matches!(named, Some(TgTarget::Chat(c)) if Some(c.chat) == *owner);
    let dumps = if named.is_none() || own_pm { own_dumps(&*ctx.settings, bot) } else { Vec::new() };
    let extras = extras(sender, copy.as_ref(), dumps, *owner, chat).await;
    for (file, via) in uploaded.files.iter_mut().zip(posted) {
        let (Some(at), Ok(mut id)) = (file.chat, i32::try_from(file.message)) else { continue };
        if group.is_some_and(|g| g.chat == at.chat) && via.user() {
            match retry(|| sender.copy(at.chat, id, at)).await {
                Ok(sent) => {
                    let original = [id];
                    if let Err(error) = retry(|| sender.delete(Via::Bot, at.chat, &original)).await {
                        warn!(%error, "Delete Permission not given. Bot can't delete ghost mode original.");
                    }
                    (id, file.message, file.link) = (sent.id, i64::from(sent.id), sent.link);
                }
                Err(error) => {
                    warn!(%error, "Failed to copy for ghost mode. Make sure bot has message delete permission");
                    continue;
                }
            }
        }
        for to in pm.iter().chain(extras.iter().filter(|e| Some(**e) != pm)) {
            if let Err(error) = retry(|| sender.copy(at.chat, id, *to)).await {
                warn!(%error, to = to.chat, "a copy of an uploaded file failed");
            }
        }
    }
}

pub(crate) fn bot_pm(job: &UploadJob, ctx: &TaskCtx, bot: &dyn Settings) -> Option<ChatRef> {
    let Destination::Telegram { pm: Some(pm), .. } = job.dest else { return None };
    let on = |settings: &dyn Settings, key| matches!(settings.get(key), Some(OptionValue::Bool(true)));
    let group = job.origin.telegram().is_some_and(|(chat, _)| chat.chat < 0);
    let wanted = on(&*ctx.settings, "BOT_PM") || on(bot, "BOT_PM") || group && on(bot, "SAFE_MODE");
    wanted.then_some(ChatRef { chat: pm, thread: None })
}

async fn extras(
    sender: &dyn Sender,
    copy: Option<&TgTarget>,
    dumps: Vec<TgTarget>,
    pm: Option<i64>,
    chat: ChatRef,
) -> Vec<ChatRef> {
    let mut chats = vec![chat];
    let copy = copy.map(|c| if *c == TgTarget::Pm { pm.map_or(TgTarget::Pm, chat_of) } else { c.clone() });
    for (at, target) in copy.into_iter().map(|c| (true, c)).chain(dumps.into_iter().map(|d| (false, d))) {
        if !at && let Err(error) = target::member(sender, &target, pm).await {
            warn!(%error, ?target, "a dump chat of the user's is skipped");
            continue;
        }
        let Some(to) = resolve(sender, &target).await else { continue };
        if !chats.contains(&to) {
            chats.push(to);
        }
    }
    chats.split_off(1)
}

fn chat_of(id: i64) -> TgTarget {
    TgTarget::Chat(ChatRef { chat: id, thread: None })
}

async fn resolve(sender: &dyn Sender, target: &TgTarget) -> Option<ChatRef> {
    let (peer, thread) = peer(target)?;
    if let TgTarget::Chat(chat) = target {
        return Some(*chat);
    }
    match sender.room(Via::Bot, &peer).await {
        Ok(room) => Some(ChatRef { chat: room.id, thread }),
        Err(error) => {
            warn!(%error, ?target, "a copy's chat can't be found");
            None
        }
    }
}

fn own_dumps(settings: &dyn Settings, bot: &dyn Settings) -> Vec<TgTarget> {
    if settings.get("LEECH_DUMP_CHATS") == bot.get("LEECH_DUMP_CHATS") { Vec::new() } else { target::dumps(settings) }
}

#[cfg(test)]
mod tests;
