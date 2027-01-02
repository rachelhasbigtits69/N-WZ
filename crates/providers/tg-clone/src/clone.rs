//! Telegram cloner behind the `Cloner` seam, for `/clone` of messages. `cloner`: builds it; `TgCloner::copy`: runs one
//! clone; `telegram_error`: maps client errors; `finish`: the result's stats, or failure when nothing matched.

mod courier;
mod dests;
mod filter;
mod message;
mod reader;
mod relay;
mod source;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_telegram::pool::Pool;
use rmlx_tools::Host;
use rmlx_types::{
    Accept, CloneJob, CloneStats, Cloner, Destination, Link, LinkKind, OptionValue, Provider, Settings, Source,
    TaskCtx, TaskError, Uploaded,
};

use courier::{Courier, Telegram};
use filter::Filter;
use reader::Seat;
use relay::Tally;
use source::{Span, Units};

const LIMIT: i64 = 10_000;

pub(crate) fn cloner(host: &Host, telegram: Option<Arc<Pool>>) -> Arc<dyn Cloner> {
    Arc::new(TgCloner { pool: telegram, bot: Arc::clone(&host.settings) })
}

struct TgCloner {
    pool: Option<Arc<Pool>>,
    bot: Arc<dyn Settings>,
}

impl std::fmt::Debug for TgCloner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TgCloner").finish_non_exhaustive()
    }
}

impl Provider for TgCloner {
    fn id(&self) -> &str {
        "tg-clone"
    }
}

#[async_trait]
impl Cloner for TgCloner {
    fn accepts(&self, source: &Source, dest: &Destination) -> Accept {
        let usable = self.pool.is_some()
            && matches!(source, Source::TgMessage { .. } | Source::TgPublic { .. })
            && matches!(dest, Destination::TgClone { .. });
        if usable { Accept::Yes(1) } else { Accept::No }
    }

    async fn copy(&self, job: &CloneJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let Some(pool) = &self.pool else { return Err(TaskError::failed("tg_clone.no_access", "no telegram client")) };
        let Destination::TgClone { chats, filter, forward, pm } = &job.dest else {
            return Err(TaskError::failed("tg_clone.no_dest", "not a telegram clone"));
        };
        let span = source::span(&job.source)?;
        let count = span.ids.len() as i64;
        let limit = match ctx.settings.get("CLONE_TG_LIMIT") {
            Some(OptionValue::Int(limit)) => limit,
            _ => LIMIT,
        };
        if limit != 0 && count > limit {
            let (count, limit) = (count.to_string(), limit.to_string());
            let detail = format!("{count} messages over the limit of {limit}");
            return Err(TaskError::with_args(
                "tg_clone.range_limit",
                &[("count", count.as_str()), ("limit", limit.as_str())],
                detail,
            ));
        }
        let filter = Filter::new(filter)?;
        let Some(&first) = span.ids.first() else {
            return Err(TaskError::failed("tg_clone.no_match", "No messages matched the filters, nothing to clone."));
        };
        let clients = pool.clients();
        let readers = job.authority.telegram;
        let bot = Telegram(clients.bot.clone());
        let ok = reader::allowed(readers, bot.may_read(&span.chat, readers.bot).await);
        let user = clients.user.clone().map(Telegram);
        let held = match &ctx.sessions {
            Some(sessions) if readers.own_session => match sessions.open(job.owner, ctx).await? {
                Some(session) => Some(pool.user_client(job.owner.0, session.expose()).await.map_err(|e| {
                    let error = e.to_string();
                    TaskError::with_args("tg_clone.no_access", &[("error", error.as_str())], error.clone())
                })?),
                None => None,
            },
            _ => None,
        };
        let own = held.as_ref().map(|held| Telegram(held.client().clone()));
        let mut seats = vec![Seat { courier: &bot, allowed: ok[0] }];
        seats.extend(user.as_ref().map(|user| Seat { courier: user, allowed: ok[1] }));
        seats.extend(own.as_ref().map(|own| Seat { courier: own, allowed: ok[2] }));
        let (courier, first_message) = reader::pick(&seats, &span.chat, first).await?;
        let chat = first_message.chat;
        let dests = dests::check(&bot, chats, *pm, &dests::owned(&*self.bot)).await?;
        let name = match job.opts.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) => name.to_owned(),
            None if count > 1 => format!("{chat} [{first}-{}]", span.ids[span.ids.len() - 1]),
            None => format!("message {first}"),
        };
        ctx.progress.update_detail(|d| d.name = name);
        let asked = u32::try_from(count).unwrap_or(u32::MAX);
        let mut units = Units::new(courier, span.chat.clone(), span.ids.clone(), &filter);
        let tally =
            relay::run(courier, &mut units, dests.clone(), *forward, asked, ctx).await.map_err(telegram_error)?;
        finish(tally, span, chat, asked, dests.len())
    }
}

fn telegram_error(err: vaegram::Error) -> TaskError {
    let detail = err.to_string();
    TaskError::with_args("tg_clone.error", &[("error", detail.as_str())], detail.clone())
}

fn finish(tally: Tally, span: Span, chat: i64, asked: u32, dests: usize) -> Result<Uploaded, TaskError> {
    if tally.copied == 0 && tally.seen == 0 {
        return Err(TaskError::failed("tg_clone.no_match", "No messages matched the filters, nothing to clone."));
    }
    let mut restricted = tally.restricted.clone();
    restricted.sort_unstable();
    restricted.dedup();
    let short = chat.to_string();
    let base = match &span.username {
        Some(username) => format!("https://t.me/{username}"),
        None => format!("https://t.me/c/{}", short.strip_prefix("-100").unwrap_or(short.as_str())),
    };
    let links =
        tally.first_link.map(|url| vec![Link { name: String::new(), url, kind: LinkKind::Telegram, size: None }]);
    Ok(Uploaded {
        links: links.unwrap_or_default(),
        clone: Some(CloneStats {
            copied: tally.copied,
            asked,
            destinations: u32::try_from(dests).unwrap_or(u32::MAX),
            filtered: tally.dropped + asked.saturating_sub(tally.fetched),
            failed: tally.failures,
            skipped_chats: tally.dead_chats,
            restricted,
            base,
        }),
        ..Uploaded::default()
    })
}
