//! The running bot: builds store, settings, Telegram clients, tools, providers, core and frontends in that order, then
//! runs them until asked to stop. `run`: assembly and shutdown, taking the last run's tasks out of the store only once
//! Telegram answered; `host`: what providers are built from; `load_plugins`, `serve_rclone`: optional parts;
//! `asked_to_stop`: exit code; `follow_log_level`, `apply_log_level`: `LOG_LEVEL`.

mod assistant;
mod web;

use std::collections::HashSet;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::Gates;
use rmlx_engine::clock::{Clock, SystemClock};
use rmlx_engine::config::i18n::I18n;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::{Core, Parts};
use rmlx_engine::runtime::events::Events;
use rmlx_engine::runtime::lifecycle::{Daemons, SHUTDOWN_LIMIT, recover, shut_down};
use rmlx_engine::runtime::pipeline::Pipeline;
use rmlx_engine::stats::{Sampler, SystemSource};
use rmlx_frontend_telegram::Frontend;
use rmlx_frontend_telegram::dispatch::handler::Stop;
use rmlx_store::Store;
use rmlx_telegram::pool::{Pool, VaeGram};
use rmlx_tools::{Host, Registry as ToolRegistry, Roots, Supervisor};
use rmlx_types::{OptionValue, Settings};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::providers::Plugins;
use crate::startup::{self, Inputs};
#[cfg(feature = "test-mode")]
use crate::test_mode;
use crate::{Command, DATA, DOWNLOADS, health, logs, providers, stop_signal, update};

const TICK: Duration = Duration::from_secs(1);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);
const SAMPLE: Duration = Duration::from_secs(5);
const RESTART: u8 = 3;

fn apply_log_level(level: &logs::Level, config: &Config) -> anyhow::Result<()> {
    if let Some(OptionValue::Str(name)) = config.get("LOG_LEVEL") {
        level.modify(|filter| *filter = name.parse().unwrap_or(*filter))?;
    }
    Ok(())
}

