//! `/restart`, `/restartall`, `/restartses` and the notice edited on next start. `confirm`: a question and its buttons;
//! `restart`, `restart_press`: confirm and restart; `update`: installs a newer signed release, owner only;
//! `restart_sessions`: reloads the pool; `stop_with_record`: saves `restart.json` and stops; `restarted_header`: the
//! message after a restart; `notify_restarted`: edits the notice and informs chats that had tasks.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::SystemTime;

use rmlx_types::{ChatRef, Check};
use serde::{Deserialize, Serialize};
use tracing::warn;

use super::BUILD;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::settings::text_setting;
use crate::ui::menu::{button, close, send_menu, take_menu};
use crate::ui::render::{self, ButtonStyle, Rendered, Tr};
use crate::ui::unfinished;

const RECORD: &str = "restart.json";

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    chat: ChatRef,
    message: i64,
    chats: Vec<ChatRef>,
}

fn confirm(tr: &Tr, area: &str, question: &str, note: &str) -> Rendered {
    let yes = button(tr.get("restart.yes", &[]), area, "confirm", "").map(|b| b.styled(ButtonStyle::Danger));
    let no = button(tr.get("restart.no", &[]), area, "cancel", "");
    Rendered::title(tr.get(question, &[])).note(tr.get(note, &[])).row(yes.into_iter().chain(no))
}

pub fn restart(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        if call.args.trim() != "update" {
            let menu = confirm(&call.tr, "restart", "restart.confirm", "restart.confirm_note");
            send_menu(&ctx, &call, "restart", None, &menu).await?;
            return Ok(());
        }
        update(ctx, call).await
    })
}

async fn update(ctx: Arc<Ctx>, call: Call) -> Result<(), HandlerError> {
    let checking = Rendered::title(call.tr.get("restart.update_checking", &[]));
    let at = ctx.reply(&call.message, &checking).await?;
    let chat = Some(call.message.at.chat);
    match ctx.core.update_check(&call.actor, chat).await {
        Ok(Check::Available(version)) => {
            ctx.transport.delete(at).await?;
            let question = call.tr.get("restart.update_confirm", &[("from", BUILD[2]), ("to", &version)]);
            let yes = button(call.tr.get("restart.update_yes", &[]), "restart", "update", &version)
                .map(|b| b.styled(ButtonStyle::Success));
            let no = button(call.tr.get("restart.no", &[]), "restart", "cancel", "");
            let title = Rendered::title(call.tr.get("restart.update_title", &[]));
            let menu = title.note(question).row(yes.into_iter().chain(no));
            send_menu(&ctx, &call, "restart", Some(call.actor.user), &menu).await?;
        }
        Ok(Check::UpToDate) => {
            let latest = call.tr.get("restart.update_latest", &[("version", BUILD[2])]);
            ctx.transport.edit(at, &Rendered::title(latest)).await?;
        }
        Ok(Check::Off(key)) => {
            let title = Rendered::title(call.tr.get("restart.update_off", &[]));
            let mut answer = title.note(call.tr.get(key, &[]));
            if key == "update.in_container" {
                answer = answer.example("docker compose pull && docker compose up -d");
            }
            ctx.transport.edit(at, &answer).await?;
        }
        Err(e) => {
            ctx.transport.edit(at, &render::error(&call.tr, &e)).await?;
        }
    }
    Ok(())
}

pub fn restart_sessions(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let menu = confirm(&call.tr, "restartses", "restart.sessions_confirm", "restart.sessions_note");
        send_menu(&ctx, &call, "restartses", None, &menu).await?;
        Ok(())
    })
}

async fn answer_menu(
    ctx: &Ctx,
    press: &Press,
    text: &str,
    args: &[(&str, &str)],
) -> Result<crate::client::transport::MessageRef, HandlerError> {
    let at = press.callback.message;
    let command = take_menu(ctx, at).await?;
    let notice = Rendered::title(press.tr.get(text, args));
    Ok(ctx.transport.send(at.chat, command.map(|c| c.id), &notice).await?)
}

