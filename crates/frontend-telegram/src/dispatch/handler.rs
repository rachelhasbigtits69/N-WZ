//! What every handler is given. `Ctx`: shared state, `fade` deletes a short notice later; `EXTRA`: commands only
//! `SHOW_EXTRA_CMDS` turns on; `Call`, `Press`: one request; `Waiters`: conversations awaiting a
//! user's next message, where a vault unlock wait is never displaced by others; `Sessions`: client pool; `Stop`:
//! restart request; `Op`, `Command`, `Area`: every entry names its door, deny by default.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_engine::clock::Clock;
use rmlx_engine::config::i18n::I18n;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::{Core, CoreError, FrontendOp};
use rmlx_engine::stats::Sampler;
use rmlx_types::{Actor, Role, UserId};
use thiserror::Error;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::client::transport::{Callback, Message, MessageRef, Transport, TransportError, User};
use crate::commands::admin::{audit, broadcast, users};
use crate::commands::plugins;
use crate::commands::settings::{bot, session, user};
use crate::commands::system::{export, help, log, memory, ping, restart, shell, stats};
use crate::commands::tasks::destination::picker;
use crate::commands::tasks::{cancel, category, clone, mirror, seedr, select, status};
use crate::commands::{ai, images};
use crate::commands::{drive, rss, save, search, start, store_link, stream, web};
use crate::dispatch::callback::{CallbackError, Data, Menus};
use crate::dispatch::router::USETTING;
use crate::settings::seconds_setting;
use crate::ui::prompt;
use crate::ui::render::{Rendered, Tr};

#[derive(Debug)]
pub struct Ctx {
    pub core: Arc<Core>,
    pub transport: Arc<dyn Transport>,
    pub config: Arc<Config>,
    pub i18n: Arc<I18n>,
    pub clock: Arc<dyn Clock>,
    pub stats: Arc<Sampler>,
    pub menus: Menus,
    pub waiters: Waiters,
    pub sessions: Arc<dyn Sessions>,
    pub stop: Stop,
    pub multi: Mutex<HashMap<String, UserId>>,
    pub names: Mutex<HashMap<i64, String>>,
    pub live: crate::ui::live::Live,
    pub data: PathBuf,
    pub tokens: Arc<crate::guard::tokens::Tokens>,
    pub logins: crate::guard::tokens::Lockout,
    pub rss: crate::commands::rss::Posted,
    pub assistant: Option<crate::commands::ai::Ai>,
    pub why: crate::ui::done::Whys,
    pub plugins: Vec<rmlx_types::CommandSpec>,
}

impl Ctx {
    pub async fn tr(&self, user: UserId) -> Tr {
        match self.config.user(user).await {
            Ok(settings) => Tr::new(Arc::clone(&self.i18n), &settings),
            Err(e) => {
                warn!(error = %e, "user settings");
                Tr::new(Arc::clone(&self.i18n), &*self.config)
            }
        }
    }

    pub(crate) fn meet(&self, user: &User) {
        let mut names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        names.insert(user.id, user.name.clone());
    }

    pub(crate) fn tag(&self, tr: &Tr, telegram: Option<i64>) -> Rendered {
        let Some(id) = telegram else { return Rendered::from(tr.get("tg_status.user", &[])) };
        let names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        let name = names.get(&id).filter(|name| !name.trim().is_empty());
        Rendered::new().mention(name.cloned().unwrap_or_else(|| tr.get("tg_status.user", &[])), id)
    }

    pub(crate) fn fade(&self, messages: [MessageRef; 2], unset: u64) {
        let seconds = match seconds_setting(&*self.config, "AUTO_DELETE_MESSAGE_DURATION") {
            0 => unset,
            seconds => seconds,
        };
        if seconds == 0 {
            return;
        }
        let transport = Arc::clone(&self.transport);
        drop(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            for message in messages {
                if let Err(error) = transport.delete(message).await {
                    warn!(%error, "a short notice wasn't deleted");
                }
            }
        }));
    }

    pub async fn reply(&self, to: &Message, rendered: &Rendered) -> Result<MessageRef, TransportError> {
        self.transport.send(to.at.chat, Some(to.at.id), rendered).await
    }
}

#[derive(Debug, Default)]
pub struct Waiters(Mutex<HashMap<(i64, i64), Waiter>>);

#[derive(Debug)]
struct Waiter {
    tx: oneshot::Sender<Message>,
    menu: Option<i64>,
    owns: bool,
}

