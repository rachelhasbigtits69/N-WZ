//! JDownloader downloads: daemon, packages and lifecycle. `Jd`: provider, one task adds and collects at a time;
//! `Cleanup`: removes packages on failure or cancel; `in_folder`: never matches sibling folders; `to_the_end`, `poll`:
//! wait for finish, starting the packages again after a restart of the daemon, or saying they were lost; errors never
//! include the link.

mod add;
mod api;
mod collect;
mod config;
mod daemon;
mod finish;
mod pause;
#[cfg(test)]
mod real;
mod select;
mod start;
mod status;
mod sync;
#[cfg(test)]
mod testing;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_tools::{Host, throttle};
use rmlx_types::{
    Accept, DaemonOptions, DownloadJob, Downloaded, Downloader, EngineHint, OptionValue, Provider, Source, TaskCtx,
    TaskError, TaskId,
};

use api::{Api, PackageQuery};
use daemon::Daemon;

pub(crate) fn downloader(host: &Host) -> Arc<dyn Downloader> {
    Arc::new(Jd::supervised(host))
}

#[derive(Debug)]
struct Jd {
    daemon: Daemon,
    data: PathBuf,
    lock: tokio::sync::Mutex<()>,
    active: Mutex<HashSet<TaskId>>,
    controls: Arc<pause::Controls>,
    registered: AtomicBool,
    allow_private_urls: bool,
}

impl Jd {
    fn supervised(host: &Host) -> Self {
        Self {
            daemon: Daemon::supervised(host),
            data: host.data.clone(),
            lock: tokio::sync::Mutex::new(()),
            active: Mutex::new(HashSet::new()),
            controls: Arc::new(pause::Controls::new()),
            registered: AtomicBool::new(false),
            allow_private_urls: host.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true)),
        }
    }

    #[cfg(test)]
    fn fixed(port: u16, allow_private_urls: bool) -> Self {
        Self {
            daemon: Daemon::fixed(port),
            data: std::env::temp_dir(),
            lock: tokio::sync::Mutex::new(()),
            active: Mutex::new(HashSet::new()),
            controls: Arc::new(pause::Controls::new()),
            registered: AtomicBool::new(false),
            allow_private_urls,
        }
    }
}

struct Entry<'a> {
    active: &'a Mutex<HashSet<TaskId>>,
    id: TaskId,
}

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        lock(self.active).remove(&self.id);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Jd {
    fn enter(&self, id: TaskId) -> Entry<'_> {
        lock(&self.active).insert(id);
        Entry { active: &self.active, id }
    }

    fn any_active(&self) -> bool {
        !lock(&self.active).is_empty()
    }
}

struct Cleanup {
    api: Arc<Api>,
    ids: Option<Vec<i64>>,
}

impl Cleanup {
    fn new(api: Arc<Api>, ids: Vec<i64>) -> Self {
        Self { api, ids: Some(ids) }
    }

    fn set_ids(&mut self, ids: Vec<i64>) {
        self.ids = Some(ids);
    }

    fn disarm(&mut self) {
        self.ids = None;
    }

    async fn remove(mut self) {
        if let Some(ids) = self.ids.take() {
            remove(&self.api, &ids).await;
        }
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(ids) = self.ids.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let api = Arc::clone(&self.api);
            runtime.spawn(async move { remove(&api, &ids).await });
        }
    }
}

async fn remove(api: &Api, ids: &[i64]) {
    _ = api.linkgrabber().remove_links(&[], ids).await;
    _ = api.downloads().remove_links(&[], ids).await;
}

fn failed(error: impl std::fmt::Display) -> TaskError {
    let error = error.to_string();
    TaskError::with_args("dl_jd.failed", &[("error", &error)], error.clone())
}

fn task_folder(folder: &std::path::Path) -> String {
    let absolute = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    absolute.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_owned()
}

fn in_folder(save_to: &str, folder: &str) -> bool {
    save_to == folder || save_to.starts_with(&format!("{folder}/"))
}

async fn folder_packages(api: &Api, folder: &str, down: bool) -> Result<Vec<i64>, TaskError> {
    let query = PackageQuery { save_to: true, ..PackageQuery::default() };
    let packages = if down {
        api.downloads().query_packages(&query).await
    } else {
        api.linkgrabber().query_packages(&query).await
    };
    Ok(packages
        .map_err(failed)?
        .into_iter()
        .filter(|package| in_folder(&package.save_to, folder))
        .map(|package| package.uuid)
        .collect())
}

async fn sleep(ctx: &TaskCtx, duration: Duration) -> Result<(), TaskError> {
    ctx.cancel.run_until_cancelled(tokio::time::sleep(duration)).await.ok_or(TaskError::Cancelled)?;
    Ok(())
}

impl Provider for Jd {
    fn id(&self) -> &str {
        "jdownloader"
    }

    fn requires(&self) -> &[&str] {
        &["java", "JDownloader.jar"]
    }
}

#[async_trait]
impl DaemonOptions for Jd {
    async fn current(&self) -> Result<Vec<(String, String)>, TaskError> {
        Ok(Vec::new())
    }

