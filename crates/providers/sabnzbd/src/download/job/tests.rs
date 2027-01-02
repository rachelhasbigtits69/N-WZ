//! Tests the NZB task flow against the fake: queueing, selection, failure, cancel cleanup and throttling.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_testkit::Env;
use rmlx_tools::throttle::{self, Pause};
use rmlx_types::{
    Answer, Archive, AskError, Asker, DownloadJob, Downloader, OptionValue, Prompt, Secret, Settings, Source, Start,
    TaskCtx, TaskError, TaskId, TaskOptions,
};
use serde_json::json;

use crate::download::Sab;
use crate::download::daemon::Daemon;
use crate::download::testing::{Fake, KEY, serve};

const JOB: &str = "SABnzbd_nzo_1";
const NZB: &[u8] = br#"<nzb><head><meta type="name">A/B Release.</meta></head>
<file poster="a" subject="a"><groups><group>alt.bin.test</group></groups>
<segments><segment bytes="10" number="1">abc</segment></segments></file></nzb>"#;
const SERVERS: &str = r#"[{"name": "main", "host": "news.example.com", "username": "u", "password": "p"}]"#;

struct Cfg {
    hydra: Option<String>,
    disabled: bool,
    throttle: Option<&'static str>,
}

impl Settings for Cfg {
    fn get(&self, key: &str) -> Option<OptionValue> {
        match key {
            "USENET_SERVERS" => Some(OptionValue::Str(SERVERS.to_owned())),
            "HYDRA_IP" => self.hydra.clone().map(OptionValue::Str),
            "DISABLE_NZB" => self.disabled.then_some(OptionValue::Bool(true)),
            "THROTTLE_SERVICES" => self.throttle.map(|text| OptionValue::Str(text.to_owned())),
            _ => None,
        }
    }
}

fn sab(fake: &Fake, settings: Arc<Cfg>) -> Sab {
    Sab {
        daemon: Daemon::fixed(fake.port, Secret::new(KEY), settings),
        allow_private_urls: false,
        delay: Duration::from_millis(1),
        applied: Mutex::default(),
    }
}

fn ctx(env: &Env, settings: Arc<Cfg>) -> TaskCtx {
    TaskCtx { settings, ..env.ctx() }
}

fn link(port: u16) -> Source {
    Source::Url(Secret::new(format!("http://127.0.0.1:{port}/getnzb/api/9?apikey=TOPSECRETKEY")))
}

fn paths(out: &rmlx_types::Downloaded) -> Vec<PathBuf> {
    out.files.files.iter().map(|f| f.path.clone()).collect()
}

fn field(form: &str, name: &str) -> Option<String> {
    let url = rmlx_net::Url::parse(&format!("http://127.0.0.1/?{form}")).unwrap();
    url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

fn no_key(fake: &Fake) {
    for seen in fake.requests() {
        assert!(!seen.form.contains("TOPSECRETKEY") && !seen.path.contains("TOPSECRETKEY"), "{seen:?}");
    }
}

#[tokio::test]
async fn a_queued_job_waits_for_its_slot_and_hands_its_files_over() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let (port, _) = serve(200, "application/x-nzb", NZB);
    let settings = Arc::new(Cfg { hydra: Some(format!("http://127.0.0.1:{port}")), disabled: false, throttle: None });
    let ctx = ctx(&env, Arc::clone(&settings));
    let sab = sab(&fake, settings);
    let job = DownloadJob { start: Start::default(), ..DownloadJob::owner(link(port)) };
    fake.state.lock().unwrap().queue =
        vec![json!({"nzo_id": JOB, "filename": "A-B Release", "status": "Paused", "cat": "1"})];
    fake.state.lock().unwrap().history =
        vec![json!({"nzo_id": JOB, "name": "A-B Release", "status": "Completed", "fail_message": ""})];
    env.file("file.bin", 100).unwrap();
    let drive = async {
        fake.called("mode=addfile").await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!fake.requests().iter().any(|r| r.form.contains("name=resume")), "resumed before its slot");
        job.start.release();
        fake.called("name=resume").await;
        fake.state.lock().unwrap().queue.clear();
    };
    let (out, ()) = tokio::join!(sab.download(&job, &ctx), drive);
    let out = out.unwrap();
    assert_eq!(paths(&out), [PathBuf::from("file.bin")]);
    assert_eq!(out.files.files[0].size, 100);
    let snapshot = ctx.progress.snapshot();
    assert_eq!((snapshot.total, snapshot.done, snapshot.speed), (100, 100, 0));
    assert_eq!(snapshot.detail.engine, "SABnzbd+ v4.3.2");

    let added = fake.state.lock().unwrap().added.clone();
    assert_eq!(added.len(), 1);
    assert_eq!(
        (added[0].name.as_str(), added[0].cat.as_str(), added[0].priority, added[0].pp, added[0].password.as_str()),
        ("A-B Release", "1", -2, 1, "")
    );
    assert_eq!(added[0].nzb, NZB.to_vec());
    let dir = std::path::absolute(env.folder()).unwrap();
    let create = fake
        .requests()
        .into_iter()
        .find(|r| r.form.contains("mode=set_config&section=categories"))
        .expect("the category was created");
    assert_eq!(
        (field(&create.form, "name"), field(&create.form, "dir")),
        (Some("1".to_owned()), Some(dir.to_string_lossy().into_owned()))
    );
    let requests = fake.requests();
    assert!(
        requests.iter().any(|r| r.form.contains("mode=history&name=delete&value=SABnzbd_nzo_1&archive=0&del_files=0"))
    );
    assert!(requests.iter().any(|r| r.form.contains("mode=del_config&section=categories&keyword=1")));
    no_key(&fake);
}

