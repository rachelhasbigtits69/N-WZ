//! Tests the download flow against the fake WebUI: queueing, errors, seeding, cancel and file selection.

use std::sync::Arc;
use std::time::Duration;

use rmlx_testkit::Env;
use rmlx_types::{
    Answer, AskError, Asker, DownloadJob, Downloader, OptionValue, Prompt, Secret, Seed, SeedLimits, Settings, Source,
    Start, TaskCtx, TaskError, TaskId, TaskOptions,
};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::Qbit;
use crate::testing::Fake;

const MAGNET: &str = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";

struct Timeout;

impl Settings for Timeout {
    fn get(&self, key: &str) -> Option<OptionValue> {
        (key == "TORRENT_TIMEOUT").then_some(OptionValue::Int(1))
    }
}

fn qbit(fake: &Fake) -> Qbit {
    Qbit::fixed(fake.port, Duration::from_millis(10), Arc::new(Timeout))
}

fn magnet(opts: TaskOptions) -> DownloadJob {
    DownloadJob { opts, ..DownloadJob::owner(Source::Magnet(MAGNET.into())) }
}

fn field(form: &str, name: &str) -> Option<String> {
    url::form_urlencoded::parse(form.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

fn movie(fake: &Fake, hash: &str) {
    fake.files(hash, json!([{"index": 0, "name": "Movie/a.mkv", "size": 100, "priority": 1}]));
}

fn done(state: &str) -> serde_json::Value {
    json!({"state": state, "name": "Movie", "size": 100, "amount_left": 0, "uploaded": 50, "ratio": 0.5,
        "num_leechs": 3, "seeding_time": 7})
}

#[tokio::test]
async fn a_queued_magnet_is_added_stopped_and_started_at_its_slot() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let (qbit, ctx) = (qbit(&fake), env.ctx());
    let job = DownloadJob { start: Start::default(), ..magnet(TaskOptions::default()) };
    let drive = async {
        let added = fake.called("torrents/add").await;
        assert_eq!(field(&added, "stopped").as_deref(), Some("true"));
        assert_eq!(field(&added, "tags").as_deref(), Some("1"));
        let savepath = field(&added, "savepath").unwrap();
        assert!(std::path::Path::new(&savepath).is_absolute(), "{savepath}");
        fake.expire();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!fake.requests().iter().any(|r| r.path.ends_with("torrents/start")), "started before its slot");
        movie(&fake, "h1");
        job.start.release();
        fake.called("torrents/start").await;
        fake.set("h1", done("uploading"));
    };
    let (out, ()) = tokio::join!(qbit.download(&job, &ctx), drive);
    let out = out.unwrap();
    assert_eq!(
        out.files.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(),
        [std::path::PathBuf::from("Movie/a.mkv")]
    );
    let snapshot = ctx.progress.snapshot();
    assert_eq!((snapshot.detail.name.as_str(), snapshot.total), ("Movie", 100));
    assert_eq!(snapshot.detail.engine, "qBittorrent v5.0.0");
    assert!(fake.listed().is_empty(), "the torrent stays in qBittorrent");
    assert_eq!(field(&fake.called("torrents/delete").await, "deleteFiles").as_deref(), Some("false"));
    let requests = fake.requests();
    let logins = requests.iter().filter(|r| r.path.ends_with("auth/login")).count();
    assert_eq!(logins, 2, "an expired cookie logs in once more");
    assert!(requests.iter().all(|r| r.referer.as_deref() == Some(&format!("http://127.0.0.1:{}", fake.port))));
}

#[tokio::test]
async fn a_dead_link_to_a_torrent_file_fails_at_once() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = stream.read(&mut [0; 4096]).await;
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        }
    });
    let job = DownloadJob::owner(Source::Url(Secret::new(format!("http://127.0.0.1:{port}/gone.torrent"))));
    let error = qbit(&fake).download(&job, &env.ctx()).await.unwrap_err();
    assert!(matches!(error, TaskError::Failed { key, .. } if key == "dl_http.not_found"));
    assert!(fake.listed().is_empty());
}

#[tokio::test]
async fn a_refused_add_an_error_and_a_stall_fail_the_task() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let dup = DownloadJob::owner(Source::Url(Secret::new("http://127.0.0.1:9/dup.torrent")));
    let error = qbit(&fake).download(&dup, &env.ctx()).await.unwrap_err();
    assert!(matches!(error, TaskError::Failed { key, .. } if key == "dl_qbit.add_failed"));

    let fake = Fake::start();
    let qbit = qbit(&fake);
    for (state, key) in [("error", "dl_qbit.no_space"), ("stalledDL", "dl_qbit.dead")] {
        fake.prepare(json!({"state": state, "size": 100, "amount_left": 100}));
        let ctx = TaskCtx { settings: Arc::new(Timeout), ..env.ctx() };
        let out = qbit.download(&magnet(TaskOptions::default()), &ctx).await;
        assert!(matches!(out, Err(TaskError::Failed { key: k, .. }) if k == key), "{state}");
        assert!(fake.listed().is_empty(), "{state}: left in qBittorrent");
    }
}

