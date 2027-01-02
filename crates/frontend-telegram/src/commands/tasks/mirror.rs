//! `/mirror`, `/leech` and their engine variants, with bulk and multi re-sending; `DISABLE_*` switches refuse before
//! the link is read. `Mode`: what a command means; `packed`: the zip and unzip commands; `run`, `spec`: read flags and
//! submit; `hydra`: expands an NZB id, whose URL is never put in a message; `bulk`, `next`, `resend`, `Multi`, `skip`:
//! multi-item handling, with a Cancel the rest button while more than one item is left.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use rmlx_engine::access::gates::switches::{self, Task};
use rmlx_engine::args::task::{BadFlag, Mapped};
use rmlx_engine::args::{self, Args, CLONE_FLAGS, Value};
use rmlx_types::{BulkRange, Destination, EngineHint, Ffmpeg, Merge, Origin, Source, TaskSpec, UserId};

use tracing::warn;

use crate::client::transport::{Message, TransportError};
use crate::commands::tasks::destination::{self, picker::remote};
use crate::commands::tasks::link::{self, Link};
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError};
use crate::settings::text_setting;
use crate::ui::menu::{MENU_LIFE, button};
use crate::ui::render::{self, ButtonStyle, Rendered};
use crate::ui::usage;

const MULTI_WAIT: Duration = Duration::from_secs(7);

pub fn mirror(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(false, None, Nzb::Off, false), Multi::default())
}

pub fn leech(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(true, None, Nzb::Off, false), Multi::default())
}

pub fn qb_mirror(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(false, Some("qbittorrent"), Nzb::Off, false), Multi::default())
}

pub fn qb_leech(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(true, Some("qbittorrent"), Nzb::Off, false), Multi::default())
}

pub fn ytdl(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(false, Some("ytdlp"), Nzb::Off, false), Multi::default())
}

pub fn ytdl_leech(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(true, Some("ytdlp"), Nzb::Off, false), Multi::default())
}

pub fn jd_mirror(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(false, Some("jdownloader"), Nzb::Off, false), Multi::default())
}

pub fn jd_leech(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(true, Some("jdownloader"), Nzb::Off, false), Multi::default())
}

pub fn nzb_mirror(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(false, Some("sabnzbd"), Nzb::Command, false), Multi::default())
}

pub fn nzb_leech(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(true, Some("sabnzbd"), Nzb::Command, false), Multi::default())
}

pub fn uphoster(ctx: Arc<Ctx>, call: Call) -> Handled {
    item(ctx, call, Mode::new(false, None, Nzb::Uphoster, true), Multi::default())
}

const QB: Option<&str> = Some("qbittorrent");
const YT: Option<&str> = Some("ytdlp");

fn packed(ctx: Arc<Ctx>, call: Call, leech: bool, engine: Option<&'static str>, pack: Pack) -> Handled {
    item(ctx, call, Mode { pack: Some(pack), ..Mode::new(leech, engine, Nzb::Off, false) }, Multi::default())
}

pub fn zip_mirror(ctx: Arc<Ctx>, call: Call) -> Handled {
    packed(ctx, call, false, None, Pack::Zip)
}

pub fn unzip_mirror(ctx: Arc<Ctx>, call: Call) -> Handled {
    packed(ctx, call, false, None, Pack::Unzip)
}

pub fn qb_zip_mirror(ctx: Arc<Ctx>, call: Call) -> Handled {
    packed(ctx, call, false, QB, Pack::Zip)
}

pub fn qb_unzip_mirror(ctx: Arc<Ctx>, call: Call) -> Handled {
    packed(ctx, call, false, QB, Pack::Unzip)
}

pub fn ytdl_zip(ctx: Arc<Ctx>, call: Call) -> Handled {
    packed(ctx, call, false, YT, Pack::Zip)
}

pub fn zip_leech(ctx: Arc<Ctx>, call: Call) -> Handled {
    packed(ctx, call, true, None, Pack::Zip)
}

