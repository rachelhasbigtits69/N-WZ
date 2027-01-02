//! `/broadcast`, with editing and deleting of sent copies, remembered in memory only, the oldest forgotten.
//! `broadcast`: reads flags and replied message; `send`, `change`, `remove`: deliver, edit, delete; `flood`: one retry
//! after Telegram's wait; `delivered`, `id_row`, `reached`, `usage`: build the report texts.

use std::collections::VecDeque;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rmlx_types::ChatRef;
use tracing::warn;

use crate::client::transport::{MessageRef, TransportError};
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError};
use crate::settings::suffix;
use crate::ui::format::time;
use crate::ui::render::{Rendered, Tr};

static SENT: Mutex<VecDeque<Broadcast>> = Mutex::new(VecDeque::new());
const KEPT: usize = 32;
const PROGRESS: Duration = Duration::from_secs(10);

type Counts = [usize; 4];

#[derive(Debug, Clone)]
struct Broadcast {
    id: String,
    forwarded: bool,
    copies: Vec<MessageRef>,
}

fn sent() -> MutexGuard<'static, VecDeque<Broadcast>> {
    SENT.lock().unwrap_or_else(PoisonError::into_inner)
}

fn keep(broadcast: Broadcast) {
    let mut sent = sent();
    if sent.len() == KEPT {
        sent.pop_front();
    }
    sent.push_back(broadcast);
}

async fn flood<T, F: Future<Output = Result<T, TransportError>>>(
    mut call: impl FnMut() -> F,
) -> Result<T, TransportError> {
    match call().await {
        Err(TransportError::Flood(wait)) => {
            tokio::time::sleep(wait).await;
            call().await
        }
        done => done,
    }
}

fn tr_key(tr: &Tr, key: &str) -> String {
    tr.get(&format!("tg_admin.bc.{key}"), &[])
}

fn count(tr: &Tr, key: &str, done: usize, total: usize) -> String {
    tr.get(&format!("tg_admin.bc.{key}"), &[("done", &done.to_string()), ("total", &total.to_string())])
}

fn delivered(
    tr: &Tr,
    title: Rendered,
    [done, blocked, gone, failed]: Counts,
    total: usize,
    id: Option<&str>,
) -> Rendered {
    let rows = [("blocked", blocked), ("gone", gone), ("failed", failed)];
    let rows = rows.map(|(key, n)| (tr_key(tr, key), n.to_string().into()));
    title.note(count(tr, "reached", done, total)).fields(rows.into_iter().chain(id.map(|id| id_row(tr, id))))
}

fn id_row(tr: &Tr, id: &str) -> (String, Rendered) {
    (tr_key(tr, "id"), Rendered::new().code(id))
}

fn working(tr: &Tr, key: &str) -> Rendered {
    Rendered::title(tr_key(tr, "title")).about(tr_key(tr, key))
}

fn usage(ctx: &Ctx, call: &Call) -> Rendered {
    let t = |key: &str| tr_key(&call.tr, &format!("usage.{key}"));
    Rendered::title(tr_key(&call.tr, "title"))
        .about(t("about"))
        .note(t("note"))
        .example(format!("/{}{}", call.name, suffix(ctx)))
        .fields(
            ["forward", "quiet", "edit", "delete", "limits"]
                .map(|key| (t(&format!("{key}.label")), t(&format!("{key}.text")))),
        )
}

pub fn broadcast(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let (mut id, mut forward, mut quiet, mut delete, mut edit) = (None, false, false, false, false);
        for word in call.args.split_whitespace() {
            match word {
                "-f" | "-forward" => forward = true,
                "-q" | "-quiet" => quiet = true,
                "-d" | "-delete" => delete = true,
                "-e" | "-edit" => edit = true,
                word if !word.starts_with('-') => id = Some(word),
                _ => {}
            }
        }
        let tr = &call.tr;
        let found = id.map(|id| sent().iter().find(|b| b.id == id).cloned());
        if found.as_ref().is_some_and(Option::is_none) {
            let unknown = Rendered::title(tr_key(tr, "unknown")).note(tr_key(tr, "unknown_note"));
            ctx.reply(&call.message, &unknown).await?;
            return Ok(());
        }
        let reply = call.message.reply.as_deref().map(|r| r.at);
        match (found.flatten(), reply) {
            (Some(found), _) if delete => remove(&ctx, &call, &found).await,
            (Some(found), Some(from)) if edit => change(&ctx, &call, &found, from).await,
            (_, Some(from)) => send(&ctx, &call, from, forward, quiet).await,
            _ => {
                ctx.reply(&call.message, &usage(&ctx, &call)).await?;
                Ok(())
            }
        }
    })
}