impl Waiter {
    fn owning(&self) -> bool {
        self.owns && !self.tx.is_closed()
    }
}

impl Waiters {
    pub async fn next(&self, chat: i64, user: i64, timeout: Duration) -> Option<Message> {
        let got = tokio::time::timeout(timeout, self.watch(chat, user, None)).await.ok().and_then(Result::ok);
        if got.is_none() {
            self.forget_closed();
        }
        got
    }

    pub(crate) fn watch(&self, chat: i64, user: i64, menu: Option<i64>) -> oneshot::Receiver<Message> {
        self.start(chat, user, menu, false)
    }

    pub(crate) fn own(&self, chat: i64, user: i64, menu: Option<i64>) -> oneshot::Receiver<Message> {
        self.start(chat, user, menu, true)
    }

    pub(crate) fn unlocking(&self, chat: i64, user: i64) -> bool {
        self.lock().get(&(chat, user)).is_some_and(Waiter::owning)
    }

    fn start(&self, chat: i64, user: i64, menu: Option<i64>, owns: bool) -> oneshot::Receiver<Message> {
        let (tx, rx) = oneshot::channel();
        let mut waiting = self.lock();
        if owns || !waiting.get(&(chat, user)).is_some_and(Waiter::owning) {
            waiting.insert((chat, user), Waiter { tx, menu, owns });
        }
        rx
    }

    pub(crate) fn forget_closed(&self) {
        self.lock().retain(|_, waiter| !waiter.tx.is_closed());
    }

    pub fn offer(&self, message: Message) -> Option<Message> {
        let Some(sender) = &message.sender else { return Some(message) };
        match self.lock().remove(&(message.at.chat.chat, sender.id)) {
            Some(waiter) => waiter.tx.send(message).err(),
            None => Some(message),
        }
    }

    pub fn cancel(&self, chat: i64, user: i64) {
        let mut waiting = self.lock();
        if !waiting.get(&(chat, user)).is_some_and(Waiter::owning) {
            waiting.remove(&(chat, user));
        }
    }

    pub(crate) fn replaced(&self, chat: i64, user: i64, menu: i64) -> bool {
        self.lock().get(&(chat, user)).is_some_and(|w| w.menu != Some(menu))
    }

