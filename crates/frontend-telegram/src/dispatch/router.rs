//! Turns each update into one handler call. `Router`: resolves commands and buttons, adds plugins without clashes; only
//! new messages with a sender run commands. `run_command`, `press`: dispatch, `/weblogin` in PM without a role saying whom
//! to ask, the Save button needing no open menu; `run_button`: a button that opens a
//! command as if its presser had typed it; `media_info`: runs the mediainfo plugin on the file above its button;
//! `caller`: identity; `door`: every command but `/start` and `/login` passes it first; `uset_chat`, `id_of`: helpers.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use rmlx_engine::access::auth::AuthError;
use rmlx_engine::core::CoreError;
use rmlx_types::{Actor, ChatRef, Command as Plugin, Role, Surface};
use thiserror::Error;
use tokio::sync::OnceCell;
use tokio::task::JoinHandle;
use tracing::warn;

use self::plugin::run_plugin;
use crate::client::transport::{Callback, Incoming, Message, MessageRef};
use crate::commands::web;
use crate::dispatch::callback::{CallbackError, Data};
use crate::dispatch::handler::{AREAS, Area, COMMANDS, Call, Command, Ctx, EXTRA, HandlerError, Op, Press};
use crate::dispatch::limits::{Limits, Verdict};
use crate::settings::suffix;
use crate::ui::render::{self, Rendered, Tr};
use crate::ui::unfinished::on;

pub mod plugin;

const SAVE: &str = "save:copy";
const MEDIAINFO: &str = "minfo:go";
const RUN: &str = "run:cmd:";
const RUNS: [&str; 6] = ["help", "usetting", "status", "stats", "rss", "weblogin"];
pub(crate) const NO_SUFFIX: [&str; 4] = ["restartall", "statusall", "start", "login"];

#[derive(Debug, Error)]
#[error("plugin command `{0}` is already taken")]
pub struct Clash(pub String);

pub enum Target {
    Builtin(&'static Command, &'static str),
    Plugin(Arc<dyn Plugin>),
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Builtin(_, name) => write!(f, "Builtin({name})"),
            Self::Plugin(plugin) => write!(f, "Plugin({})", plugin.id()),
        }
    }
}

pub struct Router {
    commands: &'static [Command],
    areas: &'static [Area],
    plugins: HashMap<String, Arc<dyn Plugin>>,
    limits: Limits,
    me: OnceCell<Option<String>>,
}

impl fmt::Debug for Router {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Router").field("plugins", &self.plugins.keys()).finish_non_exhaustive()
    }
}

impl Router {
    #[must_use]
    pub fn new() -> Self {
        Self::with_tables(COMMANDS, AREAS)
    }

    #[must_use]
    pub fn with_tables(commands: &'static [Command], areas: &'static [Area]) -> Self {
        Self { commands, areas, plugins: HashMap::new(), limits: Limits::default(), me: OnceCell::new() }
    }

    pub fn add_plugin(&mut self, plugin: Arc<dyn Plugin>) -> Result<(), Clash> {
        if self.areas.iter().any(|a| a.name == plugin.id()) {
            return Err(Clash(plugin.id().to_owned()));
        }
        let spec = plugin.spec();
        let names: Vec<String> = std::iter::once(spec.name).chain(spec.aliases).collect();
        let short = |n: &String| ["c_", "sel_"].iter().any(|short| n.starts_with(short));
        let taken = |n: &String| self.builtin(n).is_some() || self.plugins.contains_key(n) || short(n);
        if let Some(name) = names.iter().find(|n| taken(n)) {
            return Err(Clash(name.clone()));
        }
        for name in names {
            self.plugins.insert(name, Arc::clone(&plugin));
        }
        Ok(())
    }

    #[must_use]
    pub fn plugins(&self) -> Vec<rmlx_types::CommandSpec> {
        let mut specs: Vec<_> = self.plugins.iter().map(|(name, p)| (name, p.spec())).collect();
        specs.retain(|(name, spec)| **name == spec.name);
        specs.sort_by(|a, b| a.0.cmp(b.0));
        specs.into_iter().map(|(_, spec)| spec).collect()
    }