pub async fn run(level: &logs::Level, command: Command) -> anyhow::Result<ExitCode> {
    let (data, downloads) = (Path::new(DATA), Path::new(DOWNLOADS));
    let inputs = Inputs::read()?;
    health::clear(data);
    let master = inputs.master_key()?;
    if let Command::Migrate(flags) = command {
        return startup::migrate(data, &inputs, master, flags).await;
    }
    let (store, config) = startup::open(data, &inputs, master).await?;
    apply_log_level(level, &config)?;
    rmlx_engine::telemetry::install(&config, data);
    let (log_changes, serve_changes) = (config.changes(), config.changes());
    let log_config = Arc::clone(&config);

    let events = Arc::new(Events::new(1024));
    let pool = match &command {
        Command::Run if inputs.token.is_some() => {
            let settings = Arc::clone(&config) as Arc<dyn Settings>;
            let pool = Pool::start(settings, Arc::new(VaeGram)).await.context("starting the Telegram clients")?;
            Some(Arc::new(pool))
        }
        _ => None,
    };
    let unfinished = recover(&*store, data, downloads).await?;
    for task in &unfinished {
        warn!(task = %task.id, state = ?task.state, "unfinished when the bot last stopped");
    }

    let daemons = Arc::new(Daemons::default());
    let host = host(data, downloads, &inputs, &config, &daemons)?;
    let (tools, dir) = (Arc::clone(&host.tools), data.to_owned());
    tokio::spawn(async move { rmlx_tools::versions::read(&tools, &dir).await });
    let ai = assistant::Parts::default();
    let plugins = load_plugins(&host, &store, &ai).await?;
    let built = providers::build(&host, pool.clone(), &HashSet::new(), plugins.providers);
    let missing = built.missing;
    for (provider, tools) in missing.iter().filter(|(_, tools)| !tools.is_empty()) {
        warn!(provider, ?tools, "switched off: a tool it needs is missing");
    }
    let (downloaders, uploaders) = match command {
        #[cfg(feature = "test-mode")]
        Command::TestTask(_) | Command::TestServe(_) => test_mode::providers(built.downloaders),
        _ => (built.downloaders, built.uploaders),
    };

    #[cfg(feature = "test-mode")]
    let owner = config.get("OWNER_ID");
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let auth = Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::clone(&clock));
    let parts = rmlx_frontend_telegram::Parts {
        config: Arc::clone(&config),
        auth: auth.clone(),
        i18n: Arc::new(I18n::embedded()?),
        clock: Arc::clone(&clock),
        data: data.to_owned(),
        unfinished,
    };
    let i18n = Arc::clone(&parts.i18n);
    #[cfg(feature = "test-mode")]
    let mut _updates = None;
    let frontend = match &command {
        #[cfg(feature = "test-mode")]
        Command::TestRestart => {
            let (frontend, updates) = test_mode::frontend(parts)?;
            _updates = Some(updates);
            Some(frontend)
        }
        _ => pool.clone().map(|pool| Frontend::connect(parts, pool)).transpose()?,
    };
    let container = inputs.env.get("RMLX_CONTAINER").is_some_and(|v| v == "1");
    let updater = Arc::new(update::SelfUpdate::new(Arc::clone(&config) as Arc<dyn Settings>, container)?);
    let core = Core::new(Parts {
        store: Arc::clone(&store),
        auth,
        config,
        gates: Gates::new(frontend.iter().map(Frontend::gate).collect()),
        resolvers: built.resolvers,
        downloaders,
        uploaders,
        cloners: built.cloners,
        search: built.search,
        remotes: built.remotes,
        accounts: built.accounts,
        seedr_links: built.seedr_links,
        pipeline: Pipeline::new(built.steps, ai.advisor()),
        media: built.media,
        events: Arc::clone(&events),
        prompt_timeout: PROMPT_TIMEOUT,
        downloads: downloads.to_owned(),
        clock,
    })?
    .with_updater(updater);
    let core = match plugins.host {
        Some(host) => core.with_plugins(host),
        None => core,
    };
    let core = Arc::new(core);
    let stop = CancellationToken::new();
    let assistant = ai.build(&core, i18n, &stop);
    let frontend = match &assistant {
        Some(assistant) => frontend.map(|frontend| frontend.with_assistant(Arc::clone(assistant))),
        None => frontend,
    };

    let sampler = Arc::new(Sampler::new(Box::new(SystemSource::new(downloads.to_owned())?), missing));
    let web_restart = CancellationToken::new();
    let parts = web::Host { sampler: Arc::clone(&sampler), restart: web_restart.clone(), data };
    let site = web::Site::open(&core, built.streams, assistant.clone(), pool.as_deref(), parts).await?;
    drop(pool);
    #[cfg(feature = "test-mode")]
    if let Command::TestServe(file) = &command {
        test_mode::mint(&core, &*store, owner.clone(), file).await?;
    }
    let restart = frontend.as_ref().map(Frontend::stop);
    #[cfg(feature = "test-mode")]
    if let (Command::TestRestart, Some(restart)) = (&command, &restart) {
        restart.restart();
    }
    info!("started");
    let until = async {
        let ended = match command {
            #[cfg(feature = "test-mode")]
            Command::TestTask(task) => test_mode::task(&core, &*store, owner, task).await.map(|()| ExitCode::SUCCESS),
            #[cfg(feature = "test-mode")]
            Command::TestFile(name, path) => test_mode::file(&*store, &name, &path).await.map(|()| ExitCode::SUCCESS),
            #[cfg(feature = "test-mode")]
            Command::TestPanic => test_mode::panic().map(|()| ExitCode::SUCCESS),
            _ => asked_to_stop(restart.as_ref(), &web_restart).await,
        };
        let stopped = core.stop_tasks();
        stop.cancel();
        (ended, stopped)
    };
    let telegram = async {
        if let Some(frontend) = frontend {
            frontend.run(Arc::clone(&core), Arc::clone(&sampler), plugins.commands, &stop).await;
        }
    };
    let heartbeat = health::file(data);
    let beats = health::run(&*store, &heartbeat, &stop);
    let ((), (), (), (), (), (), (), (), (), (), (), (ended, stopped)) = tokio::join!(
        daemons.run(TICK, &stop),
        core.run_ticks(TICK, &stop),
        core.search_images(&stop),
        sampler.run(SAMPLE, &stop),
        telegram,
        beats,
        follow_log_level(level, &log_config, log_changes, &stop),
        core.watch_tunnel(&stop),
        core.run_rss(&stop),
        serve_rclone(&host, &*store, downloads, serve_changes, &stop),
        site.serve(&stop),
        until
    );
    info!("shutting down");
    shut_down(async { stopped }, &*store, &events, &daemons, SHUTDOWN_LIMIT).await?;
    info!("shut down");
    ended
}

