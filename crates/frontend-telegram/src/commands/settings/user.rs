//! `/usetting` menu; only its opener may press it. `View`: the caller and chat, with text, name, button, Back and
//! Close, value and reply helpers; `Values`: the caller's declared keys, stored files and today's use; `not_saved`:
//! why a value was refused; `usetting`: the command; `direct`: `-s <flag>` sets a key from the user's replied
//! message, which stays, then the key's menu opens; `direct_help`: the flags; `userset_press`: routes presses;
//! `open_page`: answers then shows a page.

mod edit;
mod files;
mod mega;
mod page;
mod parse;
pub mod portal;
mod reset;
mod seedr;
mod uphoster;
mod value;

use std::collections::HashMap;
use std::sync::Arc;

use rmlx_engine::core::settings::UserValue;
use rmlx_engine::core::users::Usage;
use rmlx_telegram::markup;
use rmlx_types::pages::USER_FILES;
use rmlx_types::{Actor, ChatRef, OptionValue, Role, Settings, StoredFile};

use crate::client::transport::{Message, User};
use crate::commands::settings::session;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press, press_not_built};
use crate::dispatch::router::uset_chat;
use crate::settings::suffix;
use crate::ui::input;
use crate::ui::menu::{button, close, send_menu};
use crate::ui::render::{Button, Rendered, Tr};

const AREA: &str = "userset";

struct View<'a> {
    ctx: &'a Ctx,
    tr: &'a Tr,
    actor: Actor,
    chat: ChatRef,
    user: User,
}

impl View<'_> {
    fn t(&self, key: &str) -> String {
        self.ta(key, &[])
    }

    fn ta(&self, key: &str, args: &[(&str, &str)]) -> String {
        let args: Vec<_> = [("lb", "{"), ("rb", "}")].into_iter().chain(args.iter().copied()).collect();
        self.tr.get(&format!("tg_uset.{key}"), &args)
    }

    fn maybe(&self, key: &str) -> Option<String> {
        self.tr.text(&format!("tg_uset.{key}"), &[("lb", "{"), ("rb", "}")]).ok()
    }

    fn name(&self, key: &str) -> String {
        self.t(&format!("name.{key}"))
    }

    fn read(&self, key: &str) -> Rendered {
        markup::read(&self.t(key))
    }

    fn button(&self, text: String, action: &str, args: &str) -> Option<Button> {
        button(text, AREA, action, args)
    }

    fn foot(&self, r: Rendered, action: &str, args: &str) -> Rendered {
        let back = self.button(self.tr.get("menu.back", &[]), action, args);
        r.row(back.into_iter().chain(self.button(self.tr.get("menu.close", &[]), "close", "")))
    }

    fn bot(&self, key: &str) -> Option<OptionValue> {
        self.ctx.config.get(key)
    }

    fn bot_on(&self, key: &str) -> bool {
        self.bot(key) == Some(OptionValue::Bool(true))
    }

    async fn values(&self) -> Result<Values, HandlerError> {
        let core = &self.ctx.core;
        let keys = core.user_settings(&self.actor, Some(self.chat)).await?;
        let mut files = Vec::new();
        for &(_, file) in USER_FILES {
            if core.user_file(&self.actor, Some(self.chat), file).await?.is_some() {
                files.push(file);
            }
        }
        let mut keys: HashMap<_, _> = keys.into_iter().map(|v| (v.key.clone(), v)).collect();
        for (key, switch) in [("SAVE_MODE", "SAVE_MSG"), ("SHOW_MEDIAINFO", "SHOW_MEDIAINFO")] {
            if !self.bot_on(switch) {
                keys.remove(key);
            }
        }
        let today = core.used_today(self.actor.user).await?;
        let sudo = core.has_role(&self.actor, Some(self.chat), Role::Sudo).await;
        Ok(Values { keys, files, today, sudo })
    }

    async fn answer(&self, press: &Press, text: &str, alert: bool) -> Result<(), HandlerError> {
        self.ctx.transport.answer(press.callback.id, &Rendered::from(text), alert).await?;
        Ok(())
    }

    async fn show(&self, press: &Press, rendered: &Rendered) -> Result<(), HandlerError> {
        self.ctx.transport.edit(press.callback.message, rendered).await?;
        Ok(())
    }
}