    pub async fn handle(&self, ctx: &Arc<Ctx>, incoming: Incoming) -> Option<JoinHandle<()>> {
        match incoming {
            Incoming::Message(message) => self.message(ctx, message).await,
            Incoming::Callback(callback) => {
                if callback.data == MEDIAINFO {
                    let plugin = self.plugins.get("mediainfo").map(Arc::clone);
                    return match self.limits.check(callback.from.id, tokio::time::Instant::now().into_std()) {
                        Verdict::Run => Some(tokio::spawn(media_info(Arc::clone(ctx), callback, plugin))),
                        _ => None,
                    };
                }
                if let Some(name) = callback.data.strip_prefix(RUN) {
                    let (command, name) = self.builtin(name).filter(|(_, name)| RUNS.contains(name))?;
                    return match self.limits.check(callback.from.id, tokio::time::Instant::now().into_std()) {
                        Verdict::Run => Some(tokio::spawn(run_button(Arc::clone(ctx), callback, command, name))),
                        _ => None,
                    };
                }
                let area = callback.data.split(':').next().unwrap_or_default();
                let plugin = self.plugins.values().find(|p| p.id() == area).map(Arc::clone);
                Some(tokio::spawn(press(Arc::clone(ctx), self.areas, plugin, callback)))
            }
        }
    }

    async fn message(&self, ctx: &Arc<Ctx>, message: Message) -> Option<JoinHandle<()>> {
        let sender = message.sender.as_ref().filter(|_| !message.edited)?.id;
        let text = if message.text.is_empty() { message.caption.as_deref().unwrap_or_default() } else { &message.text };
        let suffix = suffix(ctx);
        let me = self.me.get_or_try_init(|| async { ctx.transport.me().await.map(|me| me.username) }).await;
        let found = self.resolve(text, &suffix, me.ok().and_then(Option::as_deref));
        let extra = |t: &Target| matches!(t, Target::Builtin(c, _) if EXTRA.contains(&c.names[0]));
        let Some((target, args)) = found.filter(|(t, _)| on(ctx, "SHOW_EXTRA_CMDS") || !extra(t)) else {
            return ctx.waiters.offer(message).and_then(|unclaimed| crate::commands::ai::chat(ctx, unclaimed));
        };
        match self.limits.check(sender, tokio::time::Instant::now().into_std()) {
            Verdict::Run => {}
            Verdict::Notice(left) => return Some(tokio::spawn(slow_down(Arc::clone(ctx), message.at, sender, left))),
            Verdict::Drop => return None,
        }
        match target {
            Target::Builtin(command, name) => {
                Some(tokio::spawn(run_command(Arc::clone(ctx), message, sender, command, name, args)))
            }
            Target::Plugin(plugin) => Some(tokio::spawn(run_plugin(Arc::clone(ctx), message, sender, plugin, args))),
        }
    }

