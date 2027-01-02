//! `/start` and `/login`, which run with no role and grant none. `greeting`: the first message anyone sees, with the
//! bot's name drawn in blocks; `start`, `start_press`: it and token activation; `token_view`: the token screen;
//! `login`, `login_reply`: password login, compared exactly in constant time, with a lockout after repeated tries.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use rmlx_engine::core::FrontendOp;
use rmlx_engine::core::users::Verified;
use rmlx_types::{OptionValue, PromptId, Settings};

use crate::commands::{store_link, system::BUILD};
use crate::dispatch::callback::{Data, Menu};
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::dispatch::router::uset_chat;
use crate::guard::tokens::{Token, parse_payload, same};
use crate::settings::{seconds_setting, suffix, text_setting};
use crate::ui::banner;
use crate::ui::format::time;
use crate::ui::menu::run_button;
use crate::ui::prompt::select;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

const REPO: &str = "https://github.com/SilentDemonSD/RMLX";
const UPDATES: &str = "https://t.me/WZMLX_Updates";

const NAME: usize = 12;
const LOGO: [&str; 5] = ["   ▄███████▄", "  ███▀   ███", "  ██▄▄▄▄███▀", " ███▀▀███▀", " ██▀   ▀███▄"];

fn notice(tr: &Tr, key: &str) -> Rendered {
    Rendered::title(tr.get(&format!("{key}.title"), &[])).note(tr.get(&format!("{key}.hint"), &[]))
}

fn links(tr: &Tr) -> [Button; 2] {
    [
        Button::url(tr.get("tg_access.start.repo", &[]), REPO),
        Button::url(tr.get("tg_access.start.updates", &[]), UPDATES),
    ]
}

struct Hello {
    name: Rendered,
    uptime: u64,
    tasks: Option<usize>,
}

fn greeting(tr: &Tr, suffix: &str, hello: Hello, pm: bool) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_access.start.{key}"), &[]);
    let fact = |key: &str, value: String| Rendered::from(format!("{} ", t(key))).bold(value);
    let beside = [
        Rendered::new().bold("RMLX"),
        Rendered::from(format!("{} ", t("hi"))).bold(hello.name),
        fact("version", BUILD[2].to_owned()),
        fact("uptime", time(hello.uptime)),
        hello.tasks.map_or_else(Rendered::new, |tasks| fact("tasks", tasks.to_string())),
    ];
    let mut r = Rendered::new();
    for (n, (line, text)) in LOGO.into_iter().zip(beside).enumerate() {
        let r_line = if n > 0 { r.plain("\n") } else { r };
        r = r_line.code(format!("{line:<14}").replace(' ', "\u{a0}")).plain(text);
    }
    if hello.tasks.is_none() {
        return r.remark(t(if pm { "bot_pm" } else { "unauthorized" })).row(links(tr));
    }
    let rows = ["leech", "mirror", "ytdlleech", "clone", "status"].map(|name| (format!("/{name}{suffix}"), t(name)));
    let run = |key: &str, command: &str| run_button(t(key), command);
    let main = run("help", "help").into_iter().chain(run("settings", "usetting"));
    r.fields(rows)
        .row(main.map(|button| button.styled(ButtonStyle::Primary)))
        .row(run("status_button", "status"))
        .row(links(tr))
}

fn token_view(tr: &Tr, token: &Token, timeout: u64, activated: bool) -> Result<Rendered, HandlerError> {
    let t = |key: &str| tr.get(&format!("tg_access.token.{key}"), &[]);
    let (label, args) = if activated { ("activated", "activated".to_owned()) } else { ("activate", token.to_string()) };
    let r = if activated { Rendered::title(t("done")) } else { Rendered::title(t("title")) };
    let r = r.note(t(if activated { "done_note" } else { "note" }));
    let r = r.fields([(t("validity"), time(timeout).into()), (t("token"), Rendered::new().code(token.to_string()))]);
    let button = Button::callback(t(label), Data::new("start", "pass", &args)?);
    Ok(r.row([button.styled(ButtonStyle::Success)]).row(links(tr)))
}