async fn send(ctx: &Ctx, call: &Call, from: MessageRef, forward: bool, quiet: bool) -> Result<(), HandlerError> {
    let (core, tr) = (&ctx.core, &call.tr);
    let users = core.pm_users(&call.actor, Some(call.message.at.chat)).await?;
    let started = ctx.clock.now();
    let mut shown = started;
    let (mut counts, total) = ([0; 4], users.len());
    let sending = |counts| delivered(tr, working(tr, "sending"), counts, total, None);
    let status = ctx.reply(&call.message, &sending(counts)).await?;
    let mut copies = Vec::new();
    for (user, telegram) in users {
        let to = ChatRef { chat: telegram, thread: None };
        let slot = match flood(|| ctx.transport.copy(from, to, forward, quiet)).await {
            Ok(copy) => {
                copies.push(copy);
                0
            }
            Err(e @ (TransportError::Blocked | TransportError::Deactivated)) => {
                if let Err(e) = core.forget_pm(user).await {
                    warn!(error = %e, "forget a PM user");
                }
                if e == TransportError::Blocked { 1 } else { 2 }
            }
            Err(e) => {
                warn!(error = %e, telegram, "broadcast");
                3
            }
        };
        counts[slot] += 1;
        let now = ctx.clock.now();
        if now.duration_since(shown).unwrap_or_default() >= PROGRESS {
            if let Err(e) = ctx.transport.edit(status, &sending(counts)).await {
                warn!(error = %e, "broadcast progress");
            }
            shown = now;
        }
    }
    let id = format!("{:010x}", RandomState::new().hash_one(()) >> 24);
    keep(Broadcast { id: id.clone(), forwarded: forward, copies });
    let elapsed = time(ctx.clock.now().duration_since(started).unwrap_or_default().as_secs());
    let title = Rendered::title(tr_key(tr, "sent")).about(elapsed);
    ctx.transport.edit(status, &delivered(tr, title, counts, total, Some(&id))).await?;
    Ok(())
}

async fn change(ctx: &Ctx, call: &Call, found: &Broadcast, from: MessageRef) -> Result<(), HandlerError> {
    let tr = &call.tr;
    let wait = ctx.reply(&call.message, &working(tr, "editing")).await?;
    if found.forwarded {
        let forwarded = Rendered::title(tr_key(tr, "forwarded")).note(tr_key(tr, "forwarded_note"));
        ctx.transport.edit(wait, &forwarded).await?;
        return Ok(());
    }
    let mut done = 0;
    for &copy in &found.copies {
        match flood(|| ctx.transport.copy_onto(from, copy)).await {
            Ok(()) => done += 1,
            Err(e) => warn!(error = %e, "edit a broadcast"),
        }
    }
    reached(ctx, call, wait, found, ["edited", "changed"], done).await
}

async fn remove(ctx: &Ctx, call: &Call, found: &Broadcast) -> Result<(), HandlerError> {
    let wait = ctx.reply(&call.message, &working(&call.tr, "deleting")).await?;
    let mut done = 0;
    for &copy in &found.copies {
        match flood(|| ctx.transport.delete(copy)).await {
            Ok(()) => done += 1,
            Err(e) => warn!(error = %e, "delete a broadcast"),
        }
    }
    reached(ctx, call, wait, found, ["deleted", "removed"], done).await
}

