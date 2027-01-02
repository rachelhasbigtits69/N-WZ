//! Tests aria2 downloads against the fake: queueing, private links, errors, seeding, cancel and file selection.

use std::sync::Arc;
use std::time::Duration;

use rmlx_testkit::Env;
use rmlx_types::{
    Answer, AskError, Asker, BasicAuth, DownloadJob, Downloader, OptionValue, Prompt, Secret, Seed, SeedLimits,
    Settings, Source, Start, TaskError, TaskId, TaskOptions,
};
use serde_json::{Value, json};

use crate::Aria2;
use crate::testing::{Fake, SECRET};

const MAGNET: &str = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";

fn aria2(fake: &Fake) -> Aria2 {
    Aria2::fixed(fake.port, Secret::new(SECRET), Duration::from_millis(10))
}

fn magnet(opts: TaskOptions) -> DownloadJob {
    DownloadJob { opts, ..DownloadJob::owner(Source::Magnet(MAGNET.into())) }
}

fn call(fake: &Fake, method: &str) -> Option<Value> {
    fake.requests().into_iter().rev().find(|r| r["method"] == method).map(|r| r["params"].clone())
}

async fn called(fake: &Fake, method: &str) -> Value {
    loop {
        if let Some(params) = call(fake, method) {
            return params;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn torrent(dir: &str, status: &str, done: u64) -> Value {
    json!({"status": status, "seeder": if done == 100 { "true" } else { "false" }, "dir": dir,
        "totalLength": "100", "completedLength": done.to_string(), "uploadLength": "50", "connections": "3",
        "bittorrent": {"info": {"name": "Movie"}},
        "files": [{"index": "1", "path": format!("{dir}/Movie/a.mkv"), "length": "100", "selected": "true"}]})
}

#[tokio::test]
async fn a_queued_magnet_follows_its_metadata_and_starts_at_its_slot() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let (aria2, ctx) = (aria2(&fake), env.ctx());
    let dir = env.folder().to_str().unwrap().to_owned();
    let auth = BasicAuth { user: Some("u".into()), password: Some(Secret::new("p")) };
    let job =
        DownloadJob { start: Start::default(), ..magnet(TaskOptions { auth: Some(auth), ..TaskOptions::default() }) };
    let drive = async {
        let added = called(&fake, "aria2.addUri").await;
        assert_eq!(added[2]["pause-metadata"], "true");
        assert_eq!(added[2]["header"], json!(["authorization: Basic dTpw"]));
        fake.set("g2", torrent(&dir, "paused", 0));
        fake.set(
            "g1",
            json!({"status": "complete", "followedBy": ["g2"], "dir": dir,
            "files": [{"index": "1", "path": "[METADATA]Movie", "length": "9"}]}),
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(call(&fake, "aria2.unpause").is_none(), "unpaused before its slot");
        job.start.release();
        assert_eq!(called(&fake, "aria2.unpause").await[1], "g2");
        fake.set("g2", torrent(&dir, "active", 100));
    };
    let (done, ()) = tokio::join!(aria2.download(&job, &ctx), drive);
    let done = done.unwrap();
    assert_eq!(
        done.files.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(),
        [std::path::PathBuf::from("Movie/a.mkv")]
    );
    let snapshot = ctx.progress.snapshot();
    assert_eq!((snapshot.detail.name.as_str(), snapshot.total), ("Movie", 100));
    assert!(snapshot.detail.engine.starts_with("Aria2 v"));
    assert_eq!(call(&fake, "aria2.forcePause").unwrap()[1], "g2", "not seeding: paused");
    assert_eq!(fake.status("g2"), "removed");
}

#[tokio::test]
async fn a_users_private_link_never_reaches_aria2() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let aria2 = Aria2 { allow_private_urls: false, ..aria2(&fake) };
    let link = Source::Url(Secret::new("http://127.0.0.1:6800/jsonrpc"));
    let job = DownloadJob { role: rmlx_types::Role::User, ..DownloadJob::owner(link) };
    let refusal = tokio::time::timeout(Duration::from_secs(5), aria2.download(&job, &env.ctx())).await;
    let error = refusal.expect("refused before any download starts").unwrap_err();
    assert!(matches!(&error, TaskError::Failed { key, .. } if key == "dl_aria2.refused"), "{error:?}");
    assert!(call(&fake, "aria2.addUri").is_none(), "aria2 never got the link");
}

struct NoTorrents;

impl Settings for NoTorrents {
    fn get(&self, key: &str) -> Option<OptionValue> {
        (key == "DISABLE_TORRENTS").then_some(OptionValue::Bool(true))
    }
}

#[tokio::test]
async fn with_torrents_off_a_link_to_one_is_not_followed_and_ends_as_disabled() {
    let torrent = "d8:announce9:udp://a:14:infod4:name1:xee";
    let metalink = "<?xml?><metalink><metaurl mediatype=\"torrent\">https://a.b/x</metaurl></metalink>";
    let mirrors = "<?xml?><metalink><url>https://a.b/x</url></metalink>";
    for (name, content, off) in [
        ("f", torrent, true),
        ("f.torrent", "?", true),
        ("f", metalink, true),
        ("f", mirrors, false),
        ("f", "d", false),
    ] {
        let (fake, env) = (Fake::start(), Env::start().await.unwrap());
        let (aria2, mut ctx) = (aria2(&fake), env.ctx());
        ctx.settings = Arc::new(NoTorrents);
        let dir = env.folder().to_str().unwrap().to_owned();
        std::fs::write(env.folder().join(name), content).unwrap();
        let job = DownloadJob::owner(Source::Url(Secret::new("http://example.com/f")));
        let drive = async {
            let added = called(&fake, "aria2.addUri").await;
            assert_eq!((&added[2]["follow-torrent"], &added[2]["follow-metalink"]), (&json!("false"), &json!("false")));
            let length = content.len().to_string();
            let file = json!({"index": "1", "path": format!("{dir}/{name}"), "length": length, "selected": "true"});
            fake.set("g1", json!({"status": "complete", "dir": dir, "files": [file]}));
        };
        let (done, ()) = tokio::join!(aria2.download(&job, &ctx), drive);
        let refused = matches!(&done, Err(TaskError::Failed { key, .. }) if key == "gate.torrents_disabled");
        assert!(refused == off && (refused || done.is_ok()), "{name}: {content}: {done:?}");
    }
}

#[tokio::test]
async fn aria2s_errors_fail_the_task_and_a_stop_is_a_dead_torrent() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let aria2 = aria2(&fake);
    let refused = DownloadJob::owner(Source::Url(Secret::new("http://example.com/refuse")));
    let error = aria2.download(&refused, &env.ctx()).await.unwrap_err();
    assert_eq!(
        error,
        TaskError::with_args("dl_aria2.failed", &[("error", "No URI to download.")], "No URI to download.")
    );

    for (status, key) in [
        (json!({"status": "error", "errorMessage": "<b>gone</b>"}), "dl_aria2.failed"),
        (json!({"status": "error", "errorCode": "7", "errorMessage": ""}), "dl_aria2.dead"),
        (json!({"status": "removed"}), "dl_aria2.dead"),
    ] {
        let ctx = env.ctx();
        let set = async {
            let gid = fake.added().await;
            fake.set(&gid, status.clone());
        };
        let job = magnet(TaskOptions::default());
        let (out, ()) = tokio::join!(aria2.download(&job, &ctx), set);
        assert!(matches!(out, Err(TaskError::Failed { key: k, .. }) if k == key), "{status}");
    }
}

#[tokio::test]
async fn a_seeding_torrent_ends_when_aria2_reaches_its_ratio() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let (aria2, ctx) = (aria2(&fake), env.ctx());
    let dir = env.folder().to_str().unwrap().to_owned();
    let seed = Seed { ratio: Some(1.0), minutes: None };
    let job = magnet(TaskOptions { seed: Some(seed), ..TaskOptions::default() });
    let drive = async {
        let added = called(&fake, "aria2.addUri").await;
        assert_eq!(added[2]["seed-ratio"], "1");
        fake.set("g1", torrent(&dir, "active", 100));
    };
    let (done, ()) = tokio::join!(aria2.download(&job, &ctx), drive);
    let seeder = done.unwrap().seed.expect("a seeder for -d");
    assert_eq!(call(&fake, "aria2.changeOption").unwrap()[2], json!({"max-upload-limit": "0"}));
    let stop = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        fake.set("g1", torrent(&dir, "complete", 100));
    };
    let (seeded, ()) = tokio::join!(seeder.seed(SeedLimits::default(), &ctx), stop);
    seeded.unwrap();
    let stats = ctx.progress.snapshot().detail.torrent.unwrap();
    assert_eq!((stats.uploaded, stats.ratio_milli, stats.leechers), (50, 500, 3));
    assert_eq!(call(&fake, "aria2.removeDownloadResult").unwrap()[1], "g1");
}