async fn stop_with_record(
    ctx: &Ctx,
    actor: &rmlx_types::Actor,
    notice: crate::client::transport::MessageRef,
) -> Result<(), HandlerError> {
    let tasks = ctx.core.list(actor, Some(notice.chat), true).await?;
    let chats: BTreeSet<(i64, Option<i64>)> = tasks
        .iter()
        .filter_map(|t| {
            t.origin
                .telegram()
                .filter(|(chat, _)| chat.chat != notice.chat.chat)
                .map(|(chat, _)| (chat.chat, chat.thread))
        })
        .collect();
    let chats = chats.into_iter().map(|(chat, thread)| ChatRef { chat, thread }).collect();
    let record = Record { chat: notice.chat, message: notice.id, chats };
    let json = serde_json::to_vec(&record).map_err(std::io::Error::other)?;
    tokio::fs::create_dir_all(&ctx.data).await?;
    tokio::fs::write(ctx.data.join(RECORD), json).await?;
    ctx.stop.restart();
    Ok(())
}

pub fn restart_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        let action = press.data.action();
        if action == "update" {
            let version = press.data.args().to_owned();
            let notice = answer_menu(&ctx, &press, "restart.update_installing", &[("version", &version)]).await?;
            let from_to = format!("{} -> {}", BUILD[2], version);
            if let Err(e) = ctx.core.update_install(&press.actor, Some(notice.chat), &version).await {
                ctx.core.audit(&press.actor, "update", &from_to, e.key()).await;
                ctx.transport.edit(notice, &render::error(&press.tr, &e)).await?;
                return Ok(());
            }
            ctx.core.audit(&press.actor, "update", &from_to, "ok").await;
            let restarting = Rendered::title(press.tr.get("restart.restarting", &[]));
            ctx.transport.edit(notice, &restarting).await?;
            return stop_with_record(&ctx, &press.actor, notice).await;
        }
        if action != "confirm" {
            return close(&ctx, &press).await;
        }
        let notice = answer_menu(&ctx, &press, "restart.restarting", &[]).await?;
        ctx.core.audit(&press.actor, "restart", "", "ok").await;
        stop_with_record(&ctx, &press.actor, notice).await
    })
}

pub fn restart_sessions_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        if press.data.action() != "confirm" {
            return close(&ctx, &press).await;
        }
        let notice = answer_menu(&ctx, &press, "restart.sessions_restarting", &[]).await?;
        ctx.core.audit(&press.actor, "restart_sessions", "", "ok").await;
        ctx.sessions.reload().await?;
        let done = Rendered::title(press.tr.get("restart.sessions_done", &[]));
        ctx.transport.edit(notice, &done).await?;
        Ok(())
    })
}

pub(crate) fn restarted_header(ctx: &Ctx, tr: &Tr, title: &str, now: SystemTime) -> Rendered {
    let zone = text_setting(&*ctx.config, "TIMEZONE").unwrap_or_else(|| "UTC".into());
    let at = rmlx_engine::clock::local(now, &zone);
    let (date, time) = (at.strftime("%d/%m/%y").to_string(), at.strftime("%I:%M:%S %p").to_string());
    let rows = [("restart.date", date), ("restart.timezone", zone), ("restart.version", BUILD[2].to_owned())];
    Rendered::title(tr.get(title, &[])).about(time).fields(rows.map(|(key, value)| (tr.get(key, &[]), value)))
}

