//! Tests unlocking a sealed session through PM prompts, and how unlock and settings waits there interact.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_engine::registry::Registry;
use rmlx_types::{
    Accept, ChatRef, DownloadJob, Downloaded, Downloader, EngineHint, Provider, Source, TaskCtx, TaskError, Uploader,
};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::client::transport::{Callback, Incoming, Message, MessageRef, Sent};
use crate::dispatch::callback::Menu;
use crate::dispatch::router::Router;
use crate::testing::{Harness, Hold, OWNER, flat, submit, user};
use crate::ui::prompt::run;

const GROUP: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: None };
const PM: ChatRef = ChatRef { chat: OWNER, thread: None };
const PASSPHRASE: &str = "correct horse battery";
const SESSION: &str = "1BVtsOK8Bu5-session-string";
const WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
struct Opens(Mutex<Vec<String>>);

impl Provider for Opens {
    fn id(&self) -> &str {
        "opens"
    }
}

#[async_trait]
impl Downloader for Opens {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let opened = match ctx.sessions.as_ref().unwrap().open(job.owner, ctx).await {
            Ok(Some(session)) => session.expose().to_owned(),
            Ok(None) => "none".into(),
            Err(TaskError::Failed { key, .. }) => key,
            Err(TaskError::Cancelled) => "cancelled".into(),
        };
        self.0.lock().unwrap().push(opened);
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }
}

