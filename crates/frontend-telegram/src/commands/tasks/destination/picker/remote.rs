//! Drive and rclone folder picker: account, root, then folder or file; state is kept server-side, never in buttons. A
//! `User` is offered only their own account. `Source`: what differs per backend; `State`: position and listing;
//! `pick`: runs a session; `press`, `act`: handle buttons; `walk`, `list`: browse; `set_default`: saves the path.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use rmlx_engine::core::CoreError;
use rmlx_types::{Actor, ChatRef, Entry, EntryKind, OptionValue, RemoteRef, Role, StoredFile, UserId};
use tokio::sync::oneshot;
use tracing::warn;

use crate::client::transport::MessageRef;
use crate::commands::drive::browser::{Browser, PICK_STEPS};
use crate::dispatch::callback::{CallbackError, Menu};
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::settings::text_setting;
use crate::ui::render::{self, Rendered, Tr};

#[cfg(test)]
mod tests;
mod view;

use view::{accounts_page, no_drives, page, roots_page};

const LIFE: Duration = Duration::from_secs(240);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::commands) enum Source {
    Drive,
    Rclone,
}

impl Source {
    const fn area(self) -> &'static str {
        match self {
            Self::Drive => "gdq",
            Self::Rclone => "rcq",
        }
    }

    const fn root_action(self) -> &'static str {
        match self {
            Self::Drive => "dr",
            Self::Rclone => "re",
        }
    }

    const fn setting(self) -> &'static str {
        match self {
            Self::Drive => "GDRIVE_ID",
            Self::Rclone => "RCLONE_PATH",
        }
    }

    fn remote(self, id: String) -> RemoteRef {
        match self {
            Self::Drive => RemoteRef::Drive(id),
            Self::Rclone => RemoteRef::Rclone(id),
        }
    }

    const fn prefix(self, account: Account) -> &'static str {
        match (self, account) {
            (Self::Drive, Account::Mine) => "mtp:",
            (Self::Drive, Account::Owner) => "tp:",
            (Self::Drive, Account::Service) => "sa:",
            (Self::Rclone, Account::Mine) => "mrcc:",
            (Self::Rclone, _) => "",
        }
    }

    const fn account_name(self, account: Account) -> &'static str {
        match (self, account) {
            (Self::Drive, Account::Mine) => "my_token",
            (Self::Drive, Account::Owner) => "owner_token",
            (Self::Drive, Account::Service) => "service_accounts",
            (Self::Rclone, Account::Mine) => "my_config",
            (Self::Rclone, _) => "owner_config",
        }
    }

    async fn accounts(self, ctx: &Ctx, call: &Call) -> Result<[bool; 3], CoreError> {
        let (own, bots) = match self {
            Self::Drive => (StoredFile::TokenPickle, "token.pickle"),
            Self::Rclone => (StoredFile::RcloneConf, "rclone.conf"),
        };
        let sudo = call.role.is_some_and(|role| role >= Role::Sudo);
        let mine = ctx.core.user_file(&call.actor, Some(call.message.at.chat), own).await?.is_some();
        let owner = sudo && ctx.core.bot_file(bots).await?.is_some();
        let service = sudo && self == Self::Drive && ctx.core.bot_file("accounts.zip").await?.is_some();
        Ok([mine, owner, service])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Account {
    Mine,
    Owner,
    Service,
}

enum End {
    Picked(String),
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone, Copy)]
enum Move {
    Accounts,
    Roots,
    Items(bool),
}

#[derive(Debug, Clone)]
struct State {
    source: Source,
    upload: bool,
    user: UserId,
    accounts: [bool; 3],
    account: Account,
    roots: Vec<Entry>,
    browsing: Browser,
    files: bool,
}

impl State {
    const fn has(&self, account: Account) -> bool {
        self.accounts[account as usize]
    }

    const fn has_both(&self) -> bool {
        self.has(Account::Mine) && self.has(Account::Owner)
    }

    fn kind(&self) -> EntryKind {
        if self.upload || !self.files { EntryKind::Folders } else { EntryKind::Files }
    }

    fn back(&mut self, args: &str) -> Move {
        if args == self.source.root_action() {
            return Move::Accounts;
        }
        if self.source == Source::Rclone && self.browsing.parents.len() <= 1 {
            return if self.roots.len() <= 1 && self.has_both() { Move::Accounts } else { Move::Roots };
        }
        self.browsing.id = self.browsing.back();
        if self.browsing.parents.is_empty() { Move::Roots } else { Move::Items(false) }
    }

    fn item(&self, args: &str) -> Option<(bool, Entry)> {
        let (kind, index) = args.split_once(' ')?;
        let entry = self.browsing.items.get(index.parse::<usize>().ok()?)?;
        Some((kind == "fo", entry.clone()))
    }
}