pub fn unzip_leech(ctx: Arc<Ctx>, call: Call) -> Handled {
    packed(ctx, call, true, None, Pack::Unzip)
}

pub fn qb_zip_leech(ctx: Arc<Ctx>, call: Call) -> Handled {
    packed(ctx, call, true, QB, Pack::Zip)
}

pub fn qb_unzip_leech(ctx: Arc<Ctx>, call: Call) -> Handled {
    packed(ctx, call, true, QB, Pack::Unzip)
}

pub fn ytdl_zip_leech(ctx: Arc<Ctx>, call: Call) -> Handled {
    packed(ctx, call, true, YT, Pack::Zip)
}

pub(super) fn cloning() -> Mode {
    Mode { clone: true, ..Mode::new(false, None, Nzb::Off, false) }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Mode {
    leech: bool,
    engine: Option<&'static str>,
    nzb: Nzb,
    hosts: bool,
    clone: bool,
    pack: Option<Pack>,
}

#[derive(Debug, Clone, Copy)]
enum Pack {
    Zip,
    Unzip,
}

impl Mode {
    const fn new(leech: bool, engine: Option<&'static str>, nzb: Nzb, hosts: bool) -> Self {
        Self { leech, engine, nzb, hosts, clone: false, pack: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nzb {
    Off,
    Command,
    Uphoster,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Multi {
    tag: Option<String>,
    bulk: Vec<String>,
    options: String,
}

pub(super) fn item(ctx: Arc<Ctx>, call: Call, mode: Mode, multi: Multi) -> Handled {
    Box::pin(run(ctx, call, mode, multi))
}

async fn run(ctx: Arc<Ctx>, call: Call, mode: Mode, mut multi: Multi) -> Result<(), HandlerError> {
    let (args, nzb_id) = read(&ctx, &call, mode);
    let mut mapped = match args.task(mode.leech) {
        Ok(mapped) => mapped,
        Err(BadFlag { flag }) => {
            skip(&ctx, &call, multi.tag.as_deref(), u32::MAX);
            return reply(&ctx, &call, &call.tr.get(BadFlag::KEY, &[("flag", flag)])).await;
        }
    };
    if let Some(engine) = mode.engine {
        mapped.engine = EngineHint::Named(engine.into());
    }
    if mode.clone {
        mapped.engine = EngineHint::Clone;
    }
    if nzb_id && mode.nzb == Nzb::Uphoster {
        mapped.engine = EngineHint::Named("sabnzbd".into());
    }
    if mode.hosts {
        mapped.dest = Destination::Hosts(Vec::new());
    }
    match mode.pack {
        Some(Pack::Zip) => drop(mapped.opts.compress.get_or_insert_default()),
        Some(Pack::Unzip) => drop(mapped.opts.extract.get_or_insert_default()),
        None => {}
    }
    let unnamed = !args.flags.contains_key("-up") && mapped.dest == Destination::GDrive { id: None, index: None };
    let dest = match unnamed {
        true if mode.clone => Destination::Named(String::new()),
        true => ctx.core.default_upload(call.actor.user).await?,
        false => mapped.dest.clone(),
    };
    let task = Task { engine: &mapped.engine, opts: &mapped.opts, dest: &dest, source: None };
    if let Err(refusal) = switches::check(&task, &*ctx.config) {
        if let Some(tag) = &multi.tag {
            tags(&ctx).remove(tag);
        }
        skip(&ctx, &call, multi.tag.as_deref(), u32::MAX);
        return reply(&ctx, &call, &call.tr.get(refusal.key, &[])).await;
    }
    if let Some(range) = mapped.opts.bulk {
        return bulk(ctx, call, mode, &args, range).await;
    }
    if !multi.bulk.is_empty() {
        multi.bulk.remove(0);
    }
    let count = mapped.opts.multi;
    let tag = if count > 1 {
        if multi.tag.is_none() {
            let tag = new_tag()?;
            tags(&ctx).insert(tag.clone(), call.actor.user);
            multi.tag = Some(tag);
        }
        let tag = multi.tag.clone();
        let (ctx, call) = (Arc::clone(&ctx), call.clone());
        drop(tokio::spawn(async move {
            if let Err(e) = next(ctx, call, mode, multi, count).await {
                warn!(error = %e, "multi");
            }
        }));
        tag
    } else {
        let tag = multi.tag.clone();
        if let Some(tag) = &tag {
            tags(&ctx).remove(tag);
        }
        tag
    };
    match (&tag, mapped.opts.folder.is_some()) {
        (Some(tag), true) => mapped.opts.merge = Some(Merge { group: tag.clone(), total: count }),
        (Some(tag), false) => skip(&ctx, &call, Some(tag), 1),
        _ => {}
    }
    let joining = tag.as_deref().filter(|_| mapped.opts.merge.is_some());
    let spec = match spec(&ctx, &call, mode, &args, mapped).await {
        Ok(Some(spec)) => spec,
        other => {
            skip(&ctx, &call, joining, 1);
            return other.map(drop);
        }
    };
    if let Err(e) = ctx.core.submit(&call.actor, Some(call.message.at.chat), spec).await {
        skip(&ctx, &call, joining, 1);
        let sent = ctx.reply(&call.message, &render::error(&call.tr, &e)).await?;
        ctx.fade([call.message.at, sent], 0);
    }
    Ok(())
}

fn skip(ctx: &Ctx, call: &Call, tag: Option<&str>, items: u32) {
    if let Some(tag) = tag {
        ctx.core.merge_skip(call.actor.user, tag, items);
    }
}

fn parsed(message: &Message, mode: Mode) -> Args {
    let rest = first_line(message).split_once(' ').map_or("", |(_, rest)| rest);
    if mode.clone { args::parse_with(rest, CLONE_FLAGS) } else { args::parse(rest) }
}

fn read(ctx: &Ctx, call: &Call, mode: Mode) -> (Args, bool) {
    if mode.nzb == Nzb::Off {
        return (parsed(&call.message, mode), false);
    }
    let message = &call.message;
    let whole = if message.text.is_empty() { message.caption.as_deref().unwrap_or_default() } else { &message.text };
    let rest = first_line(message).split_once(' ').map_or("", |(_, rest)| rest);
    let ip = text_setting(&*ctx.config, "HYDRA_IP").unwrap_or_default();
    let key = text_setting(&*ctx.config, "HYDRA_API_KEY").unwrap_or_default();
    let (text, id) = hydra(rest, mode.nzb, whole, &ip, &key);
    (args::parse(&text), id)
}

fn hydra(rest: &str, nzb: Nzb, whole: &str, ip: &str, key: &str) -> (String, bool) {
    let words: Vec<&str> = rest.split_whitespace().collect();
    let id = words.first().filter(|word| {
        !(word.starts_with("http") || word.starts_with("ftp") || word.starts_with('/')) && {
            let clean = word.trim_start_matches('-').replace('_', "");
            !clean.is_empty()
                && clean.bytes().all(|b| b.is_ascii_alphanumeric())
                && !(word.starts_with('-') && clean.bytes().all(|b| b.is_ascii_alphabetic()))
        }
    });
    if let Some(word) = id {
        let text = format!("{}/getnzb/api/{word}?apikey={key} -e {}", ip.trim_end_matches('/'), words[1..].join(" "));
        return (text.trim().to_owned(), true);
    }
    if nzb == Nzb::Command && !whole.contains("-e") {
        return (format!("{rest} -e"), false);
    }
    (rest.to_owned(), false)
}

fn first_line(message: &Message) -> &str {
    let text = if message.text.is_empty() { message.caption.as_deref().unwrap_or_default() } else { &message.text };
    text.split('\n').next().unwrap_or_default()
}

async fn spec(
    ctx: &Ctx,
    call: &Call,
    mode: Mode,
    args: &Args,
    mapped: Mapped,
) -> Result<Option<TaskSpec>, HandlerError> {
    if mode.clone {
        return super::clone::spec(ctx, call, args, mapped).await;
    }
    let message = &call.message;
    let source = match (args.link.as_str(), mode.engine) {
        ("gdl", engine) | ("rcl", engine) if !matches!(engine, Some("ytdlp") | Some("jdownloader")) => {
            let remote = if args.link == "gdl" { remote::Source::Drive } else { remote::Source::Rclone };
            let picked = remote::pick(ctx, call, remote, false).await?;
            let Some(picked) = picked else { return Ok(None) };
            if args.link == "gdl" { Source::GDriveId(picked) } else { Source::RclonePath(picked) }
        }
        _ => match link::find(&*ctx.transport, message, &args.link).await? {
            Link::Source(source) => source,
            Link::Usage => {
                usage::send_usage(ctx, message, &call.tr, call.name).await?;
                return Ok(None);
            }
            Link::TooBig => {
                ctx.reply(message, &link::too_big(&call.tr)).await?;
                return Ok(None);
            }
        },
    };
    let mut dest = mapped.dest;
    if let Destination::Telegram { pm, .. } = &mut dest {
        *pm = message.sender.as_ref().map(|sender| sender.id);
    }
    let Some(dest) = destination::resolve(ctx, call, dest).await? else { return Ok(None) };
    if let Some(Ffmpeg::Presets(keys)) = &mapped.opts.ffmpeg {
        unknown_presets(ctx, call, keys).await?;
    }
    Ok(Some(TaskSpec {
        owner: call.actor.user,
        origin: match ctx.rss.take(message.at) {
            Some(title) => Origin::Rss { title, chat: Some(message.at.chat), message: message.at.id },
            None => Origin::Telegram { chat: message.at.chat, message: message.at.id },
        },
        source,
        engine: mapped.engine,
        opts: mapped.opts,
        dest,
    }))
}

async fn unknown_presets(ctx: &Ctx, call: &Call, keys: &[String]) -> Result<(), HandlerError> {
    let known = ctx.core.ffmpeg_presets(call.actor.user).await.unwrap_or_default();
    let unknown: Vec<&str> = keys.iter().filter(|k| !known.contains(k)).map(String::as_str).collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let text = call.tr.get("tg_tasks.ff_unknown", &[("keys", &unknown.join(", "))]);
    ctx.reply(&call.message, &Rendered::from(text)).await?;
    Ok(())
}

async fn bulk(ctx: Arc<Ctx>, call: Call, mode: Mode, args: &Args, range: BulkRange) -> Result<(), HandlerError> {
    let links = bulk_links(&ctx, &call.message, range).await?;
    let Some(link) = links.first() else { return reply(&ctx, &call, &call.tr.get("tg_tasks.bulk_empty", &[])).await };
    let mut words: Vec<&str> = first_line(&call.message).split(' ').collect();
    let command = words.remove(0);
    if let Some(at) = words.iter().position(|w| *w == "-b") {
        words.remove(at);
        if ranged(args) && at < words.len() {
            words.remove(at);
        }
    }
    let options = words.join(" ");
    let tag = if links.len() > 2 {
        let tag = new_tag()?;
        tags(&ctx).insert(tag.clone(), call.actor.user);
        Some(tag)
    } else {
        None
    };
    let text = format!("{command} {link} -i {} {options}", links.len());
    let message = resend(&ctx, &call, &text, tag.as_deref(), &call.message).await?;
    item(ctx, Call { message, ..call }, mode, Multi { tag, bulk: links, options }).await
}

fn ranged(args: &Args) -> bool {
    let Some(Value::Text(value)) = args.flags.get("-b") else { return false };
    let parts: Vec<&str> = value.split(':').collect();
    !parts[0].is_empty() || (parts.len() == 2 && !parts[1].is_empty())
}

async fn bulk_links(ctx: &Ctx, message: &Message, range: BulkRange) -> Result<Vec<String>, HandlerError> {
    let Some(reply) = &message.reply else { return Ok(Vec::new()) };
    let text = if reply.document.as_ref().is_some_and(|d| d.mime.as_deref() == Some("text/plain")) {
        match ctx.transport.download(reply.at, link::FILE_LIMIT).await {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(TransportError::TooBig(_)) => String::new(),
            Err(e) => return Err(e.into()),
        }
    } else {
        reply.text.clone()
    };
    let links: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let end = range.end.map_or(links.len(), |e| links.len().min(e as usize));
    let start = range.start.map_or(0, |s| s as usize).min(end);
    Ok(links[start..end].iter().map(|l| (*l).to_owned()).collect())
}

async fn next(ctx: Arc<Ctx>, call: Call, mode: Mode, multi: Multi, count: u32) -> Result<(), HandlerError> {
    tokio::time::sleep(MULTI_WAIT).await;
    let Some(tag) = multi.tag.clone() else { return Ok(()) };
    if !tags(&ctx).contains_key(&tag) {
        ctx.core.merge_skip(call.actor.user, &tag, count - 1);
        let cancelled = Rendered::sender(&call.message).about(call.tr.get("tg_tasks.multi_cancelled", &[]));
        ctx.reply(&call.message, &cancelled).await?;
        ctx.live.resend(&ctx, call.message.at.chat, call.message.at.id, call.actor.user).await;
        return Ok(());
    }
    match resend_next(&ctx, &call, &multi, &tag, count).await {
        Ok(message) => item(ctx, Call { message, ..call }, mode, multi).await,
        Err(error) => {
            tags(&ctx).remove(&tag);
            ctx.core.merge_skip(call.actor.user, &tag, count - 1);
            Err(error)
        }
    }
}

async fn resend_next(ctx: &Ctx, call: &Call, multi: &Multi, tag: &str, count: u32) -> Result<Message, HandlerError> {
    let first = first_line(&call.message);
    let left = (count - 1).to_string();
    let (text, to) = match multi.bulk.first() {
        Some(link) => {
            let command = first.split(' ').next().unwrap_or_default();
            (format!("{command} {link} -i {left} {}", multi.options), call.message.clone())
        }
        None => {
            let mut words: Vec<&str> = first.split(' ').map(str::trim).collect();
            if let Some(at) = words.iter().position(|w| *w == "-i").filter(|at| at + 1 < words.len()) {
                words[at + 1] = &left;
            }
            let following = match &call.message.reply {
                Some(reply) => ctx.transport.messages(reply.at.chat.chat, &[reply.at.id + 1]).await?.pop().flatten(),
                None => None,
            };
            (words.join(" "), following.unwrap_or_else(|| call.message.clone()))
        }
    };
    resend(ctx, call, &text, (count > 2).then_some(tag), &to).await
}

async fn resend(ctx: &Ctx, call: &Call, text: &str, tag: Option<&str>, to: &Message) -> Result<Message, HandlerError> {
    let mut rendered = Rendered::from(text);
    if let Some(tag) = tag {
        let stop = button(call.tr.get("tg_tasks.cancel_multi", &[]), "multi", "stop", tag);
        rendered = rendered.row(stop.map(|b| b.styled(ButtonStyle::Danger)));
    }
    let at = ctx.reply(to, &rendered).await?;
    if tag.is_some() {
        let expires = ctx.clock.now() + MENU_LIFE;
        ctx.menus.open(at.chat.chat, at.id, Menu { area: "multi", owner: None, expires });
    }
    let to = Message { reply: None, ..to.clone() };
    Ok(Message { sender: call.message.sender.clone(), reply: Some(Box::new(to)), ..Message::new(at, rendered.text()) })
}

fn new_tag() -> Result<String, HandlerError> {
    let mut bytes = [0; 3];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn tags(ctx: &Ctx) -> MutexGuard<'_, HashMap<String, UserId>> {
    ctx.multi.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn reply(ctx: &Ctx, call: &Call, text: &str) -> Result<(), HandlerError> {
    let sent = ctx.reply(&call.message, &Rendered::from(text)).await?;
    ctx.fade([call.message.at, sent], 0);
    Ok(())
}

#[cfg(test)]
mod tests;