pub async fn notify_restarted(ctx: &Ctx) -> Result<Option<(i64, Vec<ChatRef>)>, HandlerError> {
    let path = ctx.data.join(RECORD);
    let json = match tokio::fs::read(&path).await {
        Ok(json) => json,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    tokio::fs::remove_file(&path).await?;
    let record: Record = serde_json::from_slice(&json).map_err(std::io::Error::other)?;
    let tr = Tr::new(Arc::clone(&ctx.i18n), &*ctx.config);
    let now = ctx.clock.now();
    let notice = crate::client::transport::MessageRef { chat: record.chat, id: record.message };
    if let Err(e) = ctx.transport.edit(notice, &restarted_header(ctx, &tr, "restart.done", now)).await {
        warn!(error = %e, "restart notice");
    }
    if unfinished::on(ctx, "INC_TASK_NOTIFY") {
        return Ok(Some((record.chat.chat, record.chats)));
    }
    for chat in record.chats {
        if let Err(e) = ctx.transport.send(chat, None, &restarted_header(ctx, &tr, "restart.other", now)).await {
            warn!(error = %e, chat = chat.chat, "restart notice");
        }
    }
    Ok(Some((record.chat.chat, Vec::new())))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use async_trait::async_trait;
    use rmlx_testkit::FakeUpdater;
    use rmlx_types::{ChatRef, Check, UpdateError, Updater};

    use super::{Record, notify_restarted, restart, restart_press, restart_sessions, restart_sessions_press};
    use crate::client::transport::{MessageRef, Sent};
    use crate::testing::{CHAT, call, press, run, sent};
    use crate::testing::{Harness, OWNER};

    const SUDO: i64 = 202;
    const UPDATE_URL: &str = "UPDATE_URL = \"https://releases.example/rmlx\"";

    struct BadSignature;

    #[async_trait]
    impl Updater for BadSignature {
        async fn check(&self) -> Result<Check, UpdateError> {
            Err(UpdateError::Signature)
        }

        async fn install(&self, _: &str) -> Result<(), UpdateError> {
            Err(UpdateError::Signature)
        }
    }

    #[tokio::test]
    async fn update_asks_first_then_installs_and_restarts() {
        let fake = Arc::new(FakeUpdater::new(Check::Available("9.0.0".into())));
        let h = Harness::with_updater(UPDATE_URL, fake.clone()).await;
        restart(h.ctx.clone(), call(&h, OWNER, "restart", "update").await).await.unwrap();
        let [Sent::Send { rendered: checking, .. }, Sent::Delete(_), Sent::Send { at: card, rendered: menu, .. }] =
            &h.fake.take()[..]
        else {
            panic!()
        };
        assert_eq!(checking.text(), "⧉ Checking for updates…");
        insta::assert_snapshot!("restart_update_confirm", menu);
        run(&h.ctx, restart_press, press(&h, OWNER, *card, "restart:update:9.0.0").await.unwrap()).await;
        let [
            Sent::Answer { .. },
            Sent::Delete(_),
            Sent::Send { rendered: installing, .. },
            Sent::Edit { rendered: restarting, .. },
        ] = &h.fake.take()[..]
        else {
            panic!()
        };
        assert_eq!((installing.text().as_str(), restarting.text().as_str()), ("⧉ Installing 9.0.0…", "⧉ Restarting…"));
        assert_eq!(fake.installed(), vec!["9.0.0".to_owned()]);
        tokio::time::timeout(Duration::from_secs(1), h.ctx.stop.restarting()).await.unwrap();
        assert!(h.ctx.data.join("restart.json").is_file());
    }

    #[tokio::test]
    async fn update_refusals() {
        let h = Harness::with_updater("", Arc::new(FakeUpdater::new(Check::Off("update.no_source")))).await;
        restart(h.ctx.clone(), call(&h, OWNER, "restart", "update").await).await.unwrap();
        let [Sent::Send { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
        insta::assert_snapshot!("restart_update_no_source", rendered);

        let h = Harness::with_updater(UPDATE_URL, Arc::new(FakeUpdater::new(Check::UpToDate))).await;
        restart(h.ctx.clone(), call(&h, OWNER, "restart", "update").await).await.unwrap();
        let [Sent::Send { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
        insta::assert_snapshot!("restart_update_latest", rendered);

        let h = Harness::with_updater(UPDATE_URL, Arc::new(FakeUpdater::new(Check::Off("update.in_container")))).await;
        restart(h.ctx.clone(), call(&h, OWNER, "restart", "update").await).await.unwrap();
        let [Sent::Send { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
        insta::assert_snapshot!("restart_update_in_container", rendered);

        let h = Harness::with_updater(UPDATE_URL, Arc::new(BadSignature)).await;
        restart(h.ctx.clone(), call(&h, OWNER, "restart", "update").await).await.unwrap();
        let [Sent::Send { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
        insta::assert_snapshot!("restart_update_bad_signature", rendered);

        let fake = Arc::new(FakeUpdater::new(Check::Available("9.0.0".into())));
        let h = Harness::with_updater(&format!("SUDO_USERS = [{SUDO}]\n{UPDATE_URL}"), fake.clone()).await;
        restart(h.ctx.clone(), call(&h, SUDO, "restart", "update").await).await.unwrap();
        let [Sent::Send { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
        insta::assert_snapshot!("restart_update_owner_only", rendered);
        assert_eq!(fake.checks(), 0, "the core refused before the updater was asked");

        restart(h.ctx.clone(), call(&h, OWNER, "restart", "update").await).await.unwrap();
        let [.., Sent::Send { at: card, .. }] = &h.fake.take()[..] else { panic!() };
        let card = *card;
        let refused = press(&h, SUDO, card, "restart:update:9.0.0").await.unwrap_err();
        assert_eq!(refused.key(), "tg.press.not_yours");
        assert!(h.fake.take().is_empty(), "the card stays");
        assert!(fake.installed().is_empty());
        assert!(press(&h, OWNER, card, "restart:update:9.0.0").await.is_ok(), "and is still the owner's");
    }

    #[tokio::test]
    async fn yes_asks_for_a_restart_and_the_next_start_edits_the_notice_in_its_topic() {
        let h = Harness::new("").await;
        restart(h.ctx.clone(), call(&h, OWNER, "restart", "").await).await.unwrap();
        let [menu] = &h.fake.take()[..] else { panic!() };
        let (at, menu) = sent(menu);
        let at = *at;
        insta::assert_snapshot!("restart_confirm", menu);
        run(&h.ctx, restart_press, press(&h, OWNER, at, "restart:confirm").await.unwrap()).await;
        let [Sent::Answer { .. }, Sent::Delete(deleted), Sent::Send { at: notice, reply_to: Some(5), rendered }] =
            &h.fake.take()[..]
        else {
            panic!()
        };
        assert_eq!((deleted, rendered.text().as_str(), notice.chat), (&at, "⧉ Restarting…", CHAT));
        tokio::time::timeout(Duration::from_secs(1), h.ctx.stop.restarting()).await.unwrap();
        assert!(h.ctx.data.join("restart.json").is_file());

        notify_restarted(&h.ctx).await.unwrap();
        let [Sent::Edit { message, rendered }] = &h.fake.take()[..] else { panic!() };
        assert_eq!(message, notice);
        insta::assert_snapshot!("restart_done", rendered);
        assert!(!h.ctx.data.join("restart.json").exists());
        notify_restarted(&h.ctx).await.unwrap();
        assert!(h.fake.take().is_empty(), "no record, nothing to do");
    }

    #[tokio::test]
    async fn other_chats_with_tasks_hear_the_bot_restarted() {
        let h = Harness::new("").await;
        let other = ChatRef { chat: -200, thread: Some(3) };
        let record = Record { chat: CHAT, message: 9, chats: vec![other] };
        std::fs::create_dir_all(&h.ctx.data).unwrap();
        std::fs::write(h.ctx.data.join("restart.json"), serde_json::to_vec(&record).unwrap()).unwrap();
        notify_restarted(&h.ctx).await.unwrap();
        let [Sent::Edit { message, .. }, Sent::Send { at, reply_to: None, rendered }] = &h.fake.take()[..] else {
            panic!()
        };
        assert_eq!((message, at.chat), (&MessageRef { chat: CHAT, id: 9 }, other));
        insta::assert_snapshot!("restart_other", rendered);
    }

    #[tokio::test]
    async fn no_restarts_nothing() {
        let h = Harness::new("").await;
        restart(h.ctx.clone(), call(&h, OWNER, "restart", "").await).await.unwrap();
        let at = *sent(&h.fake.take()[0]).0;
        run(&h.ctx, restart_press, press(&h, OWNER, at, "restart:cancel").await.unwrap()).await;
        assert_eq!(h.fake.take()[1..], [Sent::Delete(at), Sent::Delete(MessageRef { chat: CHAT, id: 5 })]);
        assert!(!h.ctx.data.join("restart.json").exists());
    }

    #[tokio::test]
    async fn restartses_reloads_the_pool_after_confirming() {
        let h = Harness::new("").await;
        restart_sessions(h.ctx.clone(), call(&h, OWNER, "restartses", "").await).await.unwrap();
        let [menu] = &h.fake.take()[..] else { panic!() };
        let (at, menu) = sent(menu);
        let at = *at;
        insta::assert_snapshot!("restart_sessions_confirm", menu);
        run(&h.ctx, restart_sessions_press, press(&h, OWNER, at, "restartses:confirm").await.unwrap()).await;
        let [.., Sent::Send { at: notice, .. }, Sent::Edit { message, rendered }] = &h.fake.take()[..] else {
            panic!()
        };
        assert_eq!((message, rendered.text().as_str()), (notice, "⧉ User sessions restarted"));
        assert_eq!(h.sessions.0.load(Ordering::SeqCst), 1);
    }
}