struct Asker<'a> {
    ctx: &'a Ctx,
    actor: &'a Actor,
    chat: ChatRef,
    tr: &'a Tr,
    now: SystemTime,
}

struct Session {
    busy: bool,
    state: State,
    end: Option<oneshot::Sender<End>>,
}

type Key = (usize, i64, i64);

static OPEN: LazyLock<Mutex<HashMap<Key, Session>>> = LazyLock::new(Mutex::default);

fn open() -> MutexGuard<'static, HashMap<Key, Session>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key(ctx: &Ctx, at: MessageRef) -> Key {
    (std::ptr::from_ref(ctx).addr(), at.chat.chat, at.id)
}

pub(in crate::commands) async fn pick(
    ctx: &Ctx,
    call: &Call,
    source: Source,
    upload: bool,
) -> Result<Option<String>, HandlerError> {
    let accounts = source.accounts(ctx, call).await?;
    let user = call.actor.user;
    let first = [Account::Owner, Account::Mine, Account::Service].into_iter().find(|a| accounts[*a as usize]);
    let Some(account) = first else {
        let none = if source == Source::Drive { "tg_drive.pick.no_token" } else { "tg_drive.pick.no_config" };
        ctx.reply(&call.message, &Rendered::from(call.tr.get(none, &[]))).await?;
        return Ok(None);
    };
    let now = ctx.clock.now();
    let browsing = Browser::new(source.prefix(account), LIFE, now);
    let mut state = State { source, upload, user, accounts, account, roots: Vec::new(), browsing, files: false };
    let next = if accounts.iter().filter(|exists| **exists).count() > 1 { Move::Accounts } else { Move::Roots };
    let by = Asker { ctx, actor: &call.actor, chat: call.message.at.chat, tr: &call.tr, now };
    let rendered = match walk(&by, &mut state, next).await {
        Ok(rendered) => rendered,
        Err(text) => {
            ctx.reply(&call.message, &Rendered::from(text)).await?;
            return Ok(None);
        }
    };
    let at = ctx.reply(&call.message, &rendered).await?;
    let key = key(ctx, at);
    ctx.menus.open(at.chat.chat, at.id, Menu { area: source.area(), owner: Some(user), expires: now + LIFE });
    let (end, ended) = oneshot::channel();
    open().insert(key, Session { busy: false, state, end: Some(end) });
    let (picked, failed) = match tokio::time::timeout(LIFE, ended).await {
        Ok(Ok(End::Picked(id))) => (Some(id), None),
        Ok(Ok(End::Cancelled) | Err(_)) => (None, None),
        Ok(Ok(End::Failed(text))) => (None, Some(text)),
        Err(_) => (None, Some(call.tr.get("tg_drive.pick.timed_out", &[]))),
    };
    open().remove(&key);
    ctx.menus.close(at.chat.chat, at.id);
    if let Err(error) = ctx.transport.delete(at).await {
        warn!(%error, "the picker wasn't deleted");
    }
    if let Some(text) = failed {
        ctx.reply(&call.message, &Rendered::from(text)).await?;
    }
    Ok(picked)
}

pub fn press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(pressed(ctx, press))
}

async fn pressed(ctx: Arc<Ctx>, press: Press) -> Result<(), HandlerError> {
    let at = press.callback.message;
    let key = key(&ctx, at);
    let taken = {
        let mut all = open();
        let session = all.get_mut(&key).filter(|session| session.state.source.area() == press.data.area());
        let session = session.ok_or(CallbackError::Unknown)?;
        if session.state.user != press.actor.user {
            return Err(CallbackError::NotYours.into());
        }
        let free = !session.busy && session.end.is_some();
        session.busy |= free;
        free.then(|| session.state.clone())
    };
    let Some(mut state) = taken else {
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        return Ok(());
    };
    if press.data.action() == "cancel" {
        let answered = ctx.transport.answer(press.callback.id, &Rendered::new(), false).await;
        finish(&key, End::Cancelled);
        return answered.map_err(Into::into);
    }
    let by = Asker { ctx: &ctx, actor: &press.actor, chat: at.chat, tr: &press.tr, now: ctx.clock.now() };
    let outcome = act(&by, &mut state, press.data.action(), press.data.args()).await;
    if let Some(session) = open().get_mut(&key) {
        session.state = state;
        session.busy = false;
    }
    let shown = match outcome {
        Outcome::Malformed => return Err(CallbackError::Malformed.into()),
        Outcome::End(end) => {
            finish(&key, end);
            None
        }
        Outcome::Show(rendered) => Some(rendered),
        Outcome::Same => None,
    };
    ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
    if let Some(rendered) = shown {
        ctx.transport.edit(at, &rendered).await?;
    }
    Ok(())
}

