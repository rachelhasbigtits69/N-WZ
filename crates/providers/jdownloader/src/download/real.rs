//! Ignored tests against a real JDownloader: `java` and `JDownloader.jar` come from `PATH`, the state folder's path
//! holds a space. `Bot`: the provider with its supervisor and a ticking clock; `add`: one download; `pid`: the running
//! Java; `slow`: a server that sends a file bit by bit.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rmlx_testkit::Env;
use rmlx_tools::process::{self, Run};
use rmlx_tools::{Host, Registry, Roots, Supervisor};
use rmlx_types::{DownloadJob, Downloaded, Downloader, OptionValue, Secret, Settings, Source, TaskCtx, TaskError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::Jd;

const LINK: &str = "https://proof.ovh.net/files/1Mb.dat";
const SIZE: usize = 40_000_000;

struct Private;

impl Settings for Private {
    fn get(&self, key: &str) -> Option<OptionValue> {
        (key == "ALLOW_PRIVATE_URLS").then_some(OptionValue::Bool(true))
    }
}

struct Bot {
    env: Env,
    run: PathBuf,
    supervisor: Arc<Supervisor>,
    ahead: Arc<AtomicU64>,
    jd: Jd,
}

impl Bot {
    async fn start() -> Self {
        let env = Env::start().await.unwrap();
        let data = env.folder().parent().unwrap().join("my bot");
        let (run, downloads) = (data.join("run"), env.folder());
        let (made, ahead) = (Arc::new(Mutex::new(None)), Arc::new(AtomicU64::new(0)));
        let (keep, dir, later) = (Arc::clone(&made), run.clone(), Arc::clone(&ahead));
        let host = Host {
            tools: Arc::new(Registry::discover(Roots::system(std::collections::BTreeMap::new())).unwrap()),
            data,
            settings: Arc::new(Private),
            daemon: Arc::new(move |spec| {
                let later = Arc::clone(&later);
                let clock = move || Instant::now() + Duration::from_secs(later.load(Ordering::Relaxed));
                let supervisor = Arc::new(Supervisor::new(spec, dir.clone(), downloads.clone(), Arc::new(clock)));
                *keep.lock().unwrap() = Some(Arc::clone(&supervisor));
                supervisor
            }),
        };
        let jd = Jd::supervised(&host);
        let supervisor = made.lock().unwrap().take().unwrap();
        Self { env, run, supervisor, ahead, jd }
    }

    fn ctx(&self, name: &str) -> TaskCtx {
        let folder = self.env.folder().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        TaskCtx { folder, ..self.env.ctx() }
    }

    fn pid(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.run.join("jdownloader.pid")).ok()?;
        Some(text.split_once(' ')?.0.to_owned())
    }

    async fn add(&self, link: &str, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        self.jd.download(&DownloadJob::owner(Source::Url(Secret::new(link.to_owned()))), ctx).await
    }

    async fn stop_when_idle(&self) {
        let port = self.supervisor.acquire().await.unwrap().port();
        self.supervisor.tick().await.unwrap();
        assert!(self.pid().is_some(), "stopped before its idle time");
        self.ahead.fetch_add(601, Ordering::Relaxed);
        self.supervisor.tick().await.unwrap();
        assert!(self.pid().is_none());
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err(), "its port still answers");
    }
}

async fn slow() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut head = [0; 4096];
                let read = stream.read(&mut head).await.unwrap_or(0);
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {SIZE}\r\n\
                     Connection: close\r\n\r\n"
                );
                _ = stream.write_all(answer.as_bytes()).await;
                if head[..read].starts_with(b"HEAD") {
                    return;
                }
                for _ in 0..SIZE / 100_000 {
                    if stream.write_all(&[b'a'; 100_000]).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            });
        }
    });
    format!("http://{at}/slow.bin")
}

#[tokio::test]
#[ignore = "needs java and JDownloader.jar on PATH and the internet"]
async fn a_real_jdownloader_downloads_a_link_then_starts_and_stops_five_times() {
    let bot = Bot::start().await;
    let begun = Instant::now();
    drop(bot.jd.daemon.acquire().await.unwrap());
    println!("first start: {:?}, pid {:?}", begun.elapsed(), bot.pid());
    let ctx = bot.ctx("a b");
    let begun = Instant::now();
    let done = tokio::time::timeout(Duration::from_secs(180), bot.add(LINK, &ctx)).await.expect("it ends").unwrap();
    println!("download: {:?}, files {:?}", begun.elapsed(), done.files.files);
    assert_eq!(done.files.files.len(), 1);
    assert_eq!(done.files.files[0].size, 1_048_576);
    assert_eq!(std::fs::metadata(ctx.folder.join(&done.files.files[0].path)).unwrap().len(), 1_048_576);
    for round in 1..=5 {
        bot.stop_when_idle().await;
        let begun = Instant::now();
        drop(bot.jd.daemon.acquire().await.unwrap());
        println!("start {round}: {:?}, pid {:?}", begun.elapsed(), bot.pid());
    }
    bot.stop_when_idle().await;
    std::fs::remove_dir_all(bot.run.join("jdownloader")).unwrap();
}

#[tokio::test]
#[ignore = "needs java and JDownloader.jar on PATH and the internet"]
async fn a_download_goes_on_or_ends_with_a_reason_after_java_is_killed() {
    let bot = Bot::start().await;
    let (link, ctx) = (slow().await, bot.ctx("killed"));
    let kill = async {
        while ctx.progress.snapshot().done < 30_000_000 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let pid = bot.pid().unwrap();
        println!("killing {pid} at {:?}", ctx.progress.snapshot().done);
        let (program, args) = if cfg!(windows) { ("taskkill", vec!["/F", "/PID"]) } else { ("kill", vec!["-9"]) };
        let args = args.into_iter().chain([pid.as_str()]).map(Into::into).collect();
        let killed = process::run(Run { args, ..Run::new(program, bot.env.folder()) }, |_| ()).await.unwrap();
        assert!(killed.status.success());
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            _ = bot.supervisor.tick().await;
        }
    };
    let ended = tokio::time::timeout(Duration::from_secs(600), async {
        tokio::select! {
            ended = bot.add(&link, &ctx) => ended,
            () = kill => unreachable!(),
        }
    });
    let ended = ended.await.expect("the download ends");
    println!("after the kill: {ended:?}");
    match ended {
        Ok(done) => assert_eq!(done.files.files[0].size, SIZE as u64),
        Err(error) => assert!(matches!(error, TaskError::Failed { .. }), "{error:?}"),
    }
    bot.stop_when_idle().await;
}
