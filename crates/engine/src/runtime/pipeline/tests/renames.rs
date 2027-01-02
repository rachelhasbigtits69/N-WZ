//! Tests that an advisor's renames stay safe, time out, and leave seeded files alone.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{Advisor, EngineHint, Executor, FileSet, Seed, TaskId, TaskView};

use super::{Log, Recording, has, names, probing_with, settle, spec, written};
use crate::runtime::pipeline::{Host as _, Pipeline, names::rename};

struct Namer {
    names: Vec<(usize, &'static str)>,
    delay: Duration,
    calls: AtomicUsize,
}

#[async_trait]
impl Advisor for Namer {
    async fn names(&self, _: TaskView<'_>, _: &FileSet) -> Vec<(usize, String)> {
        self.calls.fetch_add(1, SeqCst);
        tokio::time::sleep(self.delay).await;
        self.names.iter().map(|&(i, n)| (i, n.to_owned())).collect()
    }
}

fn namer(names: Vec<(usize, &'static str)>, delay: Duration) -> Namer {
    Namer { names, delay, calls: AtomicUsize::new(0) }
}

async fn run(namer: Namer, named: bool) -> (Vec<String>, usize) {
    let host = Recording::new(Log::default());
    let ctx = host.ctx(TaskId(1)).unwrap();
    let files = ["a.1080p.WEB.mkv", "sub/b.srt", "c.mkv"].map(|n| written(&ctx, n, None));
    let mut task = spec(EngineHint::Auto);
    if named {
        task.opts.name = Some("mine".into());
    }
    let view = TaskView { spec: &task, settings: &*ctx.settings };
    let files = rename(&namer, view, &ctx, FileSet::from(files.to_vec())).await;
    for file in &files.files {
        assert!(ctx.folder.join(&file.path).is_file(), "{file:?}");
    }
    let names = names(&files).iter().map(|n| n.replace('\\', "/")).collect();
    (names, namer.calls.load(SeqCst))
}

fn unsafe_names() -> Vec<(usize, &'static str)> {
    vec![(0, "Show S01E01.mkv"), (1, "../x.srt"), (2, "Show S01E01.mkv"), (2, "c.exe"), (2, "a/d.mkv")]
}

#[tokio::test]
async fn the_advisor_names_the_files_inside_their_folders() {
    let (names, calls) = run(namer(unsafe_names(), Duration::ZERO), false).await;
    assert_eq!((names, calls), (vec!["Show S01E01.mkv".into(), "sub/x.srt".into(), "d.mkv".into()], 1));
}

#[tokio::test(start_paused = true)]
async fn a_slow_advisor_or_the_n_flag_leaves_the_names() {
    let original: Vec<String> = vec!["a.1080p.WEB.mkv".into(), "sub/b.srt".into(), "c.mkv".into()];
    assert_eq!(run(namer(unsafe_names(), Duration::from_secs(11)), false).await, (original.clone(), 1));
    assert_eq!(run(namer(unsafe_names(), Duration::ZERO), true).await, (original, 0));
}

#[tokio::test]
async fn the_upload_takes_the_new_name_but_seeded_files_keep_theirs() {
    let advisor = || Arc::new(namer(vec![(0, "Show S01E01.mkv")], Duration::ZERO)) as Arc<dyn Advisor>;
    let host = Arc::new(Recording::new(Log::default()));
    let plain = spec(EngineHint::Named("plain".into()));
    assert!(probing_with(&host, false, Pipeline::new(vec![], advisor())).execute(TaskId(2), plain).await.is_ok());
    assert!(has(&host.log, "2 uploaded Show S01E01.mkv"));

    let host = Arc::new(Recording::new(Log::default()));
    let mut seeding = spec(EngineHint::Named("plain".into()));
    seeding.opts.seed = Some(Seed { ratio: None, minutes: None });
    let executor = probing_with(&host, true, Pipeline::new(vec![], advisor()));
    let task = tokio::spawn(async move { executor.execute(TaskId(2), seeding).await });
    while !has(&host.log, "2 Seeding") {
        settle().await;
    }
    host.cancel.cancel();
    assert!(task.await.unwrap().is_ok());
    assert!(has(&host.log, "2 uploaded a.mkv"));
}