pub fn start(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let tr = &call.tr;
        let payload = call.args.split_whitespace().next().unwrap_or_default();
        if let Some(token) = payload.strip_prefix("file_") {
            return store_link::open(&ctx, &call, token).await;
        }
        if let Some(id) = payload.strip_prefix("sel").and_then(|id| id.parse().ok()) {
            return select::start(&ctx, &call, PromptId(id)).await;
        }
        let timeout = seconds_setting(&*ctx.config, "VERIFY_TIMEOUT");
        let redeem = call.args.split_whitespace().next().and_then(parse_payload).filter(|_| timeout > 0);
        if let Some((token, telegram)) = redeem {
            let now = ctx.clock.now();
            let rendered = if call.message.sender.as_ref().map(|s| s.id) != Some(telegram) {
                notice(tr, "tg_access.not_yours")
            } else if !ctx.tokens.check(call.actor.user, &token, now) {
                notice(tr, "tg_access.used")
            } else {
                let sent = ctx.reply(&call.message, &token_view(tr, &token, timeout, false)?).await?;
                let expires = now + Duration::from_secs(timeout);
                ctx.menus.open(sent.chat.chat, sent.id, Menu { area: "start", owner: Some(call.actor.user), expires });
                return Ok(());
            };
            ctx.reply(&call.message, &rendered).await?;
            return Ok(());
        }
        let (actor, chat) = (&call.actor, call.message.at.chat);
        let tasks = match ctx.core.allow(actor, Some(chat), FrontendOp::Help).await {
            Ok(_) => Some(ctx.core.list(actor, Some(chat), true).await.map_or(0, |tasks| tasks.len())),
            Err(_) => None,
        };
        let name = call.message.sender.as_ref().map(|user| {
            let long = user.name.chars().count() > NAME;
            let name = user.name.chars().take(if long { NAME - 1 } else { NAME }).chain(long.then_some('…'));
            Rendered::new().mention(name.collect::<String>(), user.id)
        });
        let uptime = ctx.stats.latest().uptime.as_secs();
        let hello = Hello { name: name.unwrap_or_default(), uptime, tasks };
        let pm = tasks.is_none()
            && matches!(ctx.config.get("BOT_PM"), Some(OptionValue::Bool(true)))
            && uset_chat(&ctx, actor, chat).await != chat;
        let text = greeting(tr, &suffix(&ctx), hello, pm);
        let at = call.message.at;
        banner::send(&ctx, at.chat, Some(at.id), &text).await?;
        if call.message.private {
            ctx.core.remember_pm(call.actor.user).await?;
        }
        Ok(())
    })
}

pub fn start_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let (tr, user, now) = (&press.tr, press.actor.user, ctx.clock.now());
        let alert = |key: &str| Rendered::from(tr.get(&format!("tg_access.press.{key}"), &[]));
        let args = press.data.args();
        if args == "activated" {
            ctx.transport.answer(press.callback.id, &alert("already"), true).await?;
            return Ok(());
        }
        let Some(token) = args.parse::<Token>().ok().filter(|t| ctx.tokens.redeem(user, t, now)) else {
            ctx.transport.answer(press.callback.id, &alert("used"), true).await?;
            return Ok(());
        };
        let timeout = seconds_setting(&*ctx.config, "VERIFY_TIMEOUT");
        let until = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) + timeout;
        ctx.core.set_verified(user, Verified::Until(until)).await?;
        ctx.transport.edit(press.callback.message, &token_view(tr, &token, timeout, true)?).await?;
        ctx.transport.answer(press.callback.id, &alert("activated"), true).await?;
        Ok(())
    })
}

pub fn login(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let reply = login_reply(&ctx, &call).await?;
        ctx.reply(&call.message, &reply).await?;
        Ok(())
    })
}

