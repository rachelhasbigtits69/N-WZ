//! Tests the selector's buttons for private and group chats, Done, and the case without a base URL.

use std::sync::Arc;

use rmlx_engine::core::CoreError;
use rmlx_engine::registry::Registry;
use rmlx_testkit::FakeTorrent;
use rmlx_types::{
    Actor, ChatRef, Destination, Downloader, EngineHint, Event, Origin, Prompt, PromptId, Source, State, TaskId,
    TaskOptions, TaskSpec, Uploader,
};
use tokio_util::sync::CancellationToken;

use crate::client::transport::{MessageRef, Sent};
use crate::commands::tasks::select::sel_press;
use crate::dispatch::handler::HandlerError;
use crate::testing::{Harness, Hold, OWNER, press, sent};
use crate::ui::prompt;
use crate::ui::render::{Action, Rendered};

const PM: ChatRef = ChatRef { chat: 505, thread: None };
const GROUP: ChatRef = ChatRef { chat: -100, thread: Some(7) };
const TOTAL: u64 = 3 * 3 * 1024;

async fn harness(config: &str) -> Harness {
    let (mut downloaders, mut uploaders) = (Registry::new([]), Registry::new([]));
    downloaders.register(Arc::new(FakeTorrent::default()) as Arc<dyn Downloader>);
    uploaders.register(Arc::new(Hold) as Arc<dyn Uploader>);
    Harness::with_providers(config, downloaders, uploaders).await
}

fn prompts(h: &Harness, stop: &CancellationToken) -> tokio::task::JoinHandle<()> {
    let (ctx, stop) = (Arc::clone(&h.ctx), stop.clone());
    let events = ctx.core.events();
    tokio::spawn(async move { prompt::run(&ctx, events, &stop).await })
}

async fn shown(config: &str, chat: ChatRef) -> (Harness, Selection) {
    let h = harness(config).await;
    let stop = CancellationToken::new();
    prompts(&h, &stop);
    let mut events = h.ctx.core.events();
    let owner = h.actor(OWNER).await;
    let task = submit(&h, &owner, chat).await;
    let prompt = loop {
        if let Event::Prompt { id, prompt: Prompt::SelectFiles(_), .. } = *events.recv().await.unwrap() {
            break id;
        }
    };
    let (at, rendered) = loop {
        if let Some(found) = h.fake.take().into_iter().find(|s| matches!(s, Sent::Send { .. })) {
            break (*sent(&found).0, sent(&found).1.clone());
        }
        tokio::task::yield_now().await;
    };
    (h, Selection { task, prompt, at, rendered, stop })
}

async fn submit(h: &Harness, owner: &Actor, chat: ChatRef) -> TaskId {
    let spec = TaskSpec {
        owner: owner.user,
        origin: Origin::Telegram { chat, message: 5 },
        source: Source::Magnet("magnet:select".into()),
        engine: EngineHint::Auto,
        opts: TaskOptions { select: true, name: Some("task-5.bin".into()), ..TaskOptions::default() },
        dest: Destination::leech(),
    };
    let id = h.ctx.core.submit(owner, Some(chat), spec).await.unwrap();
    while h.ctx.core.task(id).is_some_and(|t| t.state == State::QueuedDownload) {
        tokio::task::yield_now().await;
    }
    id
}

struct Selection {
    task: TaskId,
    prompt: PromptId,
    at: MessageRef,
    rendered: Rendered,
    stop: CancellationToken,
}

impl Drop for Selection {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn masked(s: &Selection) -> String {
    s.rendered
        .to_string()
        .replace(&format!("prompt={}", s.prompt.0), "prompt=<pid>")
        .replace(&format!("start=sel{}", s.prompt.0), "start=sel<pid>")
        .replace(&format!("sel:all:{}", s.prompt.0), "sel:all:<pid>")
        .replace(&format!("sel:cancel:{}", s.task.0), "sel:cancel:<task>")
}

fn done(s: &Selection) -> String {
    s.rendered
        .keyboard()
        .iter()
        .flatten()
        .find_map(|b| match &b.action {
            Action::Callback(data) if data.action() == "all" => Some(data.to_string()),
            _ => None,
        })
        .unwrap()
}

#[tokio::test]
async fn a_private_https_chat_gets_a_webapp_button() {
    let (_, s) = shown("BASE_URL = \"https://rmlx.example\"", PM).await;
    insta::assert_snapshot!("select_private_https", masked(&s));
}

#[tokio::test]
async fn a_private_http_chat_gets_a_link_with_the_secret() {
    let (_, s) = shown("BASE_URL = \"http://rmlx.example\"", PM).await;
    let text = s.rendered.to_string();
    let secret = text.split("key=").nth(1).and_then(|rest| rest.split(']').next()).unwrap_or_default();
    assert_eq!(secret.len(), 22, "the 128-bit link secret, URL-safe base64");
    insta::assert_snapshot!("select_private_http", masked(&s).replace(secret, "<key>"));
}

#[tokio::test]
async fn a_group_gets_a_start_link_without_the_secret() {
    let (_, s) = shown("BASE_URL = \"https://rmlx.example\"", GROUP).await;
    let text = masked(&s);
    assert!(text.contains("https://t.me/rmlx_bot?start=sel<pid>"));
    assert!(!text.contains("key="), "no secret where a group can see it");
    insta::assert_snapshot!("select_group", text);
}

#[tokio::test]
async fn done_selecting_answers_every_file_and_the_message_goes() {
    let (h, s) = shown("BASE_URL = \"https://rmlx.example\"", GROUP).await;
    let done = done(&s);
    let refused = sel_press(Arc::clone(&h.ctx), press(&h, 555, s.at, &done).await.unwrap()).await;
    assert!(
        matches!(&refused, Err(HandlerError::Core(CoreError::Refused(r))) if r.key == "tg_select.not_yours"),
        "{refused:?}"
    );
    sel_press(Arc::clone(&h.ctx), press(&h, OWNER, s.at, &done).await.unwrap()).await.unwrap();
    while !h.fake.take().into_iter().any(|sent| matches!(sent, Sent::Delete(at) if at == s.at)) {
        tokio::task::yield_now().await;
    }
    while h.ctx.core.task(s.task).is_some_and(|t| t.progress.total != TOTAL) {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn without_a_base_url_every_file_downloads_and_the_reason_is_told() {
    let h = harness("").await;
    let stop = CancellationToken::new();
    let running = prompts(&h, &stop);
    let owner = h.actor(OWNER).await;
    let task = submit(&h, &owner, GROUP).await;
    while h.ctx.core.task(task).is_some_and(|t| t.progress.total != TOTAL) {
        tokio::task::yield_now().await;
    }
    let done = h.fake.take();
    let told: Vec<String> = done.iter().filter(|s| matches!(s, Sent::Send { .. })).map(|s| sent(s).1.text()).collect();
    assert_eq!(told, ["The list of files can't be opened now. The bot's owner has to set BASE_URL."]);
    stop.cancel();
    running.await.unwrap();
}