    pub fn pressed(&self, chat: i64, user: i64, menu: i64) {
        let mut waiting = self.lock();
        if waiting.get(&(chat, user)).is_some_and(|w| w.menu == Some(menu)) {
            waiting.remove(&(chat, user));
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(i64, i64), Waiter>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
pub trait Sessions: Send + Sync + fmt::Debug {
    async fn reload(&self) -> Result<(), TransportError>;

    fn forget(&self, _user: UserId) {}

    fn counts(&self) -> Option<(usize, usize)> {
        None
    }
}

#[derive(Debug, Clone, Default)]
pub struct Stop(CancellationToken);

impl Stop {
    pub fn restart(&self) {
        self.0.cancel();
    }

    pub async fn restarting(&self) {
        self.0.cancelled().await;
    }
}

#[derive(Debug, Clone)]
pub struct Call {
    pub actor: Actor,
    pub role: Option<Role>,
    pub message: Message,
    pub name: &'static str,
    pub args: String,
    pub tr: Tr,
}

#[derive(Debug, Clone)]
pub struct Press {
    pub actor: Actor,
    pub role: Option<Role>,
    pub callback: Callback,
    pub data: Data,
    pub tr: Tr,
}

#[derive(Debug, Error)]
pub enum HandlerError {
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error(transparent)]
    Callback(#[from] CallbackError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Handled = Pin<Box<dyn Future<Output = Result<(), HandlerError>> + Send>>;
pub type CommandFn = fn(Arc<Ctx>, Call) -> Handled;
pub type PressFn = fn(Arc<Ctx>, Press) -> Handled;

pub fn press_not_built(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let answer = Rendered::from(press.tr.get("tg.not_built", &[]));
        ctx.transport.answer(press.callback.id, &answer, true).await?;
        Ok(())
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Core(&'static [&'static str]),
    Frontend(FrontendOp),
    Open,
}

#[derive(Debug, Clone, Copy)]
pub struct Command {
    pub names: &'static [&'static str],
    pub op: Op,
    pub run: CommandFn,
}

#[derive(Debug, Clone, Copy)]
pub struct Area {
    pub name: &'static str,
    pub op: Op,
    pub run: PressFn,
}

const fn command(names: &'static [&'static str], op: Op, run: CommandFn) -> Command {
    Command { names, op, run }
}

pub const EXTRA: &[&str] = &[
    "zipmirror",
    "unzipmirror",
    "qbzipmirror",
    "qbunzipmirror",
    "ytdlzip",
    "zipleech",
    "unzipleech",
    "qbzipleech",
    "qbunzipleech",
    "ytdlzipleech",
];

pub const COMMANDS: &[Command] = &[
    command(&["start"], Op::Open, start::start),
    command(&["login"], Op::Open, start::login),
    command(&["mirror", "m"], Op::Core(&["submit"]), mirror::mirror),
    command(&["leech", "l"], Op::Core(&["submit"]), mirror::leech),
    command(&["qbmirror", "qm"], Op::Core(&["submit"]), mirror::qb_mirror),
    command(&["qbleech", "ql"], Op::Core(&["submit"]), mirror::qb_leech),
    command(&["jdmirror", "jm"], Op::Core(&["submit"]), mirror::jd_mirror),
    command(&["jdleech", "jl"], Op::Core(&["submit"]), mirror::jd_leech),
    command(&["nzbmirror", "nm"], Op::Core(&["submit"]), mirror::nzb_mirror),
    command(&["nzbleech", "nl"], Op::Core(&["submit"]), mirror::nzb_leech),
    command(&["ytdl", "y"], Op::Core(&["submit"]), mirror::ytdl),
    command(&["ytdlleech", "yl"], Op::Core(&["submit"]), mirror::ytdl_leech),
    command(&["zipmirror", "zm"], Op::Core(&["submit"]), mirror::zip_mirror),
    command(&["unzipmirror", "uzm"], Op::Core(&["submit"]), mirror::unzip_mirror),
    command(&["qbzipmirror", "qzm"], Op::Core(&["submit"]), mirror::qb_zip_mirror),
    command(&["qbunzipmirror", "quzm"], Op::Core(&["submit"]), mirror::qb_unzip_mirror),
    command(&["ytdlzip", "yz"], Op::Core(&["submit"]), mirror::ytdl_zip),
    command(&["zipleech", "zl"], Op::Core(&["submit"]), mirror::zip_leech),
    command(&["unzipleech", "uzl"], Op::Core(&["submit"]), mirror::unzip_leech),
    command(&["qbzipleech", "qzl"], Op::Core(&["submit"]), mirror::qb_zip_leech),
    command(&["qbunzipleech", "quzl"], Op::Core(&["submit"]), mirror::qb_unzip_leech),
    command(&["ytdlzipleech", "yzl"], Op::Core(&["submit"]), mirror::ytdl_zip_leech),
    command(&["uphoster", "up"], Op::Core(&["submit"]), mirror::uphoster),
    command(&["seedrlink", "slink", "srlink"], Op::Core(&["seedr_link"]), seedr::seedrlink),
    command(&["clone", "cl"], Op::Core(&["clone"]), clone::clone),
    command(&["count"], Op::Core(&["remote_read"]), drive::count),
    command(&["del"], Op::Core(&["remote_delete"]), drive::delete),
    command(&["list"], Op::Core(&["remote_read"]), drive::list),
    command(&["search"], Op::Core(&["search"]), search::search),
    command(&["status", "s", "statusall"], Op::Core(&["list_tasks"]), status::status),
    command(&["cancel", "c"], Op::Core(&["cancel"]), cancel::cancel),
    command(&["cancelall", "call"], Op::Core(&["cancel_all"]), cancel::cancel_all),
    command(&["forcestart", "fs"], Op::Core(&["force_start"]), cancel::force_start),
    command(&["stream", "sl"], Op::Core(&["stream"]), stream::stream),
    command(&["authorize", "a"], Op::Core(&["authorize_user", "authorize_chat"]), users::authorize),
    command(&["unauthorize", "ua"], Op::Core(&["unauthorize_user", "unauthorize_chat"]), users::unauthorize),
    command(&["addsudo", "as"], Op::Core(&["add_sudo"]), users::add_sudo),
    command(&["rmsudo", "rs"], Op::Core(&["remove_sudo"]), users::rm_sudo),
    command(&["blacklist", "bl"], Op::Core(&["blacklist"]), users::blacklist),
    command(&["rmblacklist", "rbl"], Op::Core(&["unblacklist"]), users::rm_blacklist),
    command(&["users"], Op::Core(&["list_users"]), users::users),
    command(&["broadcast", "bc"], Op::Core(&["broadcast"]), broadcast::broadcast),
    command(&["ping"], Op::Frontend(FrontendOp::Ping), ping::ping),
    command(&["help", "h"], Op::Frontend(FrontendOp::Help), help::help),
    command(&["log"], Op::Frontend(FrontendOp::Log), log::log),
    command(&["stats", "st"], Op::Frontend(FrontendOp::Stats), stats::stats),
    command(&["memory", "mem"], Op::Frontend(FrontendOp::Memory), memory::memory),
    command(&["restart", "r", "restartall"], Op::Frontend(FrontendOp::Restart), restart::restart),
    command(&["restartses", "rses"], Op::Frontend(FrontendOp::RestartSessions), restart::restart_sessions),
    command(&["shell"], Op::Frontend(FrontendOp::Shell), shell::shell),
    command(&["audit"], Op::Frontend(FrontendOp::Audit), audit::audit),
    command(&["exportsession"], Op::Frontend(FrontendOp::ExportSession), export::export_session),
    command(&["plugins"], Op::Core(&["plugins"]), plugins::plugins),
    command(&["usetting", "us"], Op::Core(USETTING), user::usetting),
    command(&["bsetting", "bs"], Op::Core(&["set_bot_setting"]), bot::bsetting),
    command(&["lockmysession", "lms"], Op::Core(&["set_user_setting"]), session::lock_session),
    command(&[ai::ASK], Op::Frontend(FrontendOp::Help), ai::ask),
    command(&["addimage", "ai"], Op::Core(&["set_bot_setting"]), images::add_image),
    command(&["images", "img"], Op::Core(&["set_bot_setting"]), images::images),
    command(&["category", "ctsel"], Op::Core(&["submit"]), category::category),
    command(&["select", "sel"], Op::Core(&["submit"]), select::select),
    command(&["weblogin"], Op::Core(&["web_login"]), web::weblogin),
    command(&["rss"], Op::Core(&["rss"]), rss::rss),
    command(&["gdclean", "gdc"], Op::Core(&["remote_clean"]), drive::gdclean),
];

const fn area(name: &'static str, op: Op, run: PressFn) -> Area {
    Area { name, op, run }
}

pub const AREAS: &[Area] = &[
    area("start", Op::Open, start::start_press),
    area("status", Op::Core(&["list_tasks"]), status::status_press),
    area("cancelall", Op::Core(&["cancel_all"]), cancel::cancel_all_press),
    area("multi", Op::Core(&["cancel"]), cancel::multi_press),
    area("prompt", Op::Core(&["answer"]), prompt::prompt_press),
    area("why", Op::Frontend(FrontendOp::Help), crate::ui::done::why_press),
    area("dest", Op::Core(&["submit"]), picker::dest_press),
    area("help", Op::Frontend(FrontendOp::Help), help::help_press),
    area("log", Op::Frontend(FrontendOp::Log), log::log_press),
    area("stats", Op::Frontend(FrontendOp::Stats), stats::stats_press),
    area("memory", Op::Frontend(FrontendOp::Memory), memory::memory_press),
    area("restart", Op::Frontend(FrontendOp::Restart), restart::restart_press),
    area("restartses", Op::Frontend(FrontendOp::RestartSessions), restart::restart_sessions_press),
    area("export", Op::Frontend(FrontendOp::ExportSession), export::export_press),
    area("plugins", Op::Core(&["plugins"]), plugins::plugins_press),
    area("userset", Op::Core(USETTING), user::userset_press),
    area("botset", Op::Core(&["set_bot_setting"]), bot::botset_press),
    area("images", Op::Core(&["set_bot_setting"]), images::images_press),
    area("sel", Op::Core(&["submit"]), select::sel_press),
    area("scat", Op::Core(&["submit"]), category::scat_press),
    area("store", Op::Core(&["submit"]), store_link::store_press),
    area("save", Op::Core(&["submit"]), save::save_press),
    area("rss", Op::Core(&["rss"]), rss::rss_press),
    area("torser", Op::Core(&["search"]), search::search_press),
    area("gdlist", Op::Core(&["remote_read"]), drive::list_press),
    area("gdclean", Op::Core(&["remote_clean"]), drive::gdclean_press),
    area("gdq", Op::Core(&["remote_read"]), picker::remote::press),
    area("rcq", Op::Core(&["remote_read"]), picker::remote::press),
];

#[cfg(test)]
mod tests;
