//! `/seedrlink`: direct links to a torrent's files through the caller's Seedr account. `run`: the flow with progress
//! edits; `guard`: owner switch then credentials; `link`: the link given; `status`, `edit`: progress; `result`: file
//! list and buttons, capped to Telegram's limits; `stopped`, `tag`: messages.

use std::sync::Arc;

use rmlx_engine::args::link::is_url;
use rmlx_engine::core::CoreError;
use rmlx_types::{Link, OptionValue, Settings};
use tokio::sync::mpsc;

use crate::client::transport::{Message, MessageRef};
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError};
use crate::settings::suffix;
use crate::ui::format::{bar, size, time};
use crate::ui::menu::grid;
use crate::ui::render;
use crate::ui::render::{Button, Rendered, Tr};

const BUTTONS: usize = 100;

pub fn seedrlink(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { run(&ctx, &call).await })
}

async fn run(ctx: &Ctx, call: &Call) -> Result<(), HandlerError> {
    let started = ctx.clock.now();
    if !guard(ctx, call).await? {
        return Ok(());
    }
    let Some(link) = link(call) else {
        let t = |key: &str| call.tr.get(&format!("tg_seedr.{key}"), &[("suffix", &suffix(ctx))]);
        let usage = Rendered::title(t("title")).note(t("bad_link")).example(t("example"));
        ctx.reply(&call.message, &usage).await?;
        return Ok(());
    };
    let processing = Rendered::from(call.tr.get("tg_seedr.processing", &[]));
    let msg = ctx.reply(&call.message, &processing).await?;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut title = String::new();
    let outcome = {
        let progress = move |line: String| {
            let _ = tx.send(line);
        };
        let mut flow = std::pin::pin!(ctx.core.seedr_links(&call.actor, Some(call.message.at.chat), &link, &progress));
        loop {
            tokio::select! {
                line = rx.recv() => {
                    if let Some(line) = line {
                        edit(ctx, msg, &call.tr, &line, &mut title).await;
                    }
                }
                outcome = &mut flow => {
                    while let Ok(line) = rx.try_recv() {
                        edit(ctx, msg, &call.tr, &line, &mut title).await;
                    }
                    break outcome;
                }
            }
        }
    };
    let elapsed = ctx.clock.now().duration_since(started).unwrap_or_default().as_secs();
    let tag = tag(&call.message);
    match outcome {
        Ok(links) => {
            let rendered = result(&call.tr, &title, &links, &tag, elapsed);
            ctx.transport.edit(msg, &rendered).await?;
        }
        Err(error @ CoreError::Upload(_)) => {
            let due = render::error(&call.tr, &error).text();
            let rendered = stopped(&call.tr, &due, elapsed, &tag);
            ctx.transport.edit(msg, &rendered).await?;
        }
        Err(error) => {
            ctx.transport.delete(msg).await?;
            return Err(error.into());
        }
    }
    Ok(())
}

async fn guard(ctx: &Ctx, call: &Call) -> Result<bool, HandlerError> {
    if ctx.config.get("DISABLE_SEEDR") == Some(OptionValue::Bool(true)) {
        let rendered = Rendered::from(call.tr.get("gate.seedr_disabled", &[]));
        ctx.reply(&call.message, &rendered).await?;
        return Ok(false);
    }
    let settings = ctx.core.user_settings(&call.actor, Some(call.message.at.chat)).await?;
    let present = |key: &str| {
        matches!(
            settings.iter().find(|v| v.key == key).and_then(|v| v.value.clone()),
            Some(OptionValue::Str(value)) if !value.is_empty()
        )
    };
    if !present("SEEDR_EMAIL") || !present("SEEDR_PASSWORD") {
        let rendered = Rendered::from(call.tr.get("tg_seedr.no_credentials", &[]));
        ctx.reply(&call.message, &rendered).await?;
        return Ok(false);
    }
    Ok(true)
}

