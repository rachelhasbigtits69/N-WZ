//! Tests that a selection resumes under the size limit, cancels over it, and Done skips the wait.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_engine::core::CoreError;
use rmlx_engine::registry::Registry;
use rmlx_types::{
    Accept, Answer, DownloadJob, Downloaded, Downloader, EngineHint, Event, Prompt, PromptFile, Provider, Source,
    TaskCtx, TaskError, TaskId, TorrentControl, TorrentStats,
};
use tokio_util::sync::CancellationToken;

use super::{sel_press, select};
use crate::client::transport::Sent;
use crate::dispatch::handler::HandlerError;
use crate::testing::{CHAT, Harness, OWNER, call, press, sent, submit};
use crate::ui::prompt;
use crate::ui::render::Action;

const USER: i64 = 303;
const OTHER: i64 = 404;
const GIB: u64 = 1 << 30;
const SIZES: [u64; 2] = [GIB, 2 * GIB];
const CONFIG: &str = "BASE_URL = \"https://rmlx.example\"";

#[derive(Debug, Default)]
struct Torrent {
    resumed: AtomicUsize,
}

impl Provider for Torrent {
    fn id(&self) -> &str {
        "torrent"
    }
}

#[async_trait]
impl Downloader for Torrent {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, _: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        ctx.progress.set_total(SIZES[0]);
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }

    fn torrent(&self) -> Option<&dyn TorrentControl> {
        Some(self)
    }
}

#[async_trait]
impl TorrentControl for Torrent {
    async fn stats(&self, _: &TaskCtx) -> Result<TorrentStats, TaskError> {
        Ok(TorrentStats::default())
    }
    async fn pause(&self, _: &TaskCtx) -> Result<(), TaskError> {
        Ok(())
    }
    async fn resume(&self, _: &TaskCtx) -> Result<(), TaskError> {
        self.resumed.fetch_add(1, SeqCst);
        Ok(())
    }
    async fn files(&self, _: &TaskCtx) -> Result<Vec<PromptFile>, TaskError> {
        Ok(SIZES.iter().enumerate().map(|(i, &size)| PromptFile { path: format!("{i}.bin").into(), size }).collect())
    }
    async fn select(&self, ctx: &TaskCtx, wanted: &[usize]) -> Result<(), TaskError> {
        ctx.progress.set_total(wanted.iter().map(|&i| SIZES[i]).sum());
        Ok(())
    }
}

async fn torrent_harness(config: &str) -> (Harness, Arc<Torrent>) {
    let torrent = Arc::new(Torrent::default());
    let mut downloaders = Registry::new([]);
    downloaders.register(Arc::clone(&torrent) as Arc<dyn Downloader>);
    (Harness::with_providers(config, downloaders, Registry::new([])).await, torrent)
}

fn prompts(h: &Harness, stop: &CancellationToken) -> tokio::task::JoinHandle<()> {
    let (ctx, stop) = (Arc::clone(&h.ctx), stop.clone());
    let events = ctx.core.events();
    tokio::spawn(async move { prompt::run(&ctx, events, &stop).await })
}

async fn sel(h: &Harness, from: i64, id: TaskId, picked: Vec<usize>) -> Vec<String> {
    let mut events = h.ctx.core.events();
    let actor = h.actor(from).await;
    let run = tokio::spawn(select(Arc::clone(&h.ctx), call(h, from, "sel", &id.0.to_string()).await));
    loop {
        if let Event::Prompt { id: prompt, prompt: Prompt::SelectFiles(_), .. } = &*events.recv().await.unwrap() {
            h.ctx.core.answer(&actor, Some(CHAT), *prompt, Answer::Selected(picked)).await.unwrap();
            break;
        }
    }
    run.await.unwrap().unwrap();
    h.fake.take().iter().filter(|s| matches!(s, Sent::Send { .. })).map(|s| sent(s).1.text()).collect()
}

#[tokio::test]
async fn a_choice_under_the_limit_resumes_and_one_over_it_cancels() {
    let (h, torrent) = torrent_harness("TORRENT_LIMIT = 2.5\nBASE_URL = \"https://rmlx.example\"").await;
    let owner = h.actor(OWNER).await;
    for user in [USER, OTHER] {
        h.ctx.core.authorize_user(&owner, None, h.actor(user).await.user).await.unwrap();
    }
    let id = submit(&h, h.actor(USER).await, CHAT, 1, "magnet:t").await;

    let refused = select(Arc::clone(&h.ctx), call(&h, OTHER, "sel", &id.0.to_string()).await).await;
    assert!(
        matches!(&refused, Err(HandlerError::Core(CoreError::Refused(r))) if r.key == "tg_select.not_yours"),
        "{refused:?}"
    );

    let stop = CancellationToken::new();
    let running = prompts(&h, &stop);
    sel(&h, USER, id, vec![1]).await;
    assert_eq!(torrent.resumed.load(SeqCst), 1);
    assert!(h.ctx.core.task(id).is_some_and(|t| !t.state.is_terminal()));

    let said = sel(&h, USER, id, vec![0, 1]).await;
    assert_eq!(torrent.resumed.load(SeqCst), 1, "not resumed over the limit");
    assert!(said.iter().any(|t| t.contains("Torrent limit: 2.5 GB") && t.contains("User")), "{said:?}");
    while h.ctx.core.task(id).is_some() {
        tokio::task::yield_now().await;
    }
    stop.cancel();
    running.await.unwrap();
}

#[tokio::test]
async fn done_selecting_resumes_the_task_without_waiting_for_the_timeout() {
    let (h, torrent) = torrent_harness(CONFIG).await;
    let owner = h.actor(OWNER).await;
    for user in [USER, OTHER] {
        h.ctx.core.authorize_user(&owner, None, h.actor(user).await.user).await.unwrap();
    }
    let id = submit(&h, h.actor(USER).await, CHAT, 1, "magnet:t").await;
    let stop = CancellationToken::new();
    let running = prompts(&h, &stop);
    let mut events = h.ctx.core.events();
    let run = tokio::spawn(select(Arc::clone(&h.ctx), call(&h, USER, "sel", &id.0.to_string()).await));
    while !matches!(&*events.recv().await.unwrap(), Event::Prompt { prompt: Prompt::SelectFiles(_), .. }) {}
    let (at, rendered) = loop {
        if let Some(found) = h.fake.take().into_iter().find(|s| matches!(s, Sent::Send { .. })) {
            break (*sent(&found).0, sent(&found).1.clone());
        }
        tokio::task::yield_now().await;
    };
    let done = rendered
        .keyboard()
        .iter()
        .flatten()
        .find_map(|b| match &b.action {
            Action::Callback(data) if data.action() == "all" || data.action() == "done" => Some(data.to_string()),
            _ => None,
        })
        .unwrap();

    let refused = sel_press(Arc::clone(&h.ctx), press(&h, OTHER, at, &done).await.unwrap()).await;
    assert!(
        matches!(&refused, Err(HandlerError::Core(CoreError::Refused(r))) if r.key == "tg_select.not_yours"),
        "{refused:?}"
    );
    assert_eq!(torrent.resumed.load(SeqCst), 0);

    sel_press(Arc::clone(&h.ctx), press(&h, USER, at, &done).await.unwrap()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), run).await.unwrap().unwrap().unwrap();
    assert_eq!(torrent.resumed.load(SeqCst), 1);
    stop.cancel();
    running.await.unwrap();
}
