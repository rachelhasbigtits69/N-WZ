//! Tests of a torrent sent in rounds through the real store: a crash or a restart between rounds repeats none and
//! counts no byte twice, and a later round's failure or cancel first tells what was sent. `Show`: three files of 1 GiB,
//! one a round, each waiting for a permit.

use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_store::StoredTask;
use rmlx_types::{
    Accept, Destination, DownloadJob, Downloaded, Downloader, EngineHint, Event, FileEntry, FileKind, FileSet, Left,
    More, Provider, SentFile, Source, TaskCtx, TaskError, TaskId, TaskOptions, TaskSpec, UploadJob, Uploaded, Uploader,
};
use tokio::sync::Semaphore;

use super::next;
use crate::core::tests::{Extra, Setup, USER, actor, setup_on, spec};
use crate::runtime::lifecycle::{Daemons, SHUTDOWN_LIMIT, recover, shut_down};

const NAMES: [&str; 3] = ["a", "b", "c"];
const GIB: u64 = 1 << 30;

#[derive(Clone)]
struct Show {
    left: Vec<usize>,
    rounds: Arc<Semaphore>,
    sent: Arc<Mutex<Vec<String>>>,
}

impl Provider for Show {
    fn id(&self) -> &str {
        "torrent"
    }
}

#[async_trait]
impl Downloader for Show {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let left = job.left.as_ref().map_or_else(|| vec![0, 1, 2], |left| left.files.clone());
        Box::new(Self { left, ..self.clone() }).next(ctx).await
    }
}

#[async_trait]
impl More for Show {
    fn left(&self) -> Left {
        Left { torrent: "show".into(), files: self.left.clone(), total: 3 * GIB, count: 3 }
    }
    async fn next(mut self: Box<Self>, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        ctx.progress.set_total(3 * GIB);
        self.rounds.acquire().await.map_err(|_| TaskError::failed("torrent.dead", ""))?.forget();
        let name = NAMES[self.left.remove(0)];
        tokio::fs::write(ctx.folder.join(name), b"x").await.unwrap();
        let more = (!self.left.is_empty()).then_some(self as Box<dyn More>);
        Ok(Downloaded { files: FileSet::from(vec![FileEntry::new(name, GIB, FileKind::Other)]), seed: None, more })
    }
}

#[async_trait]
impl Uploader for Show {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(9)
    }
    async fn upload(&self, job: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        let name = job.files.files[0].path.to_string_lossy().into_owned();
        self.sent.lock().unwrap().push(name.clone());
        let link = Some(format!("https://t.me/c/1/{name}"));
        Ok(Uploaded {
            files: vec![SentFile { name, chat: None, message: 1, link }],
            file_count: 1,
            ..Uploaded::default()
        })
    }
}

async fn bot(dir: tempfile::TempDir) -> (Setup, Show) {
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    let show = Show { left: Vec::new(), rounds: Arc::new(Semaphore::new(0)), sent: Arc::default() };
    let extra = Extra {
        downloaders: vec![Arc::new(show.clone()) as _],
        uploaders: vec![Arc::new(show.clone()) as _],
        ..Extra::default()
    };
    let s = setup_on(dir, store, "DAILY_TASK_LIMIT = 1\nDAILY_LEECH_LIMIT = 4", Vec::new(), extra).await;
    s.gate.add_permits(100);
    (s, show)
}

fn show() -> TaskSpec {
    let opts = TaskOptions { stream: Some(1), ..TaskOptions::default() };
    TaskSpec { opts, dest: Destination::leech(), ..spec(USER) }
}