    #[must_use]
    pub fn resolve(&self, text: &str, suffix: &str, me: Option<&str>) -> Option<(Target, String)> {
        let rest = text.strip_prefix('/')?;
        let (token, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let (name, bot) = token.split_once('@').map_or((token, None), |(n, b)| (n, Some(b)));
        if bot.is_some_and(|bot| me.is_none_or(|me| !me.eq_ignore_ascii_case(bot))) {
            return None;
        }
        for short in ["c", "sel"] {
            if let Some(id) = id_of(name, short, suffix) {
                return self.builtin(short).map(|(command, n)| (Target::Builtin(command, n), id.to_owned()));
            }
        }
        let target = if NO_SUFFIX.contains(&name) {
            self.builtin(name).map(|(command, n)| Target::Builtin(command, n))?
        } else {
            let bare = name.strip_suffix(suffix)?;
            match self.builtin(bare) {
                Some((_, n)) if NO_SUFFIX.contains(&n) => return None,
                Some((command, n)) => Target::Builtin(command, n),
                None => Target::Plugin(Arc::clone(self.plugins.get(bare)?)),
            }
        };
        Some((target, args.trim().to_owned()))
    }

    fn builtin(&self, name: &str) -> Option<(&'static Command, &'static str)> {
        self.commands.iter().find_map(|c| c.names.iter().find(|n| **n == name).map(|n| (c, *n)))
    }
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}

async fn run_command(
    ctx: Arc<Ctx>,
    message: Message,
    sender: i64,
    command: &'static Command,
    name: &'static str,
    args: String,
) {
    let Some((actor, tr)) = caller(&ctx, sender).await else { return };
    let at = message.at;
    let result = match door(&ctx, &actor, at.chat, command.op).await {
        Ok(role) => {
            if let Some(user) = &message.sender {
                ctx.meet(user);
            }
            (command.run)(Arc::clone(&ctx), Call { actor, role, message, name, args, tr: tr.clone() }).await
        }
        Err(e) => Err(e.into()),
    };
    let Err(error) = result else { return };
    let answer = match error {
        HandlerError::Core(CoreError::Auth(AuthError::NoRole)) if name == "weblogin" && at.chat.chat > 0 => {
            web::ask(&ctx, &tr, sender).into()
        }
        HandlerError::Core(error) => render::error(&tr, &error),
        error => {
            warn!(%error, command = name, "command failed");
            Rendered::from(tr.get("core.unavailable", &[]))
        }
    };
    match ctx.transport.send(at.chat, Some(at.id), &answer).await {
        Ok(sent) if at.id == 0 => ctx.fade([sent, sent], 0),
        Ok(sent) => ctx.fade([at, sent], 0),
        Err(error) => warn!(%error, command = name, "error reply"),
    }
}

async fn run_button(ctx: Arc<Ctx>, callback: Callback, command: &'static Command, name: &'static str) {
    if let Err(error) = ctx.transport.answer(callback.id, &Rendered::new(), false).await {
        warn!(%error, "a command button's answer");
    }
    let (at, sender) = (MessageRef { id: 0, ..callback.message }, callback.from.id);
    let message = Message { sender: Some(callback.from), ..Message::new(at, format!("/{name}")) };
    run_command(ctx, message, sender, command, name, String::new()).await;
}

async fn slow_down(ctx: Arc<Ctx>, at: MessageRef, sender: i64, left: Duration) {
    let Some((_, tr)) = caller(&ctx, sender).await else { return };
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    let notice = tr.get("tg_router.slow_down", &[("seconds", &seconds.to_string())]);
    if let Err(error) = ctx.transport.send(at.chat, Some(at.id), &Rendered::from(notice)).await {
        warn!(%error, "rate limit notice");
    }
}

async fn press(ctx: Arc<Ctx>, areas: &[Area], plugin: Option<Arc<dyn Plugin>>, callback: Callback) {
    ctx.waiters.pressed(callback.message.chat.chat, callback.from.id, callback.message.id);
    let Some((actor, tr)) = caller(&ctx, callback.from.id).await else { return };
    let (id, at) = (callback.id, callback.message);
    let pressed = if callback.data == SAVE {
        Data::parse(SAVE)
    } else {
        ctx.menus.press(at.chat.chat, at.id, actor.user, &callback.data, ctx.clock.now())
    };
    let refusal = match pressed.map_err(HandlerError::from) {
        Ok(data) => match run_press(&ctx, areas, plugin, actor, callback, data, &tr).await {
            Ok(()) => return,
            Err(error) => error,
        },
        Err(error) => error,
    };
    let refusal = match refusal {
        HandlerError::Core(error) => render::error(&tr, &error),
        HandlerError::Callback(error) => Rendered::from(tr.get(error.key(), &[])),
        error => {
            warn!(%error, "press failed");
            Rendered::from(tr.get("core.unavailable", &[]))
        }
    };
    if let Err(error) = ctx.transport.answer(id, &refusal, true).await {
        warn!(%error, "press refusal");
    }
}

async fn media_info(ctx: Arc<Ctx>, callback: Callback, plugin: Option<Arc<dyn Plugin>>) {
    let Some((actor, tr)) = caller(&ctx, callback.from.id).await else { return };
    let (at, from) = (callback.message, callback.from.clone());
    let refusal = match (door(&ctx, &actor, at.chat, Op::Core(&["submit"])).await, &plugin) {
        (Err(error), _) => render::error(&tr, &error),
        (Ok(_), None) => Rendered::from(tr.get("tg_done.extra.no_mediainfo", &[])),
        (Ok(_), Some(_)) => Rendered::new(),
    };
    let refused = !refusal.text().is_empty();
    if let Err(error) = ctx.transport.answer(callback.id, &refusal, refused).await {
        warn!(%error, "the MediaInfo button's answer");
    }
    let Some(plugin) = plugin.filter(|_| !refused) else { return };
    match ctx.transport.messages(at.chat.chat, &[at.id]).await {
        Ok(found) => {
            let reply = found.into_iter().flatten().next().map(Box::new);
            let message = Message { sender: Some(from.clone()), reply, ..Message::new(at, "") };
            run_plugin(ctx, message, from.id, plugin, String::new()).await;
        }
        Err(error) => warn!(%error, "the MediaInfo button's file"),
    }
}

async fn run_press(
    ctx: &Arc<Ctx>,
    areas: &[Area],
    plugin: Option<Arc<dyn Plugin>>,
    actor: Actor,
    callback: Callback,
    data: Data,
    tr: &Tr,
) -> Result<(), HandlerError> {
    let chat = callback.message.chat;
    if let Some(area) = areas.iter().find(|a| a.name == data.area()) {
        let role = door(ctx, &actor, chat, area.op).await?;
        return (area.run)(Arc::clone(ctx), Press { actor, role, callback, data, tr: tr.clone() }).await;
    }
    let plugin = plugin.filter(|p| p.id() == data.area()).ok_or(CallbackError::Forged)?;
    let spec = plugin.spec();
    let role = ctx.core.allow_role(&actor, Some(chat), spec.role, &spec.name).await?;
    let press = Press { actor, role: Some(role), callback, data, tr: tr.clone() };
    plugin::press::press(Arc::clone(ctx), plugin, press).await
}

async fn caller(ctx: &Ctx, telegram: i64) -> Option<(Actor, Tr)> {
    match ctx.core.identify(telegram).await {
        Ok(user) => Some((Actor { user, surface: Surface::Telegram }, ctx.tr(user).await)),
        Err(error) => {
            warn!(%error, "identify");
            None
        }
    }
}

async fn door(ctx: &Ctx, actor: &Actor, chat: ChatRef, op: Op) -> Result<Option<Role>, CoreError> {
    match op {
        Op::Frontend(op) => ctx.core.allow(actor, Some(chat), op).await.map(Some),
        Op::Core(ops) if ops == USETTING => {
            ctx.core.allow_ops(actor, Some(uset_chat(ctx, actor, chat).await), ops).await.map(Some)
        }
        Op::Core(ops) => ctx.core.allow_ops(actor, Some(chat), ops).await.map(Some),
        Op::Open => Ok(None),
    }
}

pub(crate) const USETTING: &[&str] = &["get_user_setting", "set_user_setting"];

pub(crate) async fn uset_chat(ctx: &Ctx, actor: &Actor, chat: ChatRef) -> ChatRef {
    if chat.chat <= 0 || ctx.core.has_role(actor, Some(chat), Role::User).await {
        return chat;
    }
    let Ok(chats) = ctx.core.authorized_chats().await else { return chat };
    for channel in chats.into_iter().filter(|c| c.chat < -1_000_000_000_000) {
        if ctx.transport.is_member(channel.chat, chat.chat).await.unwrap_or(false) {
            return channel;
        }
    }
    chat
}

fn id_of<'a>(name: &'a str, short: &str, suffix: &str) -> Option<&'a str> {
    name.strip_prefix(short)?.strip_prefix(suffix)?.strip_prefix('_').filter(|id| !id.is_empty())
}

#[cfg(test)]
mod tests;