#[tokio::test]
async fn cancel_removes_the_download() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let (aria2, ctx) = (aria2(&fake), env.ctx());
    let cancel = async {
        called(&fake, "aria2.addUri").await;
        ctx.cancel.cancel();
    };
    let job = magnet(TaskOptions::default());
    let (out, ()) = tokio::join!(ctx.cancel.run_until_cancelled(aria2.download(&job, &ctx)), cancel);
    assert!(out.is_none());
    called(&fake, "aria2.forceRemove").await;
    assert_eq!(fake.status("g1"), "removed");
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
async fn select_sets_aria2s_one_based_select_file() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let (aria2, ctx) = (aria2(&fake), env.ctx_asking(Arc::new(Second)));
    let dir = env.folder().to_str().unwrap().to_owned();
    let job = DownloadJob {
        opts: TaskOptions { select: true, ..TaskOptions::default() },
        ..DownloadJob::owner(Source::TorrentFile(b"d4:infod4:name1:xee".to_vec()))
    };
    let two = |status: &str, seeder: &str| {
        json!({"status": status, "seeder": seeder, "dir": dir,
        "totalLength": "30", "completedLength": "20", "bittorrent": {"info": {"name": "T"}},
        "files": [{"index": "1", "path": format!("{dir}/T/a"), "length": "10", "selected": "false"},
                  {"index": "2", "path": format!("{dir}/T/b"), "length": "20", "selected": "true"}]})
    };
    fake.prepare(two("paused", "false"));
    let drive = async {
        assert_eq!(called(&fake, "aria2.addTorrent").await[3]["pause"], "true", "added stopped for -s");
        assert_eq!(called(&fake, "aria2.changeOption").await[2], json!({"select-file": "2"}));
        called(&fake, "aria2.unpause").await;
        assert_eq!(ctx.progress.snapshot().total, 20, "only the chosen file counts towards the limits");
        fake.set("g1", two("active", "true"));
    };
    let (done, ()) = tokio::join!(aria2.download(&job, &ctx), drive);
    let files = done.unwrap().files.files;
    assert_eq!(files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(), [std::path::PathBuf::from("T/b")]);
}

