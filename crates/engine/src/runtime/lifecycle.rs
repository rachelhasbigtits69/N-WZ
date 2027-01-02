//! Task lifecycle driver and persistence of unfinished tasks. `persist`, `record`: store live tasks, without torrent,
//! NZB or DLC bytes; `recover`: at startup kills recorded daemons, deletes task folders, returns unfinished tasks;
//! `remove_task_folders`: only task-id folders; `Daemons`: ticks and stops supervisors; `shut_down`: stops tasks,
//! writes them back and closes the store, within a time limit.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rmlx_store::{Store, StoreError, StoredTask};
use rmlx_tools::Supervisor;
use rmlx_types::{Event, Sent, Source, State, TaskId, TaskSpec};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::runtime::events::Events;

pub const SHUTDOWN_LIMIT: Duration = Duration::from_secs(20);

#[derive(Debug, Error)]
pub enum LifecycleError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("shutdown took longer than {0:?}")]
    Timeout(Duration),
}

pub async fn persist(
    store: &dyn Store,
    id: TaskId,
    spec: &TaskSpec,
    state: State,
    paid: u64,
    sent: Option<Sent>,
) -> Result<(), StoreError> {
    if state.is_terminal() {
        store.remove::<StoredTask>(id).await
    } else {
        store.save(&record(id, spec, state, paid, sent)).await
    }
}

pub(crate) fn record(id: TaskId, spec: &TaskSpec, state: State, paid: u64, sent: Option<Sent>) -> StoredTask {
    fn stripped(source: &Source) -> Source {
        match source {
            Source::TorrentFile(_) => Source::TorrentFile(Vec::new()),
            Source::NzbFile(_) => Source::NzbFile(Vec::new()),
            Source::DlcFile(_) => Source::DlcFile(Vec::new()),
            Source::Bulk(sources) => Source::Bulk(sources.iter().map(stripped).collect()),
            other => other.clone(),
        }
    }
    let spec = TaskSpec {
        owner: spec.owner,
        origin: spec.origin.clone(),
        source: stripped(&spec.source),
        engine: spec.engine.clone(),
        opts: spec.opts.clone(),
        dest: spec.dest.clone(),
    };
    StoredTask { id, spec, state, paid, sent }
}

pub async fn recover(store: &dyn Store, data: &Path, downloads: &Path) -> Result<Vec<StoredTask>, LifecycleError> {
    let mut tasks: Vec<StoredTask> = store.load_all().await?;
    tasks.iter_mut().for_each(|task| task.spec.opts.merge = None);
    let (run, downloads) = (data.join("run"), downloads.to_owned());
    tokio::task::spawn_blocking(move || {
        rmlx_tools::clean_stale(&run)?;
        remove_task_folders(&downloads)
    })
    .await
    .map_err(io::Error::other)??;
    for task in &tasks {
        if let Err(error) = store.remove::<StoredTask>(task.id).await {
            tracing::warn!(%error, task = %task.id, "an unfinished task's record wasn't removed");
        }
    }
    Ok(tasks)
}