struct Values {
    keys: HashMap<String, UserValue>,
    files: Vec<StoredFile>,
    today: Usage,
    sudo: bool,
}

impl Values {
    fn file(key: &str) -> Option<StoredFile> {
        USER_FILES.iter().find(|(k, _)| *k == key).map(|&(_, file)| file)
    }

    fn has(&self, key: &str) -> bool {
        self.keys.contains_key(key) || Self::file(key).is_some()
    }

    fn shown(&self, key: &str) -> Option<&OptionValue> {
        self.keys.get(key)?.value.as_ref()
    }

    fn own(&self, key: &str) -> Option<&OptionValue> {
        self.keys.get(key).filter(|v| v.own)?.value.as_ref()
    }

    fn hidden(&self, key: &str) -> bool {
        self.keys.get(key).is_some_and(|v| v.hidden)
    }

    fn on(&self, key: &str) -> bool {
        self.shown(key) == Some(&OptionValue::Bool(true))
    }

    fn stored(&self, key: &str) -> bool {
        Self::file(key).is_some_and(|file| self.files.contains(&file))
    }

    fn any_own(&self) -> bool {
        !self.files.is_empty() || self.keys.values().any(|v| v.own)
    }
}

fn not_saved(v: &View<'_>, why: Rendered) -> Rendered {
    Rendered::title(v.t("not_saved")).note(why)
}

pub fn usetting(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let Some(user) = call.message.sender.clone() else { return Ok(()) };
        let chat = uset_chat(&ctx, &call.actor, call.message.at.chat).await;
        let v = View { ctx: &ctx, tr: &call.tr, actor: call.actor, chat, user };
        let mut words = call.args.split_whitespace();
        if let Some(flag) = words.next().filter(|word| word.starts_with('-')) {
            let name = if matches!(flag, "-s" | "-set") { words.next().unwrap_or_default() } else { "" };
            match direct(&v, &call.message, name).await {
                Ok(key) => {
                    let menu = edit::screen(&v, &v.values().await?, key);
                    send_menu(&ctx, &call, AREA, Some(call.actor.user), &menu).await?;
                }
                Err(told) => {
                    ctx.reply(&call.message, &told).await?;
                }
            }
            return Ok(());
        }
        let main = page::render(&v, &v.values().await?, "main");
        send_menu(&ctx, &call, AREA, Some(call.actor.user), &main).await?;
        Ok(())
    })
}

const DIRECT: [(&str, &str); 11] = [
    ("thumb", "THUMBNAIL"),
    ("prefix", "LEECH_PREFIX"),
    ("suffix", "LEECH_SUFFIX"),
    ("cap", "LEECH_CAPTION"),
    ("yt_opt", "YT_DLP_OPTIONS"),
    ("dump", "LEECH_DUMP_CHATS"),
    ("lremname", "NAME_SWAP"),
    ("lmeta", "METADATA"),
    ("mprefix", "MIRROR_PREFIX"),
    ("msuffix", "MIRROR_SUFFIX"),
    ("mremname", "MIRROR_NAME_SWAP"),
];

const OLD_DIRECT: [(&str, &str); 4] = [
    ("lprefix", "LEECH_PREFIX"),
    ("lsuffix", "LEECH_SUFFIX"),
    ("lcaption", "LEECH_CAPTION"),
    ("ldump", "LEECH_DUMP_CHATS"),
];