struct Second;

#[async_trait]
impl Asker for Second {
    async fn ask(&self, _: TaskId, prompt: Prompt) -> Result<Answer, AskError> {
        assert!(matches!(prompt, Prompt::SelectFiles(files) if files.len() == 2));
        Ok(Answer::Selected(vec![1]))
    }
}

#[tokio::test]
async fn select_deletes_the_files_the_user_left_out() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let settings = Arc::new(Cfg { hydra: None, disabled: false, throttle: None });
    let ctx = TaskCtx { asker: Arc::new(Second), ..ctx(&env, Arc::clone(&settings)) };
    let sab = sab(&fake, settings);
    let job = DownloadJob {
        opts: TaskOptions { select: true, ..TaskOptions::default() },
        ..DownloadJob::owner(Source::NzbFile(NZB.to_vec()))
    };
    fake.state.lock().unwrap().files = vec![
        json!({"nzf_id": "nzf-a", "filename": "a.rar", "bytes": "10.00"}),
        json!({"nzf_id": "nzf-b", "filename": "b.rar", "bytes": "20.00"}),
    ];
    fake.state.lock().unwrap().history = vec![json!({"nzo_id": JOB, "status": "Completed", "fail_message": ""})];
    env.file("b.rar", 20).unwrap();
    let out = sab.download(&job, &ctx).await.unwrap();
    assert_eq!(paths(&out), [PathBuf::from("b.rar")]);
    assert_eq!(ctx.progress.snapshot().total, 20);
    let form = fake.called("name=delete_nzf").await;
    assert!(form.contains("value=SABnzbd_nzo_1&value2=nzf-a"), "a.rar alone: {form}");
    assert!(fake.requests().iter().any(|r| r.form.contains("name=pause&value=SABnzbd_nzo_1")));
    assert_eq!(fake.state.lock().unwrap().files.len(), 1);
}

#[tokio::test]
async fn a_job_that_failed_at_once_fails_with_sabnzbd_s_message() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let (port, _) = serve(200, "application/x-nzb", NZB);
    let settings = Arc::new(Cfg { hydra: Some(format!("http://127.0.0.1:{port}")), disabled: false, throttle: None });
    let ctx = ctx(&env, Arc::clone(&settings));
    let sab = sab(&fake, settings);
    let job = DownloadJob::owner(link(port));
    fake.state.lock().unwrap().history =
        vec![json!({"nzo_id": JOB, "status": "Failed", "fail_message": "Aborted, cannot be completed"})];
    let error = sab.download(&job, &ctx).await.unwrap_err();
    let TaskError::Failed { key, args, detail, .. } = &error else { panic!("not a failure: {error:?}") };
    assert_eq!((key.as_str(), detail.as_str()), ("tg_nzb.failed", "Aborted, cannot be completed"));
    assert_eq!(args, &[("error".to_owned(), "Aborted, cannot be completed".to_owned())]);
    assert!(
        fake.requests()
            .iter()
            .any(|r| r.form.contains("mode=history&name=delete&value=SABnzbd_nzo_1&archive=0&del_files=1"))
    );
    let error = format!("{error:?}");
    assert!(!error.contains("TOPSECRETKEY"), "{error}");
    no_key(&fake);
}

fn deleted_with_files(fake: &Fake) {
    let requests = fake.requests();
    let saw = |part: &str| requests.iter().any(|seen| seen.form.contains(part));
    assert!(saw("mode=history&name=delete&value=SABnzbd_nzo_1&archive=0&del_files=1"), "history: {requests:?}");
    assert!(saw("mode=queue&name=delete&value=SABnzbd_nzo_1&del_files=1"), "queue: {requests:?}");
    assert!(saw("mode=del_config&section=categories&keyword=1"), "category: {requests:?}");
}