fn remove_task_folders(downloads: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(downloads) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_str().is_some_and(|name| name.parse::<u64>().is_ok())
            && entry.file_type()?.is_dir()
            && let Err(error) = fs::remove_dir_all(entry.path())
        {
            tracing::warn!(%error, folder = %entry.path().display(), "a stopped task's folder wasn't deleted");
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct Daemons(Mutex<Vec<Arc<Supervisor>>>);

impl Daemons {
    pub fn add(&self, supervisor: Arc<Supervisor>) {
        self.list().push(supervisor);
    }

    pub async fn run(&self, period: Duration, stop: &CancellationToken) {
        let mut every = tokio::time::interval(period);
        while stop.run_until_cancelled(every.tick()).await.is_some() {
            let all = self.list().clone();
            for supervisor in all {
                if let Err(error) = supervisor.tick().await {
                    tracing::warn!(%error, "a daemon didn't restart; the next tick retries");
                }
            }
        }
    }

    fn stop(&self) {
        self.list().clear();
    }

    fn list(&self) -> MutexGuard<'_, Vec<Arc<Supervisor>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub async fn shut_down(
    stop_tasks: impl Future<Output = Vec<StoredTask>>,
    store: &dyn Store,
    events: &Events,
    daemons: &Daemons,
    limit: Duration,
) -> Result<(), LifecycleError> {
    let steps = async {
        let mut saved = Ok(());
        for task in &stop_tasks.await {
            saved = saved.and(store.save(task).await);
        }
        events.emit(Event::Notice { key: "core.restarting".into() });
        daemons.stop();
        store.close().await;
        Ok(saved?)
    };
    tokio::time::timeout(limit, steps).await.map_err(|_| LifecycleError::Timeout(limit))?
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;
    use std::time::Duration;

    use rmlx_store::{Store, StoredTask};
    use rmlx_types::{
        Destination, EngineHint, Event, Origin, Secret, Source, State, StepId, TaskId, TaskOptions, TaskSpec, UserId,
    };

    use super::{Daemons, LifecycleError, SHUTDOWN_LIMIT, persist, recover, shut_down};
    use crate::config::i18n::I18n;
    use crate::runtime::events::Events;
    use crate::testing::Faulty;

    fn spec() -> TaskSpec {
        TaskSpec {
            owner: UserId(1),
            origin: Origin::Api { token: 1 },
            source: Source::Magnet("magnet:?xt=urn:btih:abc".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions::default(),
            dest: Destination::Mega,
        }
    }

    async fn store(data: &std::path::Path) -> Arc<dyn Store> {
        rmlx_store::open(data, None, "rmlx").await.unwrap()
    }

    #[tokio::test]
    async fn after_a_crash_unfinished_tasks_are_reported_once_and_task_folders_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let (data, downloads) = (dir.path().join("data"), dir.path().join("downloads"));
        fs::create_dir_all(&data).unwrap();
        let s = store(&data).await;
        persist(&*s, TaskId(1), &spec(), State::Downloading, 0, None).await.unwrap();
        persist(&*s, TaskId(1), &spec(), State::Processing(StepId::Extract), 0, None).await.unwrap();
        persist(&*s, TaskId(2), &spec(), State::Uploading, 0, None).await.unwrap();
        persist(&*s, TaskId(2), &spec(), State::Done, 0, None).await.unwrap();
        for folder in ["1", "2", "7"] {
            fs::create_dir_all(downloads.join(folder).join("part")).unwrap();
        }
        fs::write(downloads.join("notes.txt"), "kept").unwrap();
        fs::create_dir_all(downloads.join("Holiday photos")).unwrap();
        drop(s);

        let s = store(&data).await;
        let tasks = recover(&*s, &data, &downloads).await.unwrap();
        let found: Vec<_> = tasks.iter().map(|t| (t.id, t.state)).collect();
        assert_eq!(found, [(TaskId(1), State::Processing(StepId::Extract))]);
        let mut left: Vec<_> = fs::read_dir(&downloads).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["Holiday photos", "notes.txt"]);
        assert!(recover(&*s, &data, &downloads).await.unwrap().is_empty(), "reported once");
    }

    #[tokio::test]
    async fn a_stored_task_keeps_no_torrent_nzb_or_dlc_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path()).await;
        let url = Source::Url(Secret::new("https://example.com/a"));
        let bulk = Source::Bulk(vec![Source::NzbFile(vec![1; 4096]), Source::DlcFile(vec![1; 64]), url.clone()]);
        let sources = [(1, Source::TorrentFile(vec![1; 4096])), (2, bulk), (3, Source::DlcFile(vec![1; 64]))];
        for (id, source) in sources {
            persist(&*s, TaskId(id), &TaskSpec { source, ..spec() }, State::Downloading, 0, None).await.unwrap();
        }
        let stored = async |id| s.load::<StoredTask>(id).await.unwrap().unwrap().spec.source;
        assert_eq!(stored(1).await, Source::TorrentFile(vec![]));
        assert_eq!(stored(2).await, Source::Bulk(vec![Source::NzbFile(vec![]), Source::DlcFile(vec![]), url]));
        assert_eq!(stored(3).await, Source::DlcFile(vec![]));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_task_folder_in_use_does_not_stop_the_start() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (s, downloads) = (store(dir.path()).await, dir.path().join("downloads"));
        for folder in ["1", "2"] {
            fs::create_dir_all(downloads.join(folder)).unwrap();
            fs::write(downloads.join(folder).join("a.bin"), "x").unwrap();
        }
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(downloads.join("1/a.bin")).unwrap();
        recover(&*s, dir.path(), &downloads).await.unwrap();
        assert!(!downloads.join("2").exists(), "the other folders still go");
        drop(held);
    }

    #[tokio::test]
    async fn recover_still_reports_the_tasks_when_their_records_cant_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path()).await;
        persist(&*s, TaskId(1), &spec(), State::Downloading, 0, None).await.unwrap();
        let faulty = Faulty { fail_deletes: true, ..Faulty::new(s) };
        let tasks = recover(&faulty, dir.path(), &dir.path().join("downloads")).await.unwrap();
        assert_eq!(tasks.iter().map(|t| t.id).collect::<Vec<_>>(), [TaskId(1)]);
    }

    #[tokio::test]
    async fn shutdown_writes_the_running_tasks_back_notifies_and_closes_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path()).await;
        let events = Events::new(4);
        let mut rx = events.subscribe();
        let running = StoredTask { id: TaskId(3), spec: spec(), state: State::Uploading, paid: 5, sent: None };
        let stop = async { vec![running.clone()] };
        shut_down(stop, &*s, &events, &Daemons::default(), SHUTDOWN_LIMIT).await.unwrap();

        assert_eq!(*rx.try_recv().unwrap(), Event::Notice { key: "core.restarting".into() });
        I18n::embedded().unwrap().text("en", "core.restarting", &[]).unwrap();
        assert!(s.load::<StoredTask>(3).await.is_err(), "the store is closed");
        drop(s);
        assert_eq!(store(dir.path()).await.load::<StoredTask>(3).await.unwrap(), Some(running));
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_gives_up_at_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path()).await;
        let hung = std::future::pending();
        let result = shut_down(hung, &*s, &Events::new(1), &Daemons::default(), SHUTDOWN_LIMIT).await;
        assert!(matches!(result, Err(LifecycleError::Timeout(limit)) if limit == Duration::from_secs(20)));
    }
}