    async fn apply(&self, _: &[(String, String)]) -> Result<(), TaskError> {
        Ok(())
    }

    async fn sync(&self) -> Result<(), TaskError> {
        sync::run(self).await
    }
}

#[async_trait]
impl Downloader for Jd {
    fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
        match source {
            Source::Url(_) | Source::DlcFile(_) => Accept::Yes(0),
            _ => Accept::No,
        }
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let session = ctx.cancel.run_until_cancelled(self.daemon.acquire()).await.ok_or(TaskError::Cancelled)??;
        let api = Arc::new(Api::connect(session.port).map_err(failed)?);
        self.controls.store(Arc::clone(&api));
        if !self.registered.swap(true, Ordering::Relaxed) {
            throttle::register("jd", self.controls.clone());
        }
        let running = self.any_active();
        let _entry = self.enter(ctx.id);
        let (folder, collected) = {
            let _locked = self.lock.lock().await;
            let default = add::add(&api, job, running, self.allow_private_urls).await?;
            let folder = task_folder(&ctx.folder);
            let collected = collect::collect(&api, &default, &folder).await?;
            (folder, collected)
        };
        ctx.progress.set_total(collected.size);
        ctx.progress.update_detail(|d| d.engine = "JDownloader v2".to_owned());
        let mut packages = collected.packages.clone();
        let mut cleanup = Cleanup::new(Arc::clone(&api), packages.clone());
        let started = async {
            if job.opts.select {
                packages = select::ask(&api, ctx, &folder, std::mem::take(&mut packages)).await?;
                cleanup.set_ids(packages.clone());
            }
            let waited = !job.start.is_open();
            job.start.wait(ctx).await?;
            packages = start::run(&api, job, ctx, waited, &folder, &collected, packages).await?;
            cleanup.set_ids(packages.clone());
            Ok::<Vec<i64>, TaskError>(packages)
        };
        let outcome = match started.await {
            Ok(ids) => to_the_end(&api, ctx, &folder, ids, &mut cleanup).await,
            Err(error) => Err(error),
        };
        match outcome {
            Ok(downloaded) => {
                cleanup.disarm();
                Ok(downloaded)
            }
            Err(error) => {
                cleanup.remove().await;
                Err(error)
            }
        }
    }

    fn daemon_options(&self) -> Option<&dyn DaemonOptions> {
        Some(self)
    }

    fn adds_stopped(&self) -> bool {
        true
    }
}

async fn to_the_end(
    api: &Api,
    ctx: &TaskCtx,
    folder: &str,
    ids: Vec<i64>,
    cleanup: &mut Cleanup,
) -> Result<Downloaded, TaskError> {
    sleep(ctx, Duration::from_secs(2)).await?;
    start::fixups(api, &ids).await?;
    let ids = poll(api, ctx, folder, ids, cleanup).await?;
    finish::complete(api, ctx, &ids).await
}