#[tokio::test]
async fn select_asks_for_the_files_of_the_torrent_a_link_leads_to() {
    let (fake, env) = (Fake::start(), Env::start().await.unwrap());
    let (aria2, ctx) = (aria2(&fake), env.ctx_asking(Arc::new(Second)));
    let dir = env.folder().to_str().unwrap().to_owned();
    let job = DownloadJob {
        opts: TaskOptions { select: true, ..TaskOptions::default() },
        ..DownloadJob::owner(Source::Url(Secret::new("http://example.com/a.torrent")))
    };
    let two = |status: &str, seeder: &str, first: &str| {
        json!({"status": status, "seeder": seeder, "dir": dir,
        "totalLength": "30", "completedLength": "0", "bittorrent": {"info": {"name": "T"}},
        "files": [{"index": "1", "path": format!("{dir}/T/a"), "length": "10", "selected": first},
                  {"index": "2", "path": format!("{dir}/T/b"), "length": "20", "selected": "true"}]})
    };
    fake.prepare(json!({"status": "paused", "dir": dir,
        "files": [{"index": "1", "path": "", "length": "0", "selected": "true"}]}));
    let drive = async {
        assert_eq!(called(&fake, "aria2.addUri").await[2]["pause-metadata"], "true");
        assert_eq!(called(&fake, "aria2.unpause").await[1], "g1");
        fake.set("g2", two("active", "false", "true"));
        fake.set("g1", json!({"status": "complete", "followedBy": ["g2"], "dir": dir, "files": []}));
        let chosen = called(&fake, "aria2.changeOption").await;
        assert_eq!((&chosen[1], &chosen[2]), (&json!("g2"), &json!({"select-file": "2"})));
        assert_eq!(call(&fake, "aria2.forcePause").unwrap()[1], "g2", "nothing downloads before the choice");
        while called(&fake, "aria2.unpause").await[1] != "g2" {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        fake.set("g2", two("active", "true", "false"));
    };
    let both = async { tokio::join!(aria2.download(&job, &ctx), drive) };
    let (done, ()) = tokio::time::timeout(Duration::from_secs(10), both).await.expect("the files are asked for");
    let files = done.unwrap().files.files;
    assert_eq!(files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(), [std::path::PathBuf::from("T/b")]);
}

fn moving() -> Aria2 {
    let fake = Fake::moving();
    let aria2 = aria2(&fake);
    std::mem::forget(fake);
    aria2
}

fn torrent_file() -> Source {
    Source::TorrentFile(b"d4:infod4:name4:Fakeee".to_vec())
}

rmlx_testkit::downloader_contract!(|_| moving(), |_| torrent_file());
rmlx_testkit::torrent_contract!(|_| moving(), |_| torrent_file());