async fn direct(v: &View<'_>, message: &Message, name: &str) -> Result<&'static str, Rendered> {
    let named = DIRECT.iter().chain(&OLD_DIRECT).find(|(known, _)| known.eq_ignore_ascii_case(name));
    let Some(&(_, key)) = named else { return Err(direct_help(v)) };
    let no = |why: &str| Rendered::title(v.t(&format!("direct.{why}_title"))).note(v.t(&format!("direct.{why}")));
    let Some(reply) = message.reply.as_deref() else { return Err(no("no_reply")) };
    if reply.sender.as_ref().is_none_or(|sender| sender.id != v.user.id) {
        return Err(no("own"));
    }
    let saved = if key == "THUMBNAIL" {
        let mime = reply.document.as_ref().and_then(|d| d.mime.as_deref());
        if reply.photo.is_none() && !mime.is_some_and(|mime| mime.starts_with("image/")) {
            return Err(no("no_file"));
        }
        files::store(v, key, reply).await
    } else if reply.text.is_empty() {
        return Err(no("no_text"));
    } else {
        edit::set(v, key, &reply.text).await
    };
    saved.map(|()| key).map_err(|why| not_saved(v, why))
}

fn direct_help(v: &View<'_>) -> Rendered {
    let command = |name: &str| format!("/us{} -s {name}", suffix(v.ctx));
    Rendered::title(v.t("direct.title"))
        .note(v.t("direct.about"))
        .example(command("prefix"))
        .fields(DIRECT.iter().map(|(name, key)| (v.name(key), Rendered::new().code(command(name)))))
}

pub fn userset_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let user = press.callback.from.clone();
        let chat = uset_chat(&ctx, &press.actor, press.callback.message.chat).await;
        let v = View { ctx: &ctx, tr: &press.tr, actor: press.actor, chat, user };
        let args = press.data.args();
        let asks = matches!(press.data.action(), "set" | "addone" | "rmone" | "file" | "sesset" | "export" | "import");
        if asks && input::refused(&ctx, &press).await? {
            return Ok(());
        }
        match press.data.action() {
            "close" => {
                v.answer(&press, "", false).await?;
                close(&ctx, &press).await
            }
            "tog" => page::toggle(&v, &press, args).await,
            "swap" => page::swap(&v, &press).await,
            "menu" => edit::menu(&v, &press, args).await,
            "set" | "addone" | "rmone" => edit::ask(&v, &press, args).await,
            "reset" => edit::reset(&v, &press, args).await,
            "file" => files::ask(&v, &press, args).await,
            "remove" => files::remove(&v, &press, args).await,
            "view" => files::view(&v, &press).await,
            "sesset" => {
                if session::set(&ctx, &press, v.chat).await? {
                    v.show(&press, &page::render(&v, &v.values().await?, page::of("USER_SESSION"))).await?;
                }
                Ok(())
            }
            "sesslock" => {
                session::lock_now(&ctx, &press).await?;
                v.show(&press, &page::render(&v, &v.values().await?, page::of("USER_SESSION"))).await
            }
            "ask_reset" => reset::ask(&v, &press).await,
            "reset_all" => reset::answer(&v, &press, args == "yes").await,
            "page" if args == "mega" => mega::page(&v, &press).await,
            "page" if args == "seedr" => seedr::page(&v, &press).await,
            "mega" => mega::press(&v, &press, args).await,
            "seedr" => seedr::press(&v, &press, args).await,
            "uph" => uphoster::press(&v, &press, args).await,
            "page" => open_page(&v, &press, args).await,
            "export" | "import" => portal::press(&ctx, &press).await,
            _ => press_not_built(Arc::clone(&ctx), press.clone()).await,
        }
    })
}

async fn open_page(v: &View<'_>, press: &Press, id: &str) -> Result<(), HandlerError> {
    v.answer(press, "", false).await?;
    v.show(press, &page::render(v, &v.values().await?, id)).await
}

#[cfg(test)]
mod tests;
