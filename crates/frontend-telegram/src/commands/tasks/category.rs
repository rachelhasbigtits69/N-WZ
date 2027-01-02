//! `/category` and `/ctsel`: changes a task's upload category. `category`: the command; `args`: reads link, `-id` and
//! `-index`; `drive_id`: extracts an id from a Drive link; `scat_press`: answers a stale button.

use std::sync::Arc;

use rmlx_engine::core::CoreError;
use rmlx_types::{OptionValue, Settings, TaskId};

use super::cancel::task_of;
use super::destination::picker::{self, Kind};
use super::select::{not_found, say};
use crate::dispatch::handler::{Call, Ctx, Handled, Press};
use crate::settings::suffix;
use crate::ui::render::Rendered;

pub fn category(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let (actor, at) = (call.actor, call.message.at);
        let (gid, mut drive, mut index) = args(&call.args);
        let id = if let Some(reply) = &call.message.reply {
            match task_of(&ctx, actor, at.chat, reply).await? {
                Some(task) => task.id,
                None => return say(&ctx, &call, Rendered::from(call.tr.get("tg_status.cancel.not_active", &[]))).await,
            }
        } else if let Some(gid) = gid {
            match gid.parse() {
                Ok(id) => TaskId(id),
                Err(_) => return not_found(&ctx, &call, gid).await,
            }
        } else {
            let suffix = suffix(&ctx);
            let t = |key: &str| call.tr.get(&format!("tg_select.category_{key}"), &[("suffix", &suffix)]);
            let usage = Rendered::title(t("title")).note(t("how")).example(t("example"));
            return say(&ctx, &call, usage).await;
        };
        match ctx.core.category(&actor, Some(at.chat), id).await {
            Err(CoreError::NoTask) => return not_found(&ctx, &call, gid.unwrap_or_default()).await,
            checked => checked?,
        }
        if drive.is_none() && index.is_none() {
            let user = ctx.config.user(actor.user).await.map_err(CoreError::from)?;
            let text = |key| match user.get(key) {
                Some(OptionValue::Str(value)) => value.trim().to_owned(),
                _ => String::new(),
            };
            let (root, link) = (text("GDRIVE_ID"), text("INDEX_URL"));
            let others = ctx.core.categories(actor.user).await?.into_iter();
            let others = others.filter(|c| c.drive_id != root || c.index != link);
            let others: Vec<_> = others.map(|c| (c.name, c.drive_id, c.index)).collect();
            let mut all = vec![(call.tr.get("tg_select.default", &[]), root, link)];
            all.extend(others);
            let names = all.iter().map(|(name, ..)| name.clone()).collect();
            let picked = picker::ask(&ctx, &call, Kind::Category, names, None, "tg_select.unchanged").await?;
            let Some(picked) = picked else { return Ok(()) };
            let (_, id, link) = all.swap_remove(picked);
            (drive, index) = ((!id.is_empty()).then_some(id), (!link.is_empty()).then_some(link));
        }
        if drive.is_none() && index.is_none() {
            return say(&ctx, &call, Rendered::from(call.tr.get("tg_select.time_out", &[]))).await;
        }
        ctx.core.set_category(&actor, Some(at.chat), id, drive, index.clone()).await?;
        let index = index.map(|index| (call.tr.get("tg_select.index_link", &[]), Rendered::new().code(index)));
        say(&ctx, &call, Rendered::title(call.tr.get("tg_select.updated", &[])).fields(index)).await
    })
}

fn args(text: &str) -> (Option<&str>, Option<String>, Option<String>) {
    let (mut gid, mut drive, mut index) = (None, None, None);
    let mut words = text.split('\n').next().unwrap_or_default().split_whitespace();
    while let Some(word) = words.next() {
        match word {
            "-id" => drive = words.next().map(drive_id),
            "-index" => index = words.next().map(str::to_owned),
            word if gid.is_none() && drive.is_none() && index.is_none() => gid = Some(word),
            _ => {}
        }
    }
    (gid, drive, index)
}

fn drive_id(value: &str) -> String {
    if !value.contains("drive.google.com") {
        return value.to_owned();
    }
    let id_char = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    ["/folders/", "/d/", "id="]
        .iter()
        .find_map(|marker| value.split_once(marker))
        .map_or_else(|| value.to_owned(), |(_, rest)| rest.chars().take_while(id_char).collect())
}

pub fn scat_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        ctx.transport.edit(press.callback.message, &Rendered::from(press.tr.get("tg_select.old_task", &[]))).await?;
        Ok(())
    })
}

#[cfg(test)]
mod tests;
