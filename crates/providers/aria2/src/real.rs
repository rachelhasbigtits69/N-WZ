//! Ignored tests against a real `aria2c`: localhost start, link download, cancel removal, and a link to a torrent with
//! and without `-s`, or with names Windows refuses. `serve`: a web server that holds a two-file torrent and seeds it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rmlx_testkit::{Env, fixture_bytes};
use rmlx_tools::{Host, Registry, Roots, Supervisor};
use rmlx_types::{
    Answer, AskError, Asker, DownloadJob, Downloader, OptionValue, Prompt, Secret, Settings, Source, TaskId,
    TaskOptions,
};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::control::Tasks;
use crate::daemon::Daemon;
use crate::{Aria2, downloader};

struct NoSettings;

impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

fn host(env: &Env) -> Host {
    let data = env.folder().parent().unwrap().to_path_buf();
    let (run, downloads) = (data.join("run"), env.folder());
    Host {
        tools: Arc::new(Registry::discover(Roots::system(BTreeMap::new())).unwrap()),
        data,
        settings: Arc::new(NoSettings),
        daemon: Arc::new(move |spec| {
            Arc::new(Supervisor::new(spec, run.clone(), downloads.clone(), Arc::new(Instant::now)))
        }),
    }
}

#[tokio::test]
#[ignore = "needs aria2c"]
async fn a_real_aria2c_starts_on_localhost_and_downloads_a_link() {
    let env = Env::start().await.unwrap();
    let aria2 = downloader(&host(&env));
    let ctx = env.ctx();
    let job = DownloadJob::owner(Source::Url(Secret::new(env.server.url("/bytes/65536"))));
    let done = aria2.download(&job, &ctx).await.unwrap();
    let file = &done.files.files[0];
    assert_eq!(std::fs::read(env.folder().join(&file.path)).unwrap(), fixture_bytes(65536));
    assert!(ctx.progress.snapshot().detail.engine.starts_with("Aria2 v"));
    let left: Vec<_> = std::fs::read_dir(env.folder()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, [file.path.as_os_str()], "aria2 left control files");
}

#[tokio::test]
#[ignore = "needs aria2c"]
async fn a_real_aria2c_download_is_removed_at_the_cancel() {
    let env = Env::start().await.unwrap();
    let aria2 = Aria2 { daemon: Daemon::supervised(&host(&env)), tasks: Tasks::default(), allow_private_urls: false };
    let ctx = env.ctx();
    let job = DownloadJob::owner(Source::Url(Secret::new(env.server.url("/slow/10000000"))));
    let cancel = async {
        while ctx.progress.snapshot().done == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        ctx.cancel.cancel();
    };
    let run = async { tokio::join!(ctx.cancel.run_until_cancelled(aria2.download(&job, &ctx)), cancel) };
    let (out, ()) = tokio::time::timeout(Duration::from_secs(30), run).await.unwrap();
    assert!(out.is_none());
    let rpc = aria2.daemon.rpc().await.unwrap();
    let gone = async {
        loop {
            let active = rpc.call("aria2.tellActive", Vec::new()).await.unwrap();
            if active.as_array().is_some_and(Vec::is_empty) && env.server.stalled() == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), gone).await.expect("aria2 kept the download");
    assert_eq!(
        rpc.call("aria2.tellWaiting", vec![Value::from(0), Value::from(10)]).await.unwrap(),
        Value::Array(vec![])
    );
}

const FILE: usize = 16384;
const PIECES: &[u8] = b"\x12\xff\x34\x7b\x4f\x27\xd6\x9e\x1f\x32\x8e\x6f\x4b\x55\x73\xe3\x66\x6e\x12\x2f\x76\x02\x42\x43\x18\x7a\x14\xd9\xcf\xa7\xed\x6f\x21\x2c\x81\x51\xb7\x2f\x7b\x92";