enum Outcome {
    Show(Rendered),
    Same,
    End(End),
    Malformed,
}

impl From<Result<Rendered, String>> for Outcome {
    fn from(page: Result<Rendered, String>) -> Self {
        page.map_or_else(|text| Self::End(End::Failed(text)), Self::Show)
    }
}

async fn act(by: &Asker<'_>, state: &mut State, action: &str, args: &str) -> Outcome {
    let next = match action {
        "pre" => {
            state.browsing.page_left();
            return Outcome::Show(page(by, state).await);
        }
        "nex" => {
            state.browsing.page_right();
            return Outcome::Show(page(by, state).await);
        }
        "ps" => match args.parse() {
            Ok(step) if step == state.browsing.page_step => return Outcome::Same,
            Ok(step) if PICK_STEPS.contains(&step) => {
                state.browsing.page_step = step;
                return Outcome::Show(page(by, state).await);
            }
            _ => return Outcome::Malformed,
        },
        "cur" => return Outcome::End(End::Picked(state.browsing.id.clone())),
        "def" => return set_default(by, state).await.into(),
        "pa" => match state.item(args) {
            Some((true, folder)) => {
                state.browsing.open(&folder);
                state.browsing.id = folder.id;
                Move::Items(false)
            }
            Some((false, file)) => return Outcome::End(End::Picked(file.id)),
            None => return Outcome::Malformed,
        },
        "itype" => {
            state.files = args == "files";
            Move::Items(true)
        }
        "back" => state.back(args),
        "root" => {
            state.browsing.id = state.browsing.root();
            Move::Items(false)
        }
        "owner" | "user" | "sa" => {
            let account = match action {
                "owner" => Account::Owner,
                "user" => Account::Mine,
                _ => Account::Service,
            };
            if !state.has(account) {
                return Outcome::Malformed;
            }
            state.account = account;
            state.roots.clear();
            Move::Roots
        }
        root if root == state.source.root_action() => {
            let Some(root) = args.parse::<usize>().ok().and_then(|at| state.roots.get(at)) else {
                return Outcome::Malformed;
            };
            state.browsing.restart(&root.id, &root.name);
            Move::Items(false)
        }
        _ => return Outcome::Malformed,
    };
    walk(by, state, next).await.into()
}

fn finish(key: &Key, how: End) {
    if let Some(sender) = open().get_mut(key).and_then(|session| session.end.take()) {
        let _ = sender.send(how);
    }
}

async fn walk(by: &Asker<'_>, state: &mut State, next: Move) -> Result<Rendered, String> {
    let explicit = match next {
        Move::Accounts => return Ok(accounts_page(by.tr, state, by.now)),
        Move::Roots => {
            let roots = state.source.prefix(state.account);
            state.roots = list(by, state.source, roots, EntryKind::Folders).await?;
            match &state.roots[..] {
                [] if state.account == Account::Service => return Ok(no_drives(by.tr, state)),
                [only] => state.browsing.restart(&only.id, &only.name),
                _ => return Ok(roots_page(by.tr, state, by.now)),
            }
            false
        }
        Move::Items(explicit) => explicit,
    };
    if state.upload {
        state.files = false;
    }
    let id = state.browsing.id.clone();
    let mut entries = list(by, state.source, &id, state.kind()).await?;
    if entries.is_empty() && !state.upload && !explicit {
        state.files = !state.files;
        entries = list(by, state.source, &id, state.kind()).await?;
    }
    state.browsing.listed(&id, entries);
    Ok(page(by, state).await)
}

async fn list(by: &Asker<'_>, source: Source, id: &str, kind: EntryKind) -> Result<Vec<Entry>, String> {
    let listed = by.ctx.core.remote_browse(by.actor, Some(by.chat), source.remote(id.to_owned()), kind).await;
    listed.map_err(|error| render::error(by.tr, &error).text())
}

async fn set_default(by: &Asker<'_>, state: &State) -> Result<Rendered, String> {
    let told = |error: CoreError| render::error(by.tr, &error).text();
    let (setting, id) = (state.source.setting(), &state.browsing.id);
    let user = by.ctx.config.user(by.actor.user).await.map_err(|error| told(error.into()))?;
    if text_setting(&user, setting).as_ref() != Some(id) {
        let value = Some(OptionValue::Str(id.clone()));
        by.ctx.core.set_user_setting(by.actor, Some(by.chat), setting, value).await.map_err(told)?;
    }
    Ok(page(by, state).await)
}