async fn login_reply(ctx: &Ctx, call: &Call) -> Result<Rendered, HandlerError> {
    let tr = &call.tr;
    let Some(pass) = text_setting(&*ctx.config, "LOGIN_PASS") else {
        return Ok(tr.get("tg_access.login.disabled", &[]).into());
    };
    let Some(given) = call.args.split_whitespace().next() else {
        let usage = Rendered::title(tr.get("tg_access.login.title", &[])).note(tr.get("tg_access.login.usage", &[]));
        return Ok(usage.example(tr.get("tg_access.login.usage_cmd", &[])));
    };
    let (user, now) = (call.actor.user, ctx.clock.now());
    if let Some(wait) = ctx.logins.locked(user, now) {
        return Ok(Rendered::from(tr.get("tg_access.login.locked", &[("time", &time(wait.as_secs().max(1)))])));
    }
    if !same(given.as_bytes(), pass.as_bytes()) {
        ctx.logins.fail(user, now);
        ctx.core.audit(&call.actor, "login", "", "failed").await;
        return Ok(notice(tr, "tg_access.wrong"));
    }
    ctx.logins.clear(user);
    ctx.core.set_verified(user, Verified::Login).await?;
    ctx.core.audit(&call.actor, "login", "", "ok").await;
    let title = Rendered::title(tr.get("tg_access.logged_in.title", &[]));
    Ok(title.note(tr.get("tg_access.logged_in.hint", &[])))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rmlx_engine::access::auth::Auth;
    use rmlx_types::{ChatRef, UserId};

    use crate::client::transport::{Callback, Message, MessageRef, Sent, User};
    use crate::dispatch::handler::{Call, Press};
    use crate::guard::tokens::payload;
    use crate::testing::{Harness, OWNER};
    use crate::ui::render::Rendered;

    const STRANGER: i64 = 202;
    const HOUR: Duration = Duration::from_secs(3600);

    fn from(telegram: i64, text: &str) -> Message {
        let mut m = Message::new(MessageRef { chat: ChatRef { chat: telegram, thread: None }, id: 5 }, text);
        m.sender = Some(User { id: telegram, name: "u".into(), username: None, ..User::default() });
        m
    }

    async fn call(
        h: &Harness,
        run: crate::dispatch::handler::CommandFn,
        telegram: i64,
        args: &str,
    ) -> (MessageRef, Rendered) {
        let actor = h.actor(telegram).await;
        let message = from(telegram, &format!("/x {args}"));
        let tr = h.ctx.tr(actor.user).await;
        run(h.ctx.clone(), Call { actor, role: None, message, name: "x", args: args.into(), tr }).await.unwrap();
        let [Sent::Send { at, rendered, .. }] = &h.fake.take()[..] else { panic!() };
        (*at, rendered.clone())
    }

    async fn start(h: &Harness, telegram: i64, args: &str) -> (MessageRef, Rendered) {
        call(h, super::start, telegram, args).await
    }

    async fn press(h: &Harness, telegram: i64, at: MessageRef, data: &str) -> Vec<Sent> {
        let actor = h.actor(telegram).await;
        let data = h.ctx.menus.press(at.chat.chat, at.id, actor.user, data, h.ctx.clock.now()).unwrap();
        let callback = Callback {
            id: 9,
            from: User { id: telegram, name: "u".into(), username: None, ..User::default() },
            message: at,
            data: data.to_string(),
        };
        let tr = h.ctx.tr(actor.user).await;
        super::start_press(h.ctx.clone(), Press { actor, role: None, callback, data, tr }).await.unwrap();
        h.fake.take()
    }

    fn alert(sent: &[Sent]) -> String {
        let Some(Sent::Answer { rendered, alert: true, .. }) = sent.last() else { panic!("{sent:?}") };
        assert_eq!(sent.iter().filter(|s| matches!(s, Sent::Answer { .. })).count(), 1);
        rendered.text()
    }

    async fn verified(h: &Harness, user: UserId) -> bool {
        let store = rmlx_store::open(h.ctx.data.parent().unwrap(), None, "rmlx").await.unwrap();
        Auth::new(store, h.ctx.config.clone() as _, h.ctx.clock.clone()).verified(user).await.unwrap()
    }

    #[tokio::test]
    async fn start_greets_by_role_and_remembers_pm_users() {
        let h = Harness::new("").await;
        insta::assert_snapshot!("access_start_authorized", start(&h, OWNER, "").await.1);
        insta::assert_snapshot!("access_start_unauthorized", start(&h, STRANGER, "").await.1);
        let owner = h.actor(OWNER).await;
        let pm = h.ctx.core.pm_users(&owner, None).await.unwrap();
        assert!(pm.iter().any(|(_, telegram)| *telegram == STRANGER));

        let h = Harness::new("BOT_PM = true\nAUTHORIZED_CHATS = \"-1001234567890\"").await;
        let stranger = start(&h, STRANGER, "").await.1.text();
        assert!(stranger.contains("You can't use this bot yet."), "{stranger}");
        h.fake.add_member(-1_001_234_567_890, STRANGER);
        insta::assert_snapshot!("access_start_bot_pm", start(&h, STRANGER, "").await.1);
    }

    #[tokio::test]
    async fn activating_a_token_verifies_its_user_once() {
        let h = Harness::new("VERIFY_TIMEOUT = 3600").await;
        let user = h.actor(STRANGER).await.user;
        let token = h.ctx.tokens.issue(user, HOUR, h.ctx.clock.now()).unwrap();
        let (at, shown) = start(&h, STRANGER, &payload(&token, STRANGER)).await;
        insta::assert_snapshot!("access_start_token", shown.to_string().replace(&token.to_string(), "<token>"));
        assert!(!verified(&h, user).await);

        let sent = press(&h, STRANGER, at, &format!("start:pass:{token}")).await;
        assert_eq!(alert(&sent), "Done. You can use the bot now.");
        let [Sent::Edit { rendered, .. }, _] = &sent[..] else { panic!("{sent:?}") };
        insta::assert_snapshot!("access_start_activated", rendered.to_string().replace(&token.to_string(), "<token>"));
        assert!(verified(&h, user).await);

        assert_eq!(alert(&press(&h, STRANGER, at, "start:pass:activated").await), "This is already active.");
        let again = press(&h, STRANGER, at, &format!("start:pass:{token}")).await;
        assert_eq!(alert(&again), "This was already used. Ask for a new one.");
        insta::assert_snapshot!("access_start_used", start(&h, STRANGER, &payload(&token, STRANGER)).await.1);
    }

    #[tokio::test]
    async fn login_answers_when_disabled_or_without_a_password() {
        let h = Harness::new("").await;
        insta::assert_snapshot!("access_login_disabled", call(&h, super::login, STRANGER, "x").await.1);
        let h = Harness::new("LOGIN_PASS = \"hunter2\"").await;
        insta::assert_snapshot!("access_login_usage", call(&h, super::login, STRANGER, "").await.1);
        insta::assert_snapshot!("access_login_wrong", call(&h, super::login, STRANGER, "Hunter2").await.1);
    }

    #[tokio::test]
    async fn the_sixth_try_in_a_lockout_is_refused_even_when_right() {
        let h = Harness::new("LOGIN_PASS = \"hunter2\"").await;
        for _ in 0..5 {
            assert!(call(&h, super::login, STRANGER, "nope").await.1.text().starts_with("⧉ Wrong password"));
        }
        insta::assert_snapshot!("access_login_locked", call(&h, super::login, STRANGER, "hunter2").await.1);
        let user = h.actor(STRANGER).await.user;
        assert!(!verified(&h, user).await);
        assert!(call(&h, super::login, OWNER, "hunter2").await.1.text().starts_with("⧉ You are signed in"), "per user");

        h.clock.advance(Duration::from_secs(15 * 60));
        insta::assert_snapshot!("access_login_done", call(&h, super::login, STRANGER, "hunter2 extra").await.1);
        assert!(verified(&h, user).await, "a Login user passes the verify gate");
        let owner = h.actor(OWNER).await;
        let log = h.ctx.core.audit_log(&owner, None, 10).await.unwrap();
        let results: Vec<_> = log.iter().filter(|e| e.actor == user).map(|e| e.result.as_str()).collect();
        assert_eq!(results, ["failed"; 5].into_iter().chain(["ok"]).collect::<Vec<_>>(), "the locked try isn't");
    }

    #[tokio::test]
    async fn a_token_issued_to_another_user_is_not_yours() {
        let h = Harness::new("VERIFY_TIMEOUT = 3600").await;
        let owner = h.actor(OWNER).await.user;
        let token = h.ctx.tokens.issue(owner, HOUR, h.ctx.clock.now()).unwrap();
        let (_, shown) = start(&h, STRANGER, &payload(&token, OWNER)).await;
        insta::assert_snapshot!("access_start_not_yours", shown);
        let (_, shown) = start(&h, STRANGER, &payload(&token, STRANGER)).await;
        assert!(shown.text().starts_with("⧉ This link was already used"));
        assert!(!verified(&h, h.actor(STRANGER).await.user).await);
    }
}