fn link(call: &Call) -> Option<String> {
    let text = if call.args.trim().is_empty() {
        call.message.reply.as_deref()?.text.lines().next()?.trim()
    } else {
        call.args.trim()
    };
    (!text.is_empty() && (text.starts_with("magnet:") || is_url(text) || text.ends_with(".torrent")))
        .then(|| text.to_owned())
}

async fn edit(ctx: &Ctx, msg: MessageRef, tr: &Tr, line: &str, title: &mut String) {
    if let Some(rendered) = status(tr, line, title) {
        let _ = ctx.transport.edit(msg, &rendered).await;
    }
}

fn status(tr: &Tr, line: &str, title: &mut String) -> Option<Rendered> {
    let mut fields = line.split('\t');
    let page = |key: &str| Rendered::title("Seedr").about(tr.get(&format!("tg_seedr.{key}"), &[]));
    let name = |name: &str| [(tr.get("tg_status.row.name", &[]), Rendered::new().bold(name))];
    match fields.next()? {
        "added" => {
            *title = fields.next()?.to_owned();
            Some(page("added").rows(name(title)))
        }
        "download" => {
            let percent = fields.next()?;
            let r = page("downloading").rows(name(fields.next()?));
            Some(r.note(bar(percent.parse().unwrap_or_default())).plain("  ").bold(format!("{percent}%")))
        }
        "links" => Some(page("generating")),
        _ => None,
    }
}

fn result(tr: &Tr, title: &str, links: &[Link], tag: &Rendered, elapsed: u64) -> Rendered {
    let name = if title.is_empty() { links.first().map_or("", |l| l.name.as_str()) } else { title };
    let total: u64 = links.iter().filter_map(|l| l.size).sum();
    let t = |key: &str| tr.get(&format!("tg_{key}"), &[]);
    let bold = |text: &str| Rendered::new().bold(text);
    let finished = t("done.finished");
    let head = Rendered::title("Seedr")
        .about(finished.as_str())
        .rows(
            [(t("status.row.name"), bold(name)), (t("status.row.status"), bold(&finished))]
                .into_iter()
                .chain((total > 0).then(|| (t("status.row.size"), bold(&size(total)))))
                .chain([(t("status.row.user"), Rendered::new().bold(tag.clone()))]),
        )
        .fields([(t("done.time"), time(elapsed)), (t("done.count"), links.len().to_string())]);
    let mut used = head.text().chars().count();
    let (mut list, mut kept) = (Rendered::new(), 0);
    for (n, l) in links.iter().enumerate() {
        let size = l.size.map(size).unwrap_or_default();
        used += l.name.chars().count() + size.chars().count() + 12;
        if used > 3900 {
            break;
        }
        let gap = if n == 0 { "" } else { "\n" };
        list = list.plain(format!("{gap}{}. ", n + 1)).link(l.name.clone(), l.url.clone());
        list = if size.is_empty() { list } else { list.about(size) };
        kept += 1;
    }
    let mut rendered = head.plain("\n").bold(t("done.list")).plain("\n").blockquote(list, true);
    if kept < links.len() {
        rendered = rendered.remark(t("seedr.truncated"));
    }
    let buttons: Vec<Button> = links
        .iter()
        .enumerate()
        .take(BUTTONS)
        .map(|(n, l)| Button::url(tr.get("tg_seedr.file", &[("number", &(n + 1).to_string())]), l.url.clone()))
        .collect();
    grid(rendered, buttons, 2)
}

fn stopped(tr: &Tr, due: &str, elapsed: u64, tag: &Rendered) -> Rendered {
    Rendered::title("Seedr")
        .about(tr.get("tg_status.stopped.word", &[]))
        .rows([(tr.get("tg_status.row.user", &[]), Rendered::new().bold(tag.clone()))])
        .fields([(tr.get("tg_done.time", &[]), time(elapsed))])
        .remark(due)
}

fn tag(message: &Message) -> Rendered {
    match &message.sender {
        Some(user) => Rendered::new().mention(user.name.clone(), user.id),
        None => Rendered::new(),
    }
}

#[cfg(test)]
mod tests;