async fn serve([one, two]: [&str; 2]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let file = |name: &str| format!("d6:lengthi16384e4:pathl{}:{name}ee", name.len());
    let mut torrent = format!("d4:infod5:filesl{}{}e4:name1:T", file(one), file(two)).into_bytes();
    torrent.extend_from_slice(b"12:piece lengthi16384e6:pieces40:");
    torrent.extend_from_slice(PIECES);
    let seed = format!("http://{at}/");
    torrent.extend_from_slice(format!("e8:url-list{}:{seed}e", seed.len()).as_bytes());
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let torrent = torrent.clone();
            tokio::spawn(async move {
                let (mut head, mut buf) = (Vec::new(), [0; 4096]);
                while !head.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut buf).await {
                        Ok(n @ 1..) => head.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let (kind, body) = match head.split(' ').nth(1).unwrap_or_default() {
                    "/t.torrent" => ("application/x-bittorrent", torrent),
                    path if path.starts_with("/T/a") => ("application/octet-stream", vec![b'a'; FILE]),
                    _ => ("application/octet-stream", vec![b'b'; FILE]),
                };
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&[answer.as_bytes(), &body].concat()).await;
            });
        }
    });
    format!("{seed}t.torrent")
}

#[derive(Default)]
struct Second(std::sync::atomic::AtomicUsize);

#[async_trait::async_trait]
impl Asker for Second {
    async fn ask(&self, _: TaskId, prompt: Prompt) -> Result<Answer, AskError> {
        assert!(matches!(prompt, Prompt::SelectFiles(_)), "{prompt:?}");
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(2)).await;
        Ok(Answer::Selected(vec![1]))
    }
}

#[tokio::test]
#[ignore = "needs aria2c"]
async fn a_real_aria2c_follows_a_torrent_link_and_asks_for_its_files_only_with_select() {
    for (select, paths, size) in [(false, &["T/a", "T/b"][..], 2 * FILE as u64), (true, &["T/b"][..], FILE as u64)] {
        let env = Env::start().await.unwrap();
        let (aria2, asker) = (downloader(&host(&env)), Arc::new(Second::default()));
        let ctx = env.ctx_asking(Arc::clone(&asker) as _);
        let job = DownloadJob {
            opts: TaskOptions { select, ..TaskOptions::default() },
            ..DownloadJob::owner(Source::Url(Secret::new(serve(["a", "b"]).await)))
        };
        let run = tokio::time::timeout(Duration::from_secs(60), aria2.download(&job, &ctx));
        let done = run.await.expect("the download ends").unwrap();
        let mut found: Vec<_> = done.files.files.iter().map(|f| f.path.to_string_lossy().replace('\\', "/")).collect();
        found.sort();
        assert_eq!(
            (select, found.as_slice()),
            (select, paths.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>().as_slice())
        );
        assert_eq!(asker.0.load(std::sync::atomic::Ordering::SeqCst), usize::from(select));
        assert_eq!(ctx.progress.snapshot().total, size);
        assert_eq!(std::fs::read(env.folder().join("T/b")).unwrap(), vec![b'b'; FILE]);
        assert_eq!(env.folder().join("T/a").exists(), !select, "select {select}");
    }
}

#[tokio::test]
#[ignore = "needs aria2c"]
async fn a_real_aria2c_stores_a_torrents_files_whose_names_windows_refuses() {
    for names in [["a:b.mkv", "CON"], ["a end.", "NUL.txt"], ["a?.mkv", "x "]] {
        let env = Env::start().await.unwrap();
        let aria2 = downloader(&host(&env));
        let job = DownloadJob::owner(Source::Url(Secret::new(serve(names).await)));
        let done = tokio::time::timeout(Duration::from_secs(60), aria2.download(&job, &env.ctx())).await;
        let done = done.expect("the download ends").unwrap_or_else(|e| panic!("{names:?}: {e:?}"));
        let listed: Vec<_> =
            std::fs::read_dir(env.folder().join("T")).unwrap().map(|e| e.unwrap().file_name()).collect();
        for (file, byte) in done.files.files.iter().zip(*b"ab") {
            assert!(listed.iter().any(|name| Some(name.as_os_str()) == file.path.file_name()), "{file:?}: {listed:?}");
            assert_eq!(std::fs::read(env.folder().join(&file.path)).unwrap(), vec![byte; FILE], "{file:?}");
        }
    }
}