async fn reached(
    ctx: &Ctx,
    call: &Call,
    wait: MessageRef,
    found: &Broadcast,
    [title, line]: [&str; 2],
    done: usize,
) -> Result<(), HandlerError> {
    let tr = &call.tr;
    let r = Rendered::title(tr_key(tr, title)).note(count(tr, line, done, found.copies.len()));
    ctx.transport.edit(wait, &r.fields([id_row(tr, &found.id)])).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rmlx_types::ChatRef;

    use crate::client::transport::{Message, MessageRef, Sent, Transport, TransportError};
    use crate::dispatch::handler::Call;
    use crate::testing::{Harness, OWNER};
    use crate::ui::render::Rendered;

    const PM: ChatRef = ChatRef { chat: OWNER, thread: None };

    async fn bc(h: &Harness, args: &str, reply: Option<i64>) -> Vec<Sent> {
        let actor = h.actor(OWNER).await;
        let mut message = Message::new(MessageRef { chat: PM, id: 50 }, format!("/bc {args}"));
        if let Some(id) = reply {
            message.reply = h.fake.messages(OWNER, &[id]).await.unwrap()[0].clone().map(Box::new);
        }
        let call = Call { actor, role: None, message, name: "bc", args: args.into(), tr: h.ctx.tr(actor.user).await };
        super::broadcast(h.ctx.clone(), call).await.unwrap();
        h.fake.take()
    }

    fn post(h: &Harness, id: i64, text: &str) {
        h.fake.add_message(Message::new(MessageRef { chat: PM, id }, text));
    }

    fn last(sent: &[Sent]) -> &Rendered {
        let Some(Sent::Edit { rendered, .. } | Sent::Send { rendered, .. }) = sent.last() else { panic!("{sent:?}") };
        rendered
    }

    fn last_text(sent: &[Sent]) -> String {
        last(sent).text()
    }

    fn id_of(text: &str) -> String {
        text.rsplit(' ').next().unwrap().to_owned()
    }

    async fn pm(h: &Harness, ids: &[i64]) {
        for &id in ids {
            h.ctx.core.remember_pm(h.actor(id).await.user).await.unwrap();
        }
    }

    async fn reached(h: &Harness) -> Vec<i64> {
        let owner = h.actor(OWNER).await;
        h.ctx.core.pm_users(&owner, None).await.unwrap().into_iter().map(|(_, t)| t).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn blocked_and_deleted_users_are_forgotten_and_a_flood_wait_is_honoured() {
        let h = Harness::new("").await;
        pm(&h, &[301, 302, 303, 304]).await;
        h.fake.fail(302, TransportError::Blocked);
        h.fake.fail(303, TransportError::Deactivated);
        h.fake.fail(304, TransportError::Flood(Duration::from_secs(30)));
        post(&h, 3, "news");
        let start = tokio::time::Instant::now();
        let sent = bc(&h, "-q", Some(3)).await;
        assert!(start.elapsed() >= Duration::from_secs(30));
        let [Sent::Send { .. }, Sent::Copy { at, forward: false, silent: true, .. }, Sent::Edit { rendered, .. }] =
            &sent[..]
        else {
            panic!("{sent:?}")
        };
        assert_eq!(at.chat.chat, 301);
        let id = id_of(&rendered.text());
        insta::assert_snapshot!("broadcast_sent", rendered.to_string().replace(&id, "<id>"));
        let mut left = reached(&h).await;
        left.sort_unstable();
        assert_eq!(left, [301, 304]);
    }

    #[tokio::test]
    async fn edit_and_delete_reach_every_copy() {
        let h = Harness::new("").await;
        pm(&h, &[301, 302]).await;
        post(&h, 3, "news");
        let sent = bc(&h, "", Some(3)).await;
        let copies: Vec<MessageRef> =
            sent.iter().filter_map(|s| if let Sent::Copy { at, .. } = s { Some(*at) } else { None }).collect();
        assert_eq!(copies.len(), 2);
        let id = id_of(&last_text(&sent));

        post(&h, 4, "news, corrected");
        let sent = bc(&h, &format!("-e {id}"), Some(4)).await;
        let onto: Vec<MessageRef> =
            sent.iter().filter_map(|s| if let Sent::CopyOnto { onto, .. } = s { Some(*onto) } else { None }).collect();
        assert_eq!(onto, copies);
        let Some(Sent::Send { rendered: editing, .. }) = sent.first() else { panic!("{sent:?}") };
        insta::assert_snapshot!("broadcast_editing", editing);
        insta::assert_snapshot!("broadcast_edited", last(&sent).to_string().replace(&id, "<id>"));
        assert_eq!(
            h.fake.messages(copies[0].chat.chat, &[copies[0].id]).await.unwrap()[0].as_ref().unwrap().text,
            "news, corrected"
        );

        let sent = bc(&h, &format!("{id} -d"), None).await;
        let gone: Vec<MessageRef> =
            sent.iter().filter_map(|s| if let Sent::Delete(m) = s { Some(*m) } else { None }).collect();
        assert_eq!(gone, copies);
        assert!(last_text(&sent).starts_with("⧉ Broadcast deleted\nMessages deleted: 2 of 2"));
    }

    #[tokio::test]
    async fn an_unknown_id_a_forwarded_edit_and_no_reply_get_wzml_xs_answers() {
        let h = Harness::new("").await;
        pm(&h, &[301]).await;
        post(&h, 3, "news");
        let sent = bc(&h, "nope -d", None).await;
        assert!(last_text(&sent).starts_with("⧉ The bot doesn't know this broadcast\n"));
        let id = id_of(&last_text(&bc(&h, "-f", Some(3)).await));
        let sent = bc(&h, &format!("{id} -e"), Some(3)).await;
        assert!(last_text(&sent).starts_with("⧉ Forwarded messages can't be edited\n"));
        let [Sent::Send { rendered, .. }] = &bc(&h, "", None).await[..] else { panic!() };
        insta::assert_snapshot!("broadcast_usage", rendered);
    }
}
