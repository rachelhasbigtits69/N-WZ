//! Ignored tests against a real `qbittorrent-nox`, or the Windows client a `tool.toml` on `PATH` names for it: startup,
//! login, cancel, ten starts in a row, and over the internet with freely licensed films choosing files, five torrents
//! at once and a crash in the middle. `daemon_of`: a host that hands out its supervisor too; `film`: a task for one.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use rmlx_testkit::Env;
use rmlx_tools::process::{self, Run};
use rmlx_tools::{Host, Registry, Roots, Supervisor};
use rmlx_types::{
    Answer, AskError, Asker, DownloadJob, Downloader, OptionValue, Prompt, Secret, Settings, Source, TaskCtx, TaskId,
    TaskOptions,
};

use crate::Qbit;
use crate::control::Tasks;
use crate::daemon::Daemon;

struct NoSettings;

impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

fn host(env: &Env) -> Host {
    daemon_of(env).0
}

fn daemon_of(env: &Env) -> (Host, Arc<OnceLock<Arc<Supervisor>>>) {
    let kept = Arc::new(OnceLock::new());
    let keep = Arc::clone(&kept);
    let data = env.folder().parent().unwrap().to_path_buf();
    let (run, downloads) = (data.join("run"), env.folder());
    let host = Host {
        tools: Arc::new(Registry::discover(Roots::system(BTreeMap::new())).unwrap()),
        data,
        settings: Arc::new(NoSettings),
        daemon: Arc::new(move |spec| {
            let made = Arc::new(Supervisor::new(spec, run.clone(), downloads.clone(), Arc::new(Instant::now)));
            Arc::clone(keep.get_or_init(|| made))
        }),
    };
    (host, kept)
}

fn qbit(host: &Host) -> Arc<Qbit> {
    let (daemon, plugins) = (Daemon::supervised(host), tokio::sync::Mutex::default());
    Arc::new(Qbit { daemon, tasks: Tasks::default(), plugins, allow_private_urls: false })
}

#[tokio::test]
#[ignore = "needs qbittorrent-nox"]
async fn a_real_qbittorrent_starts_on_localhost_and_takes_its_password() {
    let env = Env::start().await.unwrap();
    let daemon = Daemon::supervised(&host(&env));
    let session = daemon.connect().await.unwrap();
    assert!(session.engine.starts_with("qBittorrent v"), "{}", session.engine);
    assert!(session.api.info().await.unwrap().is_empty());
}

