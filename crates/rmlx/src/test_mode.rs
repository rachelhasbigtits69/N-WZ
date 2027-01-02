//! Test-only commands behind the `test-mode` feature. `TestTask`, `task`: run one task through the real downloaders
//! with `Keep` as uploader; `mint`: an API token; `file`: stores a bot file; `panic`, `frontend`: panic and restart
//! tests.

use std::future::pending;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use async_trait::async_trait;
use rmlx_engine::args;
use rmlx_engine::core::Core;
use rmlx_engine::registry::Registry;
use rmlx_frontend_telegram::client::transport::{FakeTransport, Incoming, Me, TransportError};
use rmlx_frontend_telegram::dispatch::handler::Sessions;
use rmlx_frontend_telegram::{Frontend, Parts};
use rmlx_store::{Identity, Store};
use rmlx_types::{
    Accept, Actor, Answer, Destination, Downloader, EngineHint, Event, Link, LinkKind, OptionValue, Origin, Prompt,
    Provider, Surface, TaskCtx, TaskError, TaskSpec, TokenScope, UploadJob, Uploaded, Uploader, UserId,
};
use tokio::sync::mpsc;
use tracing::info;

const OUTPUT: &str = "output";
const USAGE: &str =
    r#"usage: rmlx test-task <link> [--engine <id>] [--args "<flags>"] [--select <i,j>] [--cancel-after <secs>]"#;

pub struct TestTask {
    link: String,
    engine: Option<String>,
    args: String,
    select: Option<Vec<usize>>,
    cancel_after: Option<Duration>,
}

impl TestTask {
    pub fn parse(mut args: impl Iterator<Item = String>) -> anyhow::Result<Self> {
        let link = args.next().context(USAGE)?;
        let mut task = Self { link, engine: None, args: String::new(), select: None, cancel_after: None };
        while let Some(flag) = args.next() {
            let value = args.next().context(USAGE)?;
            match flag.as_str() {
                "--engine" => task.engine = Some(value),
                "--args" => task.args = value,
                "--select" => task.select = Some(value.split(',').map(str::parse).collect::<Result<_, _>>()?),
                "--cancel-after" => task.cancel_after = Some(Duration::from_secs(value.parse()?)),
                _ => bail!(USAGE),
            }
        }
        Ok(task)
    }
}

pub fn providers(downloaders: Registry<dyn Downloader>) -> (Registry<dyn Downloader>, Registry<dyn Uploader>) {
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(Arc::new(Keep(OUTPUT.into())));
    (downloaders, uploaders)
}

struct Keep(PathBuf);

impl Provider for Keep {
    fn id(&self) -> &str {
        "test-keep"
    }
}

#[async_trait]
impl Uploader for Keep {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let failed = |e: std::io::Error| TaskError::failed("upload.failed", e.to_string());
        let mut links = Vec::new();
        for file in &job.files.files {
            let path = file.path.strip_prefix(&ctx.folder).unwrap_or(&file.path);
            let kept = self.0.join(path);
            if let Some(parent) = kept.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(failed)?;
            }
            tokio::fs::copy(ctx.folder.join(path), &kept).await.map_err(failed)?;
            let (name, url) = (path.to_string_lossy().into(), format!("file://{}", kept.display()));
            links.push(Link { name, url, kind: LinkKind::Cloud, size: Some(file.size) });
        }
        let file_count = u32::try_from(links.len()).unwrap_or(u32::MAX);
        Ok(Uploaded { links, file_count, ..Uploaded::default() })
    }
}

pub async fn task(core: &Core, store: &dyn Store, owner: Option<OptionValue>, task: TestTask) -> anyhow::Result<()> {
    let user = owner_id(store, owner).await?;
    let source = args::link::classify(&task.link).with_context(|| format!("not a link: {}", task.link))?;
    let mapped = args::parse(&task.args).task(false).map_err(|e| anyhow!("{e}"))?;
    let mut opts = mapped.opts;
    opts.select |= task.select.is_some();
    let engine = task.engine.map_or(mapped.engine, EngineHint::Named);
    let spec = TaskSpec { owner: user, origin: Origin::Api { token: 0 }, source, engine, opts, dest: mapped.dest };
    let actor = Actor { user, surface: Surface::Api };
    let mut events = core.events();
    let id = core.submit(&actor, None, spec).await?;
    let mut cancel = std::pin::pin!(async {
        match task.cancel_after {
            Some(after) => tokio::time::sleep(after).await,
            None => pending().await,
        }
    });
    let mut cancelled = false;
    loop {
        tokio::select! {
            () = &mut cancel, if !cancelled => {
                cancelled = true;
                core.cancel(&actor, None, id).await?;
            }
            event = events.recv() => match &*event? {
                Event::Prompt { task: on, id: prompt, prompt: Prompt::SelectFiles(files) } if *on == id => {
                    let picked = task.select.clone().unwrap_or_else(|| (0..files.len()).collect());
                    core.answer(&actor, None, *prompt, Answer::Selected(picked)).await?;
                }
                Event::TaskDone { task, uploaded, .. } if *task == id => {
                    info!(task = %id, ?uploaded, "test task done");
                    return Ok(());
                }
                Event::TaskFailed { task, key, args, .. } if *task == id => bail!("test task failed: {key} {args:?}"),
                Event::TaskCancelled(task) if *task == id && cancelled => {
                    info!(task = %id, "test task cancelled");
                    return Ok(());
                }
                Event::TaskCancelled(task) if *task == id => bail!("test task cancelled"),
                _ => {}
            },
        }
    }
}

pub async fn mint(core: &Core, store: &dyn Store, owner: Option<OptionValue>, file: &Path) -> anyhow::Result<()> {
    let user = owner_id(store, owner).await?;
    let actor = Actor { user, surface: Surface::Telegram };
    let token = core.create_token(&actor, TokenScope::Tasks, "system", None).await?.token;
    tokio::fs::write(file, token).await.with_context(|| format!("writing {}", file.display()))?;
    info!("test token written");
    Ok(())
}

pub async fn file(store: &dyn Store, name: &str, path: &str) -> anyhow::Result<()> {
    let bytes = tokio::fs::read(path).await.with_context(|| format!("reading {path}"))?;
    store.put_file(name, &bytes).await?;
    info!(name, "test file stored");
    Ok(())
}

async fn owner_id(store: &dyn Store, owner: Option<OptionValue>) -> anyhow::Result<UserId> {
    let Some(OptionValue::Int(id)) = owner else { bail!("test-task runs as the owner: set OWNER_ID") };
    let user = UserId(u64::try_from(id)?);
    store.save(&Identity { id: format!("telegram:{id}"), user }).await?;
    Ok(user)
}

#[expect(clippy::panic, reason = "the panic outside a task that the process test provokes")]
pub fn panic() -> anyhow::Result<()> {
    panic!("test-panic: a panic in the main loop")
}

pub fn frontend(parts: Parts) -> anyhow::Result<(Frontend, mpsc::Sender<Incoming>)> {
    let (updates, rx) = mpsc::channel(8);
    let frontend = Frontend::new(parts, Arc::new(FakeTransport::new(Me::default())), Arc::new(NoSessions), rx)?;
    Ok((frontend, updates))
}

#[derive(Debug)]
struct NoSessions;

#[async_trait]
impl Sessions for NoSessions {
    async fn reload(&self) -> Result<(), TransportError> {
        Ok(())
    }
}