fn host(
    data: &Path,
    downloads: &Path,
    inputs: &Inputs,
    config: &Arc<Config>,
    daemons: &Arc<Daemons>,
) -> anyhow::Result<Host> {
    let (daemons, run, downloads) = (Arc::clone(daemons), data.join("run"), downloads.to_owned());
    let clock: rmlx_tools::supervisor::Clock = Arc::new(Instant::now);
    Ok(Host {
        tools: Arc::new(ToolRegistry::discover(Roots::system(inputs.tool_paths()))?),
        data: data.to_owned(),
        settings: Arc::clone(config) as Arc<dyn Settings>,
        daemon: Arc::new(move |spec| {
            let supervisor = Arc::new(Supervisor::new(spec, run.clone(), downloads.clone(), Arc::clone(&clock)));
            daemons.add(Arc::clone(&supervisor));
            supervisor
        }),
    })
}

#[cfg(feature = "plugins")]
async fn load_plugins(host: &Host, store: &Arc<dyn Store>, ai: &assistant::Parts) -> anyhow::Result<Plugins> {
    let client = rmlx_net::Client::guarded(rmlx_types::Role::User, false)?;
    crate::plugins::start(host, Arc::clone(store), client, ai.complete(), crate::plugins::DEFAULTS).await
}

#[cfg(not(feature = "plugins"))]
async fn load_plugins(_: &Host, _: &Arc<dyn Store>, _: &assistant::Parts) -> anyhow::Result<Plugins> {
    Ok(Plugins::default())
}

#[cfg(feature = "rclone")]
async fn serve_rclone(
    host: &Host,
    store: &dyn Store,
    downloads: &Path,
    changes: watch::Receiver<()>,
    stop: &CancellationToken,
) {
    let serve = crate::serve::Serve { host, store, run: host.data.join("run"), downloads: downloads.to_owned() };
    serve.run(changes, TICK, stop).await;
}

#[cfg(not(feature = "rclone"))]
async fn serve_rclone(_: &Host, _: &dyn Store, _: &Path, _: watch::Receiver<()>, _: &CancellationToken) {}

async fn asked_to_stop(restart: Option<&Stop>, web: &CancellationToken) -> anyhow::Result<ExitCode> {
    let restarting = async {
        match restart {
            Some(restart) => tokio::select! { () = restart.restarting() => {}, () = web.cancelled() => {} },
            None => web.cancelled().await,
        }
    };
    tokio::select! {
        signal = stop_signal() => Ok(signal.map(|()| ExitCode::SUCCESS)?),
        () = restarting => {
            info!("restart asked for");
            Ok(ExitCode::from(RESTART))
        }
    }
}

async fn follow_log_level(
    level: &logs::Level,
    config: &Config,
    mut changes: watch::Receiver<()>,
    stop: &CancellationToken,
) {
    while let Some(Ok(())) = stop.run_until_cancelled(changes.changed()).await {
        if let Err(e) = apply_log_level(level, config) {
            warn!(error = %e, "LOG_LEVEL not applied");
        }
    }
}