#[tokio::test]
async fn a_cancel_while_the_job_waits_for_its_slot_deletes_it_with_its_files() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let settings = Arc::new(Cfg { hydra: None, disabled: false, throttle: None });
    let ctx = ctx(&env, Arc::clone(&settings));
    let sab = sab(&fake, settings);
    let job = DownloadJob { start: Start::default(), ..DownloadJob::owner(Source::NzbFile(NZB.to_vec())) };
    fake.state.lock().unwrap().queue =
        vec![json!({"nzo_id": JOB, "filename": "A-B Release", "status": "Paused", "cat": "1"})];
    let drive = async {
        fake.called("mode=addfile").await;
        ctx.cancel.cancel();
    };
    let (out, ()) = tokio::join!(sab.download(&job, &ctx), drive);
    assert!(matches!(out, Err(TaskError::Cancelled)));
    deleted_with_files(&fake);
}

#[tokio::test]
async fn a_download_dropped_at_its_slot_still_cleans_sabnzbd_up() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let settings = Arc::new(Cfg { hydra: None, disabled: false, throttle: None });
    let ctx = ctx(&env, Arc::clone(&settings));
    let sab = sab(&fake, settings);
    let job = DownloadJob { start: Start::default(), ..DownloadJob::owner(Source::NzbFile(NZB.to_vec())) };
    fake.state.lock().unwrap().queue =
        vec![json!({"nzo_id": JOB, "filename": "A-B Release", "status": "Paused", "cat": "1"})];
    tokio::select! {
        done = sab.download(&job, &ctx) => panic!("the download didn't wait for its slot: {done:?}"),
        _ = fake.called("mode=queue&nzo_ids=") => {}
    }
    fake.called("mode=del_config&section=categories&keyword=1").await;
    deleted_with_files(&fake);
}

struct Jd(Arc<Mutex<Vec<&'static str>>>);

#[async_trait]
impl Pause for Jd {
    async fn pause(&self) {
        self.0.lock().unwrap().push("pause");
    }

    async fn resume(&self) {
        self.0.lock().unwrap().push("resume");
    }
}

fn extract_job() -> DownloadJob {
    DownloadJob {
        opts: TaskOptions { extract: Some(Archive { password: None }), ..TaskOptions::default() },
        ..DownloadJob::owner(Source::NzbFile(NZB.to_vec()))
    }
}

fn jd() -> Arc<Mutex<Vec<&'static str>>> {
    let log = Arc::new(Mutex::new(Vec::new()));
    throttle::register("jd", Arc::new(Jd(Arc::clone(&log))));
    log
}

#[tokio::test]
async fn an_extract_task_pauses_jdownloader_while_it_runs_and_resumes_it_after() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let settings = Arc::new(Cfg { hydra: None, disabled: false, throttle: Some("always") });
    let ctx = ctx(&env, Arc::clone(&settings));
    let sab = sab(&fake, settings);
    let log = jd();
    fake.state.lock().unwrap().history = vec![json!({"nzo_id": JOB, "status": "Completed", "fail_message": ""})];
    let out = sab.download(&extract_job(), &ctx).await;
    assert_eq!(*log.lock().unwrap(), ["pause"], "paused while the job ran");
    out.unwrap();
    for _ in 0..1000 {
        if log.lock().unwrap().len() == 2 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(*log.lock().unwrap(), ["pause", "resume"]);
}

#[tokio::test]
async fn a_never_throttled_extract_task_leaves_jdownloader_running() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let settings = Arc::new(Cfg { hydra: None, disabled: false, throttle: Some("never") });
    let ctx = ctx(&env, Arc::clone(&settings));
    let sab = sab(&fake, settings);
    let log = jd();
    fake.state.lock().unwrap().history = vec![json!({"nzo_id": JOB, "status": "Completed", "fail_message": ""})];
    sab.download(&extract_job(), &ctx).await.unwrap();
    for _ in 0..1000 {
        tokio::task::yield_now().await;
    }
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_extract_add_carries_the_unpack_and_its_password() {
    let fake = Fake::start();
    let env = Env::start().await.unwrap();
    let settings = Arc::new(Cfg { hydra: None, disabled: false, throttle: Some("never") });
    let ctx = ctx(&env, Arc::clone(&settings));
    let sab = sab(&fake, settings);
    let job = DownloadJob {
        opts: TaskOptions {
            extract: Some(Archive { password: Some(Secret::new("secret")) }),
            ..TaskOptions::default()
        },
        ..DownloadJob::owner(Source::NzbFile(NZB.to_vec()))
    };
    fake.state.lock().unwrap().history = vec![json!({"nzo_id": JOB, "status": "Completed", "fail_message": ""})];
    sab.download(&job, &ctx).await.unwrap();
    let added = fake.state.lock().unwrap().added.clone();
    assert_eq!((added[0].pp, added[0].password.as_str()), (3, "secret"));
}