#[tokio::test]
#[ignore = "needs qbittorrent-nox"]
async fn a_real_qbittorrent_torrent_is_deleted_at_the_cancel() {
    let env = Env::start().await.unwrap();
    let qbit = qbit(&host(&env));
    let ctx = env.ctx();
    let job = DownloadJob::owner(Source::Magnet("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into()));
    let held = &qbit.daemon;
    let listed = |want: bool| async move {
        loop {
            if let Some(api) = held.api().await
                && api.info().await.is_ok_and(|t| t.is_empty() != want)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let cancel = async {
        listed(true).await;
        ctx.cancel.cancel();
    };
    let run = async { tokio::join!(ctx.cancel.run_until_cancelled(qbit.download(&job, &ctx)), cancel) };
    let (out, ()) = tokio::time::timeout(Duration::from_secs(60), run).await.unwrap();
    assert!(out.is_none());
    tokio::time::timeout(Duration::from_secs(2), listed(false)).await.expect("qBittorrent kept the torrent");
}

const FILMS: [&str; 5] = ["sintel", "big-buck-bunny", "cosmos-laundromat", "tears-of-steel", "wired-cd"];

fn film(at: usize) -> DownloadJob {
    let link = format!("https://webtorrent.io/torrents/{}.torrent", FILMS[at]);
    DownloadJob::owner(Source::Url(Secret::new(link)))
}

const SINTEL: &str = "magnet:?xt=urn:btih:08ada5a7a6183aae1e09d831df6748d566095a10&dn=Sintel\
    &tr=udp://tracker.opentrackr.org:1337&tr=udp://explodie.org:6969&tr=udp://tracker.torrent.eu.org:451";

struct Smallest;

#[async_trait::async_trait]
impl Asker for Smallest {
    async fn ask(&self, _: TaskId, prompt: Prompt) -> Result<Answer, AskError> {
        let Prompt::SelectFiles(files) = prompt else { return Err(AskError::Timeout) };
        let small = files.iter().enumerate().filter(|(_, file)| file.size < 1 << 20);
        Ok(Answer::Selected(small.map(|(at, _)| at).collect()))
    }
}

async fn grown(ctx: &TaskCtx, bytes: u64) {
    while ctx.progress.snapshot().done < bytes {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
#[ignore = "needs qbittorrent-nox"]
async fn a_real_qbittorrent_starts_and_stops_ten_times() {
    for _ in 0..10 {
        let env = Env::start().await.unwrap();
        let (host, kept) = daemon_of(&env);
        let daemon = Daemon::supervised(&host);
        let session = daemon.connect().await.unwrap();
        assert!(session.api.info().await.unwrap().is_empty());
        drop((session, daemon, host));
        let port = kept.get().unwrap().acquire().await.unwrap().port();
        drop(kept);
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(), "it still holds its port");
    }
}

#[tokio::test]
#[ignore = "needs qbittorrent-nox and the internet"]
async fn a_real_qbittorrent_fetches_only_the_chosen_files() {
    let env = Env::start().await.unwrap();
    let qbit = qbit(&host(&env));
    let ctx = env.ctx_asking(Arc::new(Smallest));
    let job = DownloadJob {
        opts: TaskOptions { select: true, ..TaskOptions::default() },
        ..DownloadJob::owner(Source::Magnet(SINTEL.into()))
    };
    let run = tokio::time::timeout(Duration::from_secs(240), qbit.download(&job, &ctx));
    let done = run.await.expect("the download ends").unwrap();
    assert!(done.files.files.len() > 1 && done.files.files.iter().all(|file| file.size < 1 << 20));
    for file in &done.files.files {
        assert_eq!(std::fs::metadata(env.folder().join(&file.path)).unwrap().len(), file.size);
    }
    assert!(qbit.daemon.api().await.unwrap().info().await.unwrap().is_empty(), "the torrent stays");
}

#[tokio::test]
#[ignore = "needs qbittorrent-nox and the internet"]
async fn five_real_torrents_run_at_once_and_a_crash_is_survived() {
    let env = Env::start().await.unwrap();
    let (host, kept) = daemon_of(&env);
    let qbit = qbit(&host);
    let mut tasks = Vec::new();
    for at in 0..FILMS.len() {
        let mut ctx = env.ctx();
        ctx.id = TaskId(at as u64 + 1);
        ctx.folder = env.folder().join(at.to_string());
        std::fs::create_dir_all(&ctx.folder).unwrap();
        let (qbit, inner) = (Arc::clone(&qbit), ctx.clone());
        let run = tokio::spawn(async move {
            let cancel = inner.cancel.clone();
            cancel.run_until_cancelled(qbit.download(&film(at), &inner)).await
        });
        tasks.push((ctx, run));
    }
    let all = async {
        for (ctx, _) in &tasks {
            grown(ctx, 8 << 20).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(240), all).await.expect("every torrent moves");
    let record = env.folder().parent().unwrap().join("run/qbittorrent.pid");
    let pid = || std::fs::read_to_string(&record).unwrap().split(' ').next().unwrap().to_owned();
    let first = pid();
    let (kill, args) = if cfg!(windows) { ("taskkill", vec!["/F", "/PID"]) } else { ("kill", vec!["-9"]) };
    let args = args.into_iter().chain([first.as_str()]).map(Into::into).collect();
    let killed = process::run(Run { args, ..Run::new(kill, env.folder()) }, |_| ()).await.unwrap();
    assert!(killed.status.success());
    for (ctx, _) in &tasks[1..] {
        ctx.cancel.cancel();
    }
    let supervisor = Arc::clone(kept.get().unwrap());
    let tick = tokio::spawn(async move {
        loop {
            _ = supervisor.tick().await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    let mut runs = tasks.into_iter().map(|(_, run)| run);
    let done = tokio::time::timeout(Duration::from_secs(300), runs.next().unwrap()).await.expect("it ends");
    let done = done.unwrap().expect("not cancelled").unwrap();
    assert!(done.files.files.iter().map(|file| file.size).sum::<u64>() > 100 << 20);
    assert_ne!(pid(), first, "a new process");
    for run in runs {
        assert!(run.await.unwrap().is_none());
    }
    let left = async {
        while !qbit.daemon.api().await.unwrap().info().await.is_ok_and(|all| all.is_empty()) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    let gone = tokio::time::timeout(Duration::from_secs(20), left).await;
    tick.abort();
    gone.expect("cancelled torrents stay");
}