async fn poll(
    api: &Api,
    ctx: &TaskCtx,
    folder: &str,
    mut ids: Vec<i64>,
    cleanup: &mut Cleanup,
) -> Result<Vec<i64>, TaskError> {
    let query = PackageQuery { finished: true, save_to: true, ..PackageQuery::default() };
    let mut info = status::Info::default();
    let mut lost = false;
    loop {
        sleep(ctx, Duration::from_secs(3)).await?;
        let packages = match api.downloads().query_packages(&query).await {
            Ok(packages) => packages,
            Err(error) => {
                tracing::warn!(%error, "JDownloader's listener query failed");
                lost = true;
                continue;
            }
        };
        let restarted = std::mem::take(&mut lost);
        if restarted {
            lost = api.downloads().force_download(&[], &ids).await.is_err();
        }
        let finished: HashMap<i64, bool> = packages.iter().map(|package| (package.uuid, package.finished)).collect();
        let known = ids.clone();
        ids.retain(|id| finished.contains_key(id));
        if ids.is_empty() {
            ids = packages
                .iter()
                .filter(|package| in_folder(&package.save_to, folder))
                .map(|package| package.uuid)
                .collect();
        }
        if ids.is_empty() {
            _ = api.downloads().remove_links(&[], &known).await;
            return Err(if restarted {
                TaskError::failed("dl_jd.lost", "JDownloader stopped and lost this download")
            } else {
                TaskError::failed("dl_jd.removed", "Download removed manually!")
            });
        }
        cleanup.set_ids(ids.clone());
        if ids.iter().all(|id| finished.get(id) == Some(&true)) {
            return Ok(ids);
        }
        info = status::poll(api, &ids, &info).await;
        status::report(ctx, &info);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_testkit::Env;
    use rmlx_types::{DownloadJob, Downloader, FileKind, Source, TaskError};
    use serde_json::{Value, json};

    use super::{Cleanup, Jd, poll, task_folder};
    use crate::download::api::Api;
    use crate::download::testing::Fake;

    fn answers(fake: &Fake, folder: &str, polls: &[Value]) {
        fake.answer("/config/get", json!("/dl"));
        fake.answer("/linkgrabberv2/isCollecting", json!(false));
        fake.answer(
            "/linkgrabberv2/queryPackages",
            json!([{ "uuid": 1, "name": "pkg", "saveTo": "/dl/pkg", "bytesTotal": 300, "onlineCount": 1 }]),
        );
        fake.answer("/downloadsV2/queryLinks", json!([]));
        fake.answer("/downloadsV2/queryPackages", json!([]));
        fake.answer("/downloadsV2/queryPackages", json!([{ "uuid": 1, "saveTo": folder }]));
        for answer in polls {
            fake.answer("/downloadsV2/queryPackages", answer.clone());
        }
    }

    fn package(folder: &str, bytes: u64, finished: bool) -> Value {
        json!([{
            "uuid": 1, "saveTo": folder, "name": "pkg", "status": "downloading", "finished": finished,
            "bytesLoaded": bytes, "bytesTotal": 300, "speed": 50, "enabled": true, "hosts": "h"
        }])
    }

    #[tokio::test(start_paused = true)]
    async fn a_one_package_job_runs_from_add_to_the_end() {
        let fake = Fake::start();
        let env = Env::start().await.unwrap();
        let ctx = env.ctx();
        let folder = task_folder(&ctx.folder);
        answers(&fake, &folder, &[package(&folder, 100, false), package(&folder, 300, true)]);
        std::fs::create_dir_all(ctx.folder.join("pkg")).unwrap();
        env.file("pkg/a.mkv", 300).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("pkg/a.mkv", ctx.folder.join("link.mkv")).unwrap();
        let jd = Jd::fixed(fake.port, false);

        let out = jd.download(&DownloadJob::owner(Source::DlcFile(b"dlc".to_vec())), &ctx).await.unwrap();

        let files = &out.files.files;
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, std::path::PathBuf::from("pkg").join("a.mkv"));
        assert_eq!((files[0].size, files[0].kind), (300, FileKind::Other));
        let removed = &fake.calls("/downloadsV2/removeLinks")[0]["params"];
        assert_eq!(*removed, json!([[], [1]]));
        assert_eq!(fake.calls("/downloadsV2/removeLinks").len(), 1);
        let snapshot = ctx.progress.snapshot();
        assert_eq!((snapshot.total, snapshot.done, snapshot.speed), (300, 300, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn b_a_cancel_mid_poll_removes_the_packages_from_both_lists() {
        let fake = Fake::start();
        let env = Env::start().await.unwrap();
        let ctx = env.ctx();
        let cancel = ctx.cancel.clone();
        let folder = task_folder(&ctx.folder);
        answers(&fake, &folder, &[package(&folder, 100, false)]);
        let jd = Jd::fixed(fake.port, false);
        let job = DownloadJob::owner(Source::DlcFile(b"dlc".to_vec()));

        let (out, ()) = tokio::join!(jd.download(&job, &ctx), async {
            fake.wait_called("/downloadsV2/queryLinks").await;
            cancel.cancel();
        });

        assert_eq!(out.unwrap_err(), TaskError::Cancelled);
        let removed = |path: &str| {
            let params = &fake.calls(path)[0]["params"];
            (params[0].to_string(), params[1].to_string())
        };
        assert_eq!(removed("/linkgrabberv2/removeLinks"), ("[]".to_owned(), "[1]".to_owned()));
        assert_eq!(removed("/downloadsV2/removeLinks"), ("[]".to_owned(), "[1]".to_owned()));
    }

    #[tokio::test(start_paused = true)]
    async fn d_a_package_lost_by_a_restart_says_so() {
        let fake = Fake::start();
        fake.answer("/downloadsV2/queryPackages", json!("stopped"));
        fake.answer("/downloadsV2/queryPackages", json!([]));
        let api = Arc::new(Api::connect(fake.port).unwrap());
        let env = Env::start().await.unwrap();
        let mut cleanup = Cleanup::new(Arc::clone(&api), vec![1]);

        let error = poll(&api, &env.ctx(), "/down/1", vec![1], &mut cleanup).await.unwrap_err();

        assert_eq!(error, TaskError::failed("dl_jd.lost", "JDownloader stopped and lost this download"));
        cleanup.disarm();
    }

    #[tokio::test(start_paused = true)]
    async fn c_a_package_gone_from_the_download_list_fails_removed() {
        let fake = Fake::start();
        fake.answer("/downloadsV2/queryPackages", json!([{ "uuid": 9, "saveTo": "/elsewhere" }]));
        let api = Api::connect(fake.port).unwrap();
        let env = Env::start().await.unwrap();
        let mut cleanup = Cleanup::new(Arc::new(Api::connect(fake.port).unwrap()), vec![1]);

        let error = poll(&api, &env.ctx(), "/down/1", vec![1], &mut cleanup).await.unwrap_err();

        assert_eq!(error, TaskError::failed("dl_jd.removed", "Download removed manually!"));
        let removed = &fake.calls("/downloadsV2/removeLinks")[0]["params"];
        assert_eq!(*removed, json!([[], [1]]));
        cleanup.disarm();
    }
}
