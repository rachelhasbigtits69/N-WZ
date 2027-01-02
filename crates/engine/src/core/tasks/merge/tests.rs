//! Tests of `-m` merging: one upload, cancelled items, escaping folders and a lone folder.

use std::sync::Arc;

use rmlx_types::{Event, Merge, Source, State, TaskId, TaskOptions, TaskSpec, UserId};
use tokio::sync::broadcast;

use crate::core::tasks::tests::next;
use crate::core::tests::{Setup, USER, actor, setup, spec};

fn item(owner: UserId, file: &str, total: u32) -> TaskSpec {
    TaskSpec {
        source: Source::Magnet(format!("merge:{file}")),
        opts: TaskOptions {
            folder: Some("F".into()),
            merge: Some(Merge { group: "g".into(), total }),
            ..TaskOptions::default()
        },
        ..spec(owner)
    }
}

async fn driven(s: &Setup, rx: &mut broadcast::Receiver<Arc<Event>>, task: TaskId) -> Event {
    loop {
        match next(&s.core, rx).await {
            Event::TaskChanged(id) => {
                if s.core.task(id).is_some_and(|t| t.state != State::QueuedUpload) {
                    s.gate.add_permits(1);
                }
            }
            ended @ (Event::TaskDone { task: id, .. }
            | Event::TaskFailed { task: id, .. }
            | Event::TaskCancelled(id))
                if id == task =>
            {
                return ended;
            }
            _ => {}
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_merged_multi_uploads_once() {
    let s = setup().await;
    let mut rx = s.core.events();
    s.core.submit(&actor(USER), None, item(USER, "a", 3)).await.unwrap();
    s.core.submit(&actor(USER), None, item(USER, "b", 2)).await.unwrap();
    s.core.submit(&actor(USER), None, item(USER, "a", 1)).await.unwrap();
    let (mut waiting, mut done) = (Vec::new(), Vec::new());
    while waiting.len() + done.len() < 3 {
        match next(&s.core, &mut rx).await {
            Event::TaskChanged(id) => {
                if s.core.task(id).is_some_and(|t| t.state != State::QueuedUpload) {
                    s.gate.add_permits(1);
                }
            }
            Event::TaskFailed { task, key, .. } => {
                assert_eq!(key.as_str(), "pipeline.merge_waiting", "task {task}");
                waiting.push(task);
            }
            Event::TaskDone { task, .. } => done.push(task),
            Event::TaskAdded(_) | Event::TaskUploaded { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!((waiting.len(), done.len()), (2, 1), "two wait, one uploads");
    let last = done[0];
    assert!(waiting.iter().all(|task| *task != last) && waiting[0] != waiting[1]);
    let jobs = s.jobs.lock().unwrap();
    assert_eq!(jobs.len(), 1);
    let (name, files) = &jobs[0];
    assert_eq!(name, "F");
    assert_eq!(files.len(), 3, "{files:?}");
    assert_eq!(files.iter().filter(|f| *f == "a").count(), 1);
    assert_eq!(files.iter().filter(|f| *f == "b").count(), 1);
    assert_eq!(files.iter().filter(|f| f.ends_with("-a") && *f != "a").count(), 1, "the clash is renamed");
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_item_leaves_the_merge() {
    let s = setup().await;
    let mut rx = s.core.events();
    let first = s.core.submit(&actor(USER), None, item(USER, "a", 2)).await.unwrap();
    let held = TaskSpec { source: Source::Magnet("held".into()), ..item(USER, "b", 1) };
    let second = s.core.submit(&actor(USER), None, held).await.unwrap();
    let moved = loop {
        match next(&s.core, &mut rx).await {
            Event::TaskFailed { task, key, .. } => break (task, key),
            Event::TaskAdded(_) | Event::TaskChanged(_) | Event::TaskUploaded { .. } => {}
            other => panic!("{other:?}"),
        }
    };
    assert_eq!((moved.0, moved.1.as_str()), (first, "pipeline.merge_waiting"));
    s.core.cancel(&actor(USER), None, second).await.unwrap();
    while next(&s.core, &mut rx).await != Event::TaskCancelled(second) {}
    let third = s.core.submit(&actor(USER), None, item(USER, "c", 1)).await.unwrap();
    assert!(matches!(driven(&s, &mut rx, third).await, Event::TaskDone { .. }));
    let jobs = s.jobs.lock().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0], ("F".to_owned(), vec!["c".to_owned()]));
}

#[tokio::test(start_paused = true)]
async fn a_folder_that_escapes_the_task_folder_is_ignored() {
    let s = setup().await;
    let mut rx = s.core.events();
    let mut task = item(USER, "a", 5);
    task.opts.folder = Some("../x".into());
    let id = s.core.submit(&actor(USER), None, task).await.unwrap();
    assert!(matches!(driven(&s, &mut rx, id).await, Event::TaskDone { .. }));
    let jobs = s.jobs.lock().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0], ("a".to_owned(), vec!["a".to_owned()]));
}

#[tokio::test(start_paused = true)]
async fn a_lone_folder_uploads_named_after_it() {
    let s = setup().await;
    let mut rx = s.core.events();
    let mut task = item(USER, "a", 1);
    task.opts.merge = None;
    let id = s.core.submit(&actor(USER), None, task).await.unwrap();
    assert!(matches!(driven(&s, &mut rx, id).await, Event::TaskDone { .. }));
    let jobs = s.jobs.lock().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0], ("F".to_owned(), vec!["a".to_owned()]));
}
