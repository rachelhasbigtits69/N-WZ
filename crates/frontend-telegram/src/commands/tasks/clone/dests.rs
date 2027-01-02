//! Destination chats of a Telegram clone. `chats`: from `-ud`, else the user's dump chats, else `LEECH_LOG_CHAT`;
//! `direct`: whether a word is a literal chat rather than a dump name.

use rmlx_engine::args::{Args, Value};
use rmlx_engine::core::CoreError;
use rmlx_types::TgTarget;

use crate::commands::tasks::destination;
use crate::dispatch::handler::{Call, Ctx, HandlerError};
use crate::settings::text_setting;
use crate::ui::render::Rendered;

pub(super) async fn chats(ctx: &Ctx, call: &Call, args: &Args) -> Result<Option<Vec<TgTarget>>, HandlerError> {
    let user = ctx.config.user(call.actor.user).await.map_err(CoreError::from)?;
    let mut wanted: Vec<String> = match args.flags.get("-ud") {
        Some(Value::Text(text)) => text.split_whitespace().map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    if wanted.is_empty() {
        wanted = destination::dict(&user, "CLONE_DUMP_CHATS").into_iter().map(|(_, value)| value).collect();
    }
    if wanted.is_empty() {
        wanted = text_setting(&*ctx.config, "LEECH_LOG_CHAT").into_iter().collect();
    }
    if wanted.is_empty() {
        let text = call.tr.get("tg_clone.no_dest", &[]);
        ctx.reply(&call.message, &Rendered::from(text)).await?;
        return Ok(None);
    }
    let mut seats: Vec<TgTarget> = Vec::new();
    for one in &wanted {
        let seat =
            if direct(one) { Some(TgTarget::parse(one)) } else { destination::dump(ctx, call, &user, one).await? };
        let Some(seat) = seat else { return Ok(None) };
        if !seats.contains(&seat) {
            seats.push(seat);
        }
    }
    Ok(Some(seats))
}

fn direct(word: &str) -> bool {
    if word.starts_with('@') {
        return true;
    }
    word.split('|').next().is_some_and(|chat| {
        let digits = chat.trim_start_matches('-');
        !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
    })
}