async fn unlock(h: &Harness, opens: &Opens, message: i64, reply: Option<&str>) -> (String, Vec<Sent>) {
    let router = Router::new();
    submit(h, h.actor(OWNER).await, GROUP, message, "magnet:x").await;
    let mut sent = Vec::new();
    let prompt = loop {
        sent.extend(h.fake.take());
        if let Some(at) = sent.iter().find_map(|s| match s {
            Sent::Send { at, .. } if at.chat == PM => Some(*at),
            _ => None,
        }) {
            break at;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    let owner = h.actor(OWNER).await.user;
    while h.ctx.menus.press(PM.chat, prompt.id, owner, "prompt:px:0:0", h.ctx.clock.now()).is_err() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let incoming = match reply {
        Some(text) => {
            let at = MessageRef { chat: PM, id: 900 + message };
            Incoming::Message(Message { sender: Some(user(OWNER)), ..Message::new(at, text) })
        }
        None => {
            Incoming::Callback(Callback { id: 7, from: user(OWNER), message: prompt, data: "prompt:px:0:0".into() })
        }
    };
    if let Some(handled) = router.handle(&h.ctx, incoming).await {
        handled.await.unwrap();
    }
    let opened = loop {
        if let Some(opened) = opens.0.lock().unwrap().pop() {
            break opened;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    sent.extend(h.fake.take());
    assert!(!sent.iter().any(|s| matches!(s, Sent::Send { at, .. } if at.chat == GROUP)), "never asked in the group");
    (opened, sent)
}

async fn locked() -> (Harness, Arc<Opens>, CancellationToken, JoinHandle<()>) {
    let opens = Arc::new(Opens::default());
    let (mut downloaders, mut uploaders) = (Registry::new([]), Registry::new([]));
    downloaders.register(Arc::clone(&opens) as Arc<dyn Downloader>);
    uploaders.register(Arc::new(Hold) as Arc<dyn Uploader>);
    let h = Harness::with_providers("", downloaders, uploaders).await;
    let owner = h.actor(OWNER).await;
    h.ctx.core.seal_session(&owner, None, PASSPHRASE, SESSION).await.unwrap();
    assert!(h.ctx.core.lock_session(&owner));
    let stop = CancellationToken::new();
    let prompts = tokio::spawn({
        let (ctx, stop) = (Arc::clone(&h.ctx), stop.clone());
        let events = ctx.core.events();
        async move { run(&ctx, events, &stop).await }
    });
    (h, opens, stop, prompts)
}

#[tokio::test]
async fn a_locked_session_is_unlocked_in_pm_and_a_wrong_passphrase_or_cancel_fails_the_task() {
    let (h, opens, stop, prompts) = locked().await;
    let owner = h.actor(OWNER).await;
    let deleted = |sent: &[Sent], id| sent.iter().any(|s| matches!(s, Sent::Delete(m) if m.chat == PM && m.id == id));

    let (wrong, sent) = unlock(&h, &opens, 1, Some("correct horse batterY")).await;
    assert_eq!(wrong, "vault.modified");
    assert_eq!(h.ctx.tr(owner.user).await.get(&wrong, &[]), "Wrong passphrase, or the stored session was modified");
    assert!(deleted(&sent, 901), "the reply is deleted at once");

    let (cancelled, sent) = unlock(&h, &opens, 2, None).await;
    assert_eq!(cancelled, "vault.cancelled");
    assert!(!sent.iter().any(|s| matches!(s, Sent::Answer { alert: true, .. })), "Cancel raises no error: {sent:?}");

    submit(&h, owner, GROUP, 4, "magnet:x").await;
    let stale = loop {
        let pm = h.fake.take().into_iter().find_map(|s| match s {
            Sent::Send { at, .. } if at.chat == PM => Some(at),
            _ => None,
        });
        if let Some(at) = pm {
            break at;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    while h.ctx.menus.press(PM.chat, stale.id, owner.user, "prompt:px:0:0", h.ctx.clock.now()).is_err() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let task = h.ctx.core.list(&owner, None, true).await.unwrap().into_iter().map(|t| t.id).max().unwrap();
    h.ctx.core.cancel(&owner, None, task).await.unwrap();
    while opens.0.lock().unwrap().pop().is_none() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    let (opened, sent) = unlock(&h, &opens, 3, Some(PASSPHRASE)).await;
    assert_eq!(opened, SESSION);
    assert!(deleted(&sent, 903));
    stop.cancel();
    prompts.await.unwrap();
}

async fn press_edit(h: &Harness, router: &Router) -> JoinHandle<()> {
    let menu = MessageRef { chat: PM, id: 50 };
    let owner = Some(h.actor(OWNER).await.user);
    h.ctx.menus.open(PM.chat, menu.id, Menu { area: "userset", owner, expires: h.ctx.clock.now() + WAIT });
    let edit = Callback { id: 8, from: user(OWNER), message: menu, data: "userset:set:LEECH_PREFIX".into() };
    router.handle(&h.ctx, Incoming::Callback(edit)).await.unwrap()
}

async fn prompt(h: &Harness) -> Vec<Sent> {
    let owner = h.actor(OWNER).await.user;
    let mut sent = Vec::new();
    let at = loop {
        sent.extend(h.fake.take());
        if let Some(at) = sent.iter().find_map(|s| match s {
            Sent::Send { at, .. } if at.chat == PM => Some(*at),
            _ => None,
        }) {
            break at;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    while h.ctx.menus.press(PM.chat, at.id, owner, "prompt:px:0:0", h.ctx.clock.now()).is_err() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    sent
}

async fn answer(h: &Harness, router: &Router, opens: &Opens, id: i64) -> String {
    let text = Message { sender: Some(user(OWNER)), ..Message::new(MessageRef { chat: PM, id }, PASSPHRASE) };
    assert!(router.handle(&h.ctx, Incoming::Message(text)).await.is_none());
    loop {
        if let Some(opened) = opens.0.lock().unwrap().pop() {
            break opened;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn an_unlock_ends_a_settings_wait_in_pm_and_takes_the_next_text() {
    let (h, opens, stop, prompts) = locked().await;
    let (router, owner) = (Router::new(), h.actor(OWNER).await);
    let editing = press_edit(&h, &router).await;
    while !h
        .fake
        .take()
        .iter()
        .any(|s| matches!(s, Sent::Edit { rendered, .. } if flat(&rendered.text()).contains("Time left")))
    {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    submit(&h, owner, GROUP, 1, "magnet:x").await;
    let mut sent = prompt(&h).await;
    tokio::time::timeout(Duration::from_secs(5), editing).await.expect("the settings wait ended").unwrap();
    sent.extend(h.fake.take());
    let last = sent.into_iter().rev().find_map(|s| match s {
        Sent::Edit { message, rendered } if message.id == 50 => Some(rendered.text()),
        _ => None,
    });
    assert!(last.is_some_and(|page| !flat(&page).contains("Time left")), "the key's page is drawn again");

    assert_eq!(answer(&h, &router, &opens, 901).await, SESSION);
    assert!(h.fake.take().iter().any(|s| matches!(s, Sent::Delete(m) if m.chat == PM && m.id == 901)));
    let prefix = h.ctx.core.user_settings(&owner, None).await.unwrap().into_iter().find(|v| v.key == "LEECH_PREFIX");
    assert!(!prefix.unwrap().own, "the passphrase isn't stored as the setting");
    stop.cancel();
    prompts.await.unwrap();
}

#[tokio::test]
async fn edit_in_pm_while_an_unlock_waits_is_refused_and_the_unlock_goes_on() {
    let (h, opens, stop, prompts) = locked().await;
    let (router, owner) = (Router::new(), h.actor(OWNER).await);
    submit(&h, owner, GROUP, 1, "magnet:x").await;
    prompt(&h).await;
    tokio::time::timeout(Duration::from_secs(5), press_edit(&h, &router).await).await.unwrap().unwrap();
    let sent = h.fake.take();
    assert!(
        sent.iter().any(|s| matches!(s, Sent::Answer { rendered, alert: true, .. }
            if rendered.text() == "Answer the bot's question about your passphrase first.")),
        "{sent:?}"
    );
    assert!(!sent.iter().any(|s| matches!(s, Sent::Edit { message, .. } if message.chat == PM)), "no prompt page");

    assert_eq!(answer(&h, &router, &opens, 902).await, SESSION);
    stop.cancel();
    prompts.await.unwrap();
}
