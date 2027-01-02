//! Task-end messages Telegram refuses for a while, each kept in `unsent/` until it's sent, so a restart doesn't lose it.
//! `send`: sends one; when Telegram asks to wait longer than the client does by itself, or can't be reached, it answers
//! with that error at once, so other tasks' messages go on, and sends it after the wait; `send_or`: the same with
//! another text for later; `resume`: sends what the last run left; `again`: how long to wait after an error, giving up
//! on failures after a day.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, SystemTime};

use rmlx_types::ChatRef;
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::client::transport::{MessageRef, Transport, TransportError};
use crate::dispatch::handler::Ctx;
use crate::ui::render::Rendered;

const FOLDER: &str = "unsent";
const RETRY: Duration = Duration::from_secs(60);
const LIFE: Duration = Duration::from_secs(86_400);

#[derive(Debug, Serialize, Deserialize)]
struct Unsent {
    to: ChatRef,
    reply_to: Option<i64>,
    rendered: Rendered,
    since: SystemTime,
}

pub(super) async fn send(
    ctx: &Ctx,
    to: ChatRef,
    reply_to: Option<i64>,
    rendered: &Rendered,
) -> Result<MessageRef, TransportError> {
    send_or(ctx, to, reply_to, rendered, rendered).await
}

pub(super) async fn send_or(
    ctx: &Ctx,
    to: ChatRef,
    reply_to: Option<i64>,
    rendered: &Rendered,
    later: &Rendered,
) -> Result<MessageRef, TransportError> {
    let unsent = Unsent { to, reply_to, rendered: later.clone(), since: SystemTime::now() };
    let file = keep(&ctx.data.join(FOLDER), &unsent).await;
    let sent = ctx.transport.send(to, reply_to, rendered).await;
    match again(&sent, unsent.since) {
        Some(wait) => drop(tokio::spawn(retry(Arc::clone(&ctx.transport), file, unsent, wait))),
        None => forget(&file).await,
    }
    sent
}

pub(super) async fn resume(ctx: &Ctx) {
    let mut left = Vec::new();
    if let Ok(mut entries) = tokio::fs::read_dir(ctx.data.join(FOLDER)).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            left.push(entry.path());
        }
    }
    left.sort();
    let transport = Arc::clone(&ctx.transport);
    tokio::spawn(async move {
        for file in left {
            let read = tokio::fs::read(&file).await.map(|json| serde_json::from_slice::<Unsent>(&json));
            let Ok(Ok(unsent)) = read else {
                warn!(file = %file.display(), "an unsent message can't be read");
                forget(&file).await;
                continue;
            };
            let sent = transport.send(unsent.to, unsent.reply_to, &unsent.rendered).await;
            match again(&sent, unsent.since) {
                Some(wait) => drop(tokio::spawn(retry(Arc::clone(&transport), file, unsent, wait))),
                None => forget(&file).await,
            }
        }
    });
}

async fn retry(transport: Arc<dyn Transport>, file: PathBuf, unsent: Unsent, mut wait: Duration) {
    loop {
        tokio::time::sleep(wait).await;
        let sent = transport.send(unsent.to, unsent.reply_to, &unsent.rendered).await;
        match again(&sent, unsent.since) {
            Some(longer) => wait = longer,
            None => {
                if let Err(error) = sent {
                    warn!(%error, "a task's message wasn't sent after the wait");
                }
                return forget(&file).await;
            }
        }
    }
}

fn again(sent: &Result<MessageRef, TransportError>, since: SystemTime) -> Option<Duration> {
    match sent {
        Err(TransportError::Flood(wait)) => Some(*wait),
        Err(TransportError::Failed(_)) if since.elapsed().is_ok_and(|age| age < LIFE) => Some(RETRY),
        _ => None,
    }
}

async fn keep(folder: &Path, unsent: &Unsent) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let millis = unsent.since.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis();
    let file = folder.join(format!("{millis:015}-{:06}.json", NEXT.fetch_add(1, Relaxed)));
    let written = async {
        let json = serde_json::to_vec(unsent).map_err(std::io::Error::other)?;
        tokio::fs::create_dir_all(folder).await?;
        tokio::fs::write(&file, json).await
    };
    if let Err(error) = written.await {
        warn!(%error, "a task's message would be lost by a restart");
    }
    file
}

async fn forget(file: &Path) {
    if let Err(error) = tokio::fs::remove_file(file).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        warn!(%error, file = %file.display(), "a sent message's record wasn't removed");
    }
}