#[tokio::test]
async fn a_seeding_torrent_ends_at_its_ratio_and_keeps_its_files() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let (qbit, ctx) = (qbit(&fake), env.ctx());
    let job =
        magnet(TaskOptions { seed: Some(Seed { ratio: Some(1.0), minutes: Some(30) }), ..TaskOptions::default() });
    fake.prepare(done("uploading"));
    movie(&fake, "h1");
    let seeder = qbit.download(&job, &ctx).await.unwrap().seed.expect("a seeder for -d");
    let added = fake.called("torrents/add").await;
    assert_eq!((field(&added, "ratioLimit"), field(&added, "seedingTimeLimit")), (Some("1".into()), Some("30".into())));
    let stop = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        fake.set("h1", done("stoppedUP"));
    };
    let (seeded, ()) = tokio::join!(seeder.seed(SeedLimits::default(), &ctx), stop);
    seeded.unwrap();
    let stats = ctx.progress.snapshot().detail.torrent.unwrap();
    assert_eq!((stats.uploaded, stats.ratio_milli, stats.leechers, stats.seeding_secs), (50, 500, 3, 7));
    assert_eq!(field(&fake.called("torrents/delete").await, "deleteFiles").as_deref(), Some("false"));
    assert!(fake.listed().is_empty());
}

#[tokio::test]
async fn cancel_deletes_the_torrent_with_its_files() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let (qbit, ctx) = (qbit(&fake), env.ctx());
    let cancel = async {
        fake.called("torrents/add").await;
        ctx.cancel.cancel();
    };
    let job = magnet(TaskOptions::default());
    let (out, ()) = tokio::join!(ctx.cancel.run_until_cancelled(qbit.download(&job, &ctx)), cancel);
    assert!(out.is_none());
    assert_eq!(field(&fake.called("torrents/delete").await, "deleteFiles").as_deref(), Some("true"));
    assert!(fake.listed().is_empty());
}

struct Second;

#[async_trait::async_trait]
impl Asker for Second {
    async fn ask(&self, _: TaskId, prompt: Prompt) -> Result<Answer, AskError> {
        assert!(matches!(prompt, Prompt::SelectFiles(files) if files.len() == 2));
        Ok(Answer::Selected(vec![1]))
    }
}

#[tokio::test]
async fn select_skips_the_files_left_out() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let (qbit, ctx) = (qbit(&fake), env.ctx_asking(Arc::new(Second)));
    let job = DownloadJob {
        opts: TaskOptions { select: true, ..TaskOptions::default() },
        ..DownloadJob::owner(Source::TorrentFile(b"d4:infod4:name1:xee".to_vec()))
    };
    fake.files(
        "h1",
        json!([{"index": 0, "name": "T/a", "size": 10, "priority": 1},
                            {"index": 1, "name": "T/b", "size": 20, "priority": 1}]),
    );
    let drive = async {
        fake.called("torrents/start").await;
        fake.files(
            "h1",
            json!([{"index": 0, "name": "T/a", "size": 10, "priority": 0},
                                {"index": 1, "name": "T/b", "size": 20, "priority": 1}]),
        );
        fake.set("h1", json!({"state": "stalledUP", "size": 20, "amount_left": 0}));
    };
    let (out, ()) = tokio::join!(qbit.download(&job, &ctx), drive);
    let files = out.unwrap().files.files;
    assert_eq!(files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(), [std::path::PathBuf::from("T/b")]);
    let prio = fake.requests().into_iter().filter(|r| r.path.ends_with("filePrio")).map(|r| r.form).collect::<Vec<_>>();
    let prio: Vec<_> = prio.iter().map(|form| (field(form, "id").unwrap(), field(form, "priority").unwrap())).collect();
    assert_eq!(prio, [("0".into(), "0".into()), ("1".into(), "1".into())]);
}

fn moving() -> Qbit {
    let fake = Fake::moving();
    let qbit = qbit(&fake);
    std::mem::forget(fake);
    qbit
}

fn torrent_file() -> Source {
    Source::TorrentFile(b"d4:infod4:name4:Fakeee".to_vec())
}

rmlx_testkit::downloader_contract!(|_| moving(), |_| torrent_file());
rmlx_testkit::torrent_contract!(|_| moving(), |_| torrent_file());