async fn stored(s: &Setup, id: TaskId, files: usize) {
    let wait = async {
        loop {
            let task = s.store.load::<StoredTask>(id).await.unwrap();
            if task.and_then(|t| t.sent).is_some_and(|sent| sent.uploaded.files.len() == files) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await.expect("the round is stored");
}

#[tokio::test]
async fn a_restart_between_rounds_sends_only_the_rest_and_lists_every_file() {
    for crash in [true, false] {
        let (s, first) = bot(tempfile::tempdir().unwrap()).await;
        let mut id = s.core.submit(&actor(USER), None, show()).await.unwrap();
        first.rounds.add_permits(1);
        stored(&s, id, 1).await;
        let (mut s, mut last) = (s, first);
        for sent in 1..3 {
            let stopped = if crash { Vec::new() } else { s.core.stop_tasks() };
            if !crash {
                let stop = async { stopped };
                shut_down(stop, &*s.store, &s.core.tasks.events, &Daemons::default(), SHUTDOWN_LIMIT).await.unwrap();
            }
            (s, last) = bot(s._dir).await;
            let tasks = recover(&*s.store, s._dir.path(), &s._dir.path().join("downloads")).await.unwrap();
            assert_eq!(tasks.len(), 1);
            id = s.core.resume(&actor(USER), None, &tasks[0]).await.unwrap();
            stored(&s, id, sent).await;
            if sent == 1 {
                last.rounds.add_permits(1);
                stored(&s, id, 2).await;
                assert_eq!(*last.sent.lock().unwrap(), ["b"]);
            }
        }
        let mut rx = s.core.events();
        last.rounds.add_permits(1);
        let (uploaded, size) = loop {
            match next(&s.core, &mut rx).await {
                Event::TaskUploaded { uploaded, size, .. } => break (uploaded, size),
                Event::TaskAdded(_) | Event::TaskChanged(_) => {}
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(*last.sent.lock().unwrap(), ["c"]);
        assert_eq!(uploaded.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), NAMES);
        assert_eq!((uploaded.file_count, size), (3, 3 * GIB));
        while !matches!(next(&s.core, &mut rx).await, Event::TaskDone { .. }) {}
        let used = s.core.used_today(USER).await.unwrap();
        assert_eq!((used.tasks, used.leeched), (1, 3 * GIB));
        assert!(s.store.load_all::<StoredTask>().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_later_rounds_failure_or_cancel_first_tells_what_was_sent() {
    for (rounds, cancel) in [(0, false), (1, false), (1, true), (2, false)] {
        let (s, show) = bot(tempfile::tempdir().unwrap()).await;
        let mut rx = s.core.events();
        let id = s.core.submit(&actor(USER), None, self::show()).await.unwrap();
        show.rounds.add_permits(rounds);
        if rounds > 0 {
            stored(&s, id, rounds).await;
        }
        if cancel {
            s.core.cancel(&actor(USER), None, id).await.unwrap()
        } else {
            show.rounds.close()
        }
        let mut told = None;
        let end = loop {
            match next(&s.core, &mut rx).await {
                Event::TaskAdded(_) | Event::TaskChanged(_) => {}
                Event::TaskPartSent { uploaded, size, .. } => told = Some((uploaded, size)),
                end => break end,
            }
        };
        assert!(if cancel { end == Event::TaskCancelled(id) } else { matches!(end, Event::TaskFailed { .. }) });
        let files = told.map(|(uploaded, size)| (uploaded.files.len(), uploaded.file_count as usize, size));
        assert_eq!(files, (rounds > 0).then_some((rounds, rounds, rounds as u64 * GIB)));
        assert_eq!(s.store.load::<StoredTask>(id).await.unwrap(), None);
    }
}

#[tokio::test]
async fn a_restart_then_a_dead_torrent_still_tells_what_was_sent_before() {
    let (s, first) = bot(tempfile::tempdir().unwrap()).await;
    let id = s.core.submit(&actor(USER), None, show()).await.unwrap();
    first.rounds.add_permits(1);
    stored(&s, id, 1).await;
    let task = s.store.load::<StoredTask>(id).await.unwrap().unwrap();
    let (s, last) = bot(s._dir).await;
    last.rounds.close();
    let mut rx = s.core.events();
    s.core.resume(&actor(USER), None, &task).await.unwrap();
    let uploaded = loop {
        match next(&s.core, &mut rx).await {
            Event::TaskPartSent { uploaded, .. } => break uploaded,
            Event::TaskAdded(_) | Event::TaskChanged(_) => {}
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(uploaded.files[0].link.as_deref(), Some("https://t.me/c/1/a"));
    assert!(matches!(next(&s.core, &mut rx).await, Event::TaskFailed { .. }));
}

#[test]
fn the_record_of_thousands_of_sent_files_stays_far_under_mongodbs_16_mib() {
    let file = |n| SentFile {
        name: format!("Some.Show.S01E{n:04}.1080p.WEB-DL.DDP5.1.H.264-GROUP.mkv"),
        chat: None,
        message: n,
        link: Some(format!("https://t.me/c/1234567890/{n}")),
    };
    let uploaded = Uploaded { files: (0..5000).map(file).collect(), ..Uploaded::default() };
    let bytes = serde_json::to_vec(&uploaded).unwrap().len();
    assert!(bytes < 1 << 20, "{bytes}");
}
