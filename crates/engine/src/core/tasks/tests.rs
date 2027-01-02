//! Tests of task lifecycle, limits, queueing, permissions, prompts and cards.

use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::future::join_all;
use rmlx_store::{Collection, StoredTask};
use rmlx_types::{
    Accept, Actor, Answer, ChatRef, CloneJob, Cloner, Destination, EngineHint, Event, OptionValue, Origin, Prompt,
    Provider, Rename, Role, Secret, Source, State, StepId, Surface, TaskCtx, TaskError, TaskId, TaskOptions, TaskSpec,
    TgTarget, ThumbKind, Uploaded, UserId,
};
use tokio::sync::broadcast;

use super::driver::SIZE_POLL;
use crate::access::gates::{GateHook, Refusal, size_keys};
use crate::config::i18n::I18n;
use crate::core::tasks::TaskMode;
use crate::core::tests::{
    Extra, OTHER, OWNER, STRANGER, SUDO, USER, actor, downloading, setup, setup_extra, setup_on, setup_with, spec,
    start,
};
use crate::core::{Core, CoreError};
use crate::runtime::pipeline::Host as _;
use crate::runtime::prompts::AnswerError;
use crate::testing::Faulty;

mod rounds;

pub(super) async fn next(core: &Core, rx: &mut broadcast::Receiver<Arc<Event>>) -> Event {
    let wait = async {
        loop {
            core.tasks.events.tick();
            if let Ok(event) = rx.try_recv() {
                return (*event).clone();
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await.expect("an event")
}

fn state(core: &Core, id: TaskId) -> State {
    core.tasks.lock().live[&id].state
}

#[tokio::test]
async fn a_submitted_task_reaches_done_through_every_stage() {
    let s = setup().await;
    let mut rx = s.core.events();
    let id = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    assert_eq!(next(&s.core, &mut rx).await, Event::TaskAdded(id));
    let (mut seen, mut uploaded) = (Vec::new(), false);
    loop {
        match next(&s.core, &mut rx).await {
            Event::TaskChanged(changed) => {
                let state = state(&s.core, changed);
                seen.push(state);
                if state != State::QueuedUpload {
                    assert_eq!(s.store.load::<StoredTask>(id).await.unwrap().map(|t| t.state), Some(state));
                    s.gate.add_permits(1);
                }
            }
            Event::TaskUploaded { task, .. } => uploaded = task == id,
            Event::TaskDone { task, .. } => break assert!(task == id && uploaded, "TaskUploaded comes first"),
            other => panic!("{other:?}"),
        }
    }
    seen.retain(|s| *s != State::QueuedUpload);
    assert_eq!(seen, [State::Downloading, State::Processing(StepId::Extract), State::Uploading]);
    assert_eq!(s.core.list(&actor(USER), None, false).await.unwrap(), []);
    assert_eq!(s.store.load::<StoredTask>(id).await.unwrap(), None);
}

#[tokio::test]
async fn a_task_reaches_the_thumbnailer_and_the_prober_through_its_context() {
    let s = setup().await;
    let id = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    let ctx = s.core.tasks.lock().live[&id].ctx.clone();
    tokio::fs::create_dir_all(&ctx.folder).await.unwrap();
    let video = ctx.folder.join("a.mkv");
    tokio::fs::write(&video, b"x").await.unwrap();
    let thumb = ctx.media.as_ref().unwrap().thumbnail(&video, ThumbKind::MidFrame, &ctx).await.unwrap();
    assert!(thumb.starts_with(&ctx.folder));
    assert!(ctx.prober.as_ref().unwrap().probe(&video).await.is_ok());
    assert!(ctx.leech.is_none(), "a mirror has no leech limits");
}

#[tokio::test]
async fn preflight_refuses_before_any_download_and_part_limit_caps_the_leech() {
    let s = setup().await;
    let mut refused = spec(USER);
    refused.opts.name = Some("refused".into());
    assert_eq!(s.core.submit(&actor(USER), None, refused).await.unwrap_err().key(), "core.unavailable");
    assert!(s.core.tasks.lock().live.is_empty());

    let mut leech = spec(USER);
    leech.dest = Destination::leech();
    leech.opts.split_size = Some(3 << 30);
    let id = s.core.submit(&actor(USER), None, leech).await.unwrap();
    let limits = s.core.tasks.lock().live[&id].ctx.leech.unwrap();
    assert_eq!((limits.split_size, limits.max_split_size), (3 << 30, 4000 << 20));
}

#[tokio::test]
async fn a_destination_still_named_is_refused_naming_its_flag() {
    let s = setup().await;
    let named = |dest| TaskSpec { dest, ..spec(USER) };
    let dump = Destination::Telegram { chat: Some(TgTarget::Named("films".into())), copy: None, pm: None };
    for (dest, flag) in [(Destination::Named("mydrive".into()), "-up"), (dump, "-ud")] {
        let CoreError::Refused(refusal) = s.core.submit(&actor(USER), None, named(dest)).await.unwrap_err() else {
            panic!("not refused")
        };
        assert_eq!((refusal.key, refusal.args[0].1.as_str()), ("gate.unresolved_destination", flag));
    }
}

#[tokio::test]
async fn options_stored_as_sudo_are_refused_once_the_user_is_demoted() {
    let s = setup().await;
    let (owner, user) = (actor(OWNER), actor(USER));
    s.core.add_sudo(&owner, None, USER).await.unwrap();
    let options = Some(OptionValue::Str("{'proxy': 'socks5://h'}".into()));
    s.core.set_user_setting(&user, None, "YT_DLP_OPTIONS", options).await.unwrap();
    s.core.submit(&user, None, spec(USER)).await.unwrap();
    s.core.remove_sudo(&owner, None, USER).await.unwrap();
    let CoreError::Refused(refusal) = s.core.submit(&user, None, spec(USER)).await.unwrap_err() else {
        panic!("not refused")
    };
    assert_eq!((refusal.key, refusal.args[0].1.as_str()), ("gate.option_refused", "proxy"));
}

#[tokio::test]
async fn list_shows_each_tasks_origin_mode_name_and_time_from_the_clock() {
    let s = setup().await;
    let origin = Origin::Telegram { chat: ChatRef { chat: -100, thread: Some(7) }, message: 42 };
    let leech = TaskSpec {
        origin: origin.clone(),
        engine: EngineHint::Named("fake".into()),
        opts: TaskOptions { name: Some("a.mkv".into()), ..TaskOptions::default() },
        dest: Destination::leech(),
        ..spec(USER)
    };
    s.core.submit(&actor(USER), None, leech).await.unwrap();
    s.clock.advance(Duration::from_secs(5));
    s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    let listed = s.core.list(&actor(USER), None, false).await.unwrap();
    let shown: Vec<_> = listed.iter().map(|t| (&t.origin, t.mode, &t.engine, t.name.as_str(), t.added)).collect();
    let five = start() + Duration::from_secs(5);
    assert_eq!(
        shown,
        [
            (&origin, TaskMode::Leech, &EngineHint::Named("fake".into()), "a.mkv", start()),
            (&Origin::Api { token: 1 }, TaskMode::Mirror, &EngineHint::Auto, "", five),
        ]
    );
}

#[tokio::test]
async fn a_call_without_the_role_is_refused_before_anything_runs() {
    let s = setup().await;
    let mut rx = s.core.events();
    let refused = s.core.submit(&actor(STRANGER), None, spec(STRANGER)).await.unwrap_err();
    assert_eq!(refused.key(), "auth.no_role");
    let as_someone_else = s.core.submit(&actor(USER), None, spec(OTHER)).await.unwrap_err();
    assert_eq!(as_someone_else.key(), "auth.sudo_only");
    tokio::time::sleep(Duration::from_millis(20)).await;
    s.core.tasks.events.tick();
    assert!(rx.try_recv().is_err());
    assert_eq!(s.downloads.load(SeqCst), 0);
    assert!(s.store.load_all::<StoredTask>().await.unwrap().is_empty());
    assert_eq!(s.core.list(&actor(OWNER), None, true).await.unwrap(), []);
    assert_eq!(s.core.list(&actor(USER), None, true).await.unwrap(), [], "any role sees every task");
    assert_eq!(s.core.list(&actor(STRANGER), None, true).await.unwrap_err().key(), "auth.no_role");
}

#[tokio::test]
async fn only_the_owner_or_a_sudo_user_cancels_a_task_and_its_folder_goes() {
    let s = setup().await;
    let mut rx = s.core.events();
    let mine = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    let owners = s.core.submit(&actor(OWNER), None, spec(OWNER)).await.unwrap();
    while s.downloads.load(SeqCst) < 2 {
        next(&s.core, &mut rx).await;
    }
    let folder = s.core.tasks.lock().live[&mine].ctx.folder.clone();
    assert!(folder.is_dir());

    assert_eq!(s.core.cancel(&actor(OTHER), None, mine).await.unwrap_err().key(), "auth.sudo_only");
    assert_eq!(s.core.cancel(&actor(SUDO), None, owners).await.unwrap_err().key(), "auth.protected");
    s.core.cancel(&actor(SUDO), None, mine).await.unwrap();
    while next(&s.core, &mut rx).await != Event::TaskCancelled(mine) {}
    assert!(!folder.exists());
    assert_eq!(s.store.load::<StoredTask>(mine).await.unwrap(), None);
    assert!(matches!(s.core.cancel(&actor(USER), None, mine).await, Err(CoreError::NoTask)));
    let listed: Vec<_> = s.core.list(&actor(SUDO), None, true).await.unwrap().iter().map(|t| t.id).collect();
    assert_eq!(listed, [owners]);
}

fn sized(owner: UserId, size: &str) -> TaskSpec {
    TaskSpec { source: Source::Magnet(size.into()), ..spec(owner) }
}

#[tokio::test]
async fn a_download_over_the_size_limit_fails_once_its_size_is_known() {
    let s = setup_with("TORRENT_LIMIT = 1.0").await;
    let mut rx = s.core.events();
    let id = s.core.submit(&actor(USER), None, sized(USER, "big")).await.unwrap();
    let (task, key, args, state) = loop {
        if let Event::TaskFailed { task, key, args, state, .. } = next(&s.core, &mut rx).await {
            break (task, key, args, state);
        }
    };
    assert_eq!((task, key.as_str(), state), (id, "gate.size_limit", State::Downloading));
    let args: Vec<_> = args.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
    let text = I18n::embedded().unwrap().text("en", &key, &args).unwrap();
    assert!(text.contains("1 GB"), "{text}");

    let small = s.core.submit(&actor(USER), None, sized(USER, "small")).await.unwrap();
    let sudo = s.core.submit(&actor(SUDO), None, sized(SUDO, "big")).await.unwrap();
    downloading(&s, 3).await;
    tokio::time::sleep(SIZE_POLL * 3).await;
    s.gate.add_permits(6);
    let mut done = Vec::new();
    while done.len() < 2 {
        match next(&s.core, &mut rx).await {
            Event::TaskDone { task, .. } => done.push(task),
            Event::TaskFailed { task, key, .. } => panic!("{task} failed: {key}"),
            _ => {}
        }
    }
    done.sort();
    assert_eq!(done, [small, sudo], "under the limit, or sudo");
}

#[tokio::test]
async fn a_link_that_leads_to_a_torrent_is_held_to_the_torrent_limit() {
    let s = setup_with("TORRENT_LIMIT = 1.0").await;
    let id = s.core.submit(&actor(USER), None, sized(USER, "small")).await.unwrap();
    let page = TaskSpec { source: Source::Url(Secret::new("https://page.test/1")), ..spec(USER) };
    let key = || size_keys(&s.core.tasks.gated(id, &page), &*s.core.config)[0];
    assert_eq!(key(), "DIRECT_LIMIT");
    s.core.tasks.resolved(id, &Source::Magnet("magnet:?xt=urn:btih:a".into()));
    assert_eq!(key(), "TORRENT_LIMIT");
    assert!(s.core.task(id).is_some());
}

#[tokio::test]
async fn a_download_that_ends_before_the_size_poll_is_still_checked() {
    let s = setup_with("TORRENT_LIMIT = 1.0").await;
    let mut rx = s.core.events();
    let id = s.core.submit(&actor(USER), None, sized(USER, "fast-big")).await.unwrap();
    loop {
        if let Event::TaskFailed { task, key, .. } = next(&s.core, &mut rx).await {
            break assert_eq!((task, key.as_str()), (id, "gate.size_limit"));
        }
    }
    assert_eq!(s.gate.available_permits(), 0, "no step ran");
}

#[tokio::test]
async fn concurrent_submits_never_overshoot_the_task_limits() {
    let s = setup_with(
        "BOT_MAX_TASKS = 3
USER_MAX_TASKS = 2",
    )
    .await;
    let (user, other) = (actor(USER), actor(OTHER));
    let submits = (0..4).flat_map(|_| [(&user, USER), (&other, OTHER)]);
    let results = join_all(submits.map(|(a, owner)| s.core.submit(a, None, spec(owner)))).await;
    let admitted = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(admitted, 3, "{results:?}");
    let table = s.core.tasks.lock();
    for owner in [USER, OTHER] {
        assert!(table.live.values().filter(|l| l.spec.owner == owner).count() <= 2);
    }
}

#[tokio::test]
async fn cancel_all_by_a_sudo_user_spares_the_owners_tasks() {
    let s = setup().await;
    let mut rx = s.core.events();
    let users = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    let owners = s.core.submit(&actor(OWNER), None, spec(OWNER)).await.unwrap();
    downloading(&s, 2).await;
    assert_eq!(s.core.cancel_all(&actor(USER), None).await.unwrap_err().key(), "auth.sudo_only");
    assert_eq!(s.core.cancel_all(&actor(SUDO), None).await.unwrap(), 1);
    while next(&s.core, &mut rx).await != Event::TaskCancelled(users) {}
    let left: Vec<_> = s.core.list(&actor(OWNER), None, true).await.unwrap().iter().map(|t| t.id).collect();
    assert_eq!(left, [owners]);
}

#[tokio::test]
async fn force_start_by_a_sudo_user_skips_a_full_queue() {
    let s = setup_with("QUEUE_DOWNLOAD = 1").await;
    s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    let waiting = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    downloading(&s, 1).await;
    assert_eq!(state(&s.core, waiting), State::QueuedDownload);
    let refused = s.core.force_start(&actor(USER), None, waiting, None).await.unwrap_err();
    assert_eq!(refused.key(), "auth.sudo_only");
    s.core.force_start(&actor(SUDO), None, waiting, None).await.unwrap();
    downloading(&s, 2).await;
    assert_eq!(state(&s.core, waiting), State::Downloading);
}

#[tokio::test]
async fn lifting_a_queue_limit_starts_the_waiting_tasks() {
    let s = setup_with("QUEUE_DOWNLOAD = 1").await;
    s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    let waiting = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    downloading(&s, 1).await;
    assert_eq!(state(&s.core, waiting), State::QueuedDownload);
    s.core.set_bot_setting(&actor(SUDO), None, "QUEUE_DOWNLOAD", Some(OptionValue::Int(0))).await.unwrap();
    downloading(&s, 2).await;
}

#[tokio::test]
async fn only_the_tasks_owner_or_a_sudo_user_answers_its_prompt() {
    let s = setup().await;
    let mut rx = s.core.events();
    let task = TaskSpec { source: Source::Magnet("ask".into()), ..spec(USER) };
    s.core.submit(&actor(USER), None, task).await.unwrap();
    let prompt = loop {
        if let Event::Prompt { id, .. } = next(&s.core, &mut rx).await {
            break id;
        }
    };
    let (other, user) = (actor(OTHER), actor(USER));
    let answer = |who, answer| s.core.answer(who, None, prompt, answer);
    assert_eq!(answer(&other, Answer::Chosen(0)).await.unwrap_err().key(), "auth.sudo_only");
    assert_eq!(answer(&user, Answer::Chosen(5)).await.unwrap_err().key(), "prompt.invalid");
    answer(&user, Answer::Chosen(0)).await.unwrap();
    downloading(&s, 1).await;
    assert_eq!(answer(&user, Answer::Chosen(0)).await.unwrap_err().key(), "prompt.ended");
}

#[tokio::test]
async fn a_submit_dropped_during_a_hung_store_write_leaves_a_task_cancel_can_end() {
    let dir = tempfile::tempdir().unwrap();
    let faulty = Arc::new(Faulty::new(rmlx_store::open(dir.path(), None, "rmlx").await.unwrap()));
    let s = setup_on(dir, Arc::clone(&faulty) as _, "USER_MAX_TASKS = 1", vec![], Extra::default()).await;
    let _never = faulty.hold(Collection::Tasks);
    let user = actor(USER);
    let mut listed = std::pin::pin!(async {
        loop {
            let listed = s.core.list(&actor(USER), None, false).await.unwrap();
            if !listed.is_empty() {
                break listed;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    let listed = tokio::select! {
        submitted = s.core.submit(&user, None, spec(USER)) => {
            submitted.unwrap();
            listed.await
        }
        listed = &mut listed => listed,
    };
    assert_eq!(listed.len(), 1);
    s.core.cancel(&actor(USER), None, listed[0].id).await.unwrap();
    let ended = async {
        while !s.core.list(&actor(USER), None, false).await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), ended).await.expect("cancel ends the task");
    s.core.submit(&actor(USER), None, spec(USER)).await.expect("its slot is free again");
}

async fn prompt_of(
    core: &Core,
    rx: &mut broadcast::Receiver<Arc<Event>>,
    source: &str,
) -> (TaskId, rmlx_types::PromptId) {
    let task = TaskSpec { source: Source::Magnet(source.into()), ..spec(USER) };
    let id = core.submit(&actor(USER), None, task).await.unwrap();
    loop {
        if let Event::Prompt { task: on, id: prompt, .. } = next(core, rx).await {
            assert_eq!(on, id);
            return (id, prompt);
        }
    }
}

#[tokio::test]
async fn another_users_prompt_is_refused() {
    let s = setup().await;
    let mut rx = s.core.events();
    let (_, prompt) = prompt_of(&s.core, &mut rx, "ask").await;
    let shown = s.core.prompt(&actor(USER), None, prompt).await.unwrap();
    assert!(matches!(shown.prompt, Prompt::Choose { .. }));
    assert!(!shown.renames);
    let refused = s.core.prompt(&actor(OTHER), None, prompt).await.unwrap_err();
    assert_eq!(refused.key(), "auth.sudo_only");
}

#[tokio::test]
async fn a_rename_outside_the_torrent_is_refused() {
    let s = setup().await;
    let mut rx = s.core.events();
    let (_, prompt) = prompt_of(&s.core, &mut rx, "select").await;
    let user = actor(USER);
    let escapes = [
        Rename { folder: false, old: "a.mkv".into(), new: "../x".into() },
        Rename { folder: false, old: "/etc/passwd".into(), new: "c".into() },
    ];
    for rename in &escapes {
        let CoreError::Refused(refusal) =
            s.core.rename_files(&user, None, prompt, std::slice::from_ref(rename)).await.unwrap_err()
        else {
            panic!("not refused");
        };
        assert_eq!(refusal.key, "prompt.bad_rename");
    }
}

struct Joins;

#[async_trait]
impl GateHook for Joins {
    async fn check(&self, _: &TaskSpec, _: Role) -> Result<(), Refusal> {
        let links = vec![("Channel".into(), "https://t.me/channel".into())];
        Err(Refusal { key: "gate.size_limit", args: vec![("limit", "1".into())], links })
    }
}

#[tokio::test]
async fn a_hooks_links_reach_the_caller() {
    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    let s = setup_on(dir, store, "", vec![Arc::new(Joins)], Extra::default()).await;
    let Err(CoreError::Refused(refusal)) = s.core.submit(&actor(USER), None, spec(USER)).await else { panic!() };
    assert_eq!(refusal.links, [("Channel".to_owned(), "https://t.me/channel".to_owned())]);
}

#[tokio::test]
async fn tasks_line_up_in_the_order_they_were_added() {
    let dir = tempfile::tempdir().unwrap();
    let faulty = Arc::new(Faulty::new(rmlx_store::open(dir.path(), None, "rmlx").await.unwrap()));
    let s = setup_on(dir, Arc::clone(&faulty) as _, "QUEUE_DOWNLOAD = 1", vec![], Extra::default()).await;
    let _held = faulty.hold(Collection::Tasks);
    let first = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    let second = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    let mut table = s.core.tasks.lock();
    assert!(table.queue.force_start(first, None).is_empty(), "the first already holds the slot");
    assert_eq!(table.queue.force_start(second, None), vec![(second, crate::runtime::queue::Stage::Download)]);
}

#[tokio::test]
async fn task_reads_one_live_task_without_a_role() {
    let s = setup().await;
    let id = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    assert_eq!(s.core.task(id).map(|t| (t.id, t.owner)), Some((id, USER)));
    assert!(s.core.task(TaskId(id.0 + 1)).is_none());
}

#[tokio::test]
async fn a_card_is_answered_only_by_its_user_in_person() {
    let s = setup().await;
    let mut events = s.core.events();
    let on = |user, surface| Actor { user, surface };
    let card = Prompt::Confirm { key: "ai.card".into(), diff: None };
    let ai = on(USER, Surface::Ai);
    let asking = s.core.confirm(&ai, None, card);
    let answering = async {
        let id = loop {
            if let Event::UserPrompt { id, .. } = &*events.recv().await.unwrap() {
                break *id;
            }
        };
        for (user, surface) in
            [(OTHER, Surface::Telegram), (OWNER, Surface::Web), (USER, Surface::Api), (USER, Surface::Ai)]
        {
            let answer = s.core.answer(&on(user, surface), None, id, Answer::Confirmed(true)).await;
            assert!(
                matches!(answer, Err(CoreError::Answer(AnswerError::Ended))),
                "{user:?} on {surface:?}: {answer:?}"
            );
        }
        s.core.answer(&on(USER, Surface::Telegram), None, id, Answer::Confirmed(true)).await.unwrap();
    };
    let (confirmed, ()) = tokio::join!(asking, answering);
    assert!(confirmed.unwrap());
}

#[tokio::test]
async fn only_the_tasks_owner_answers_its_passphrase_prompt() {
    use rmlx_types::Asker as _;
    let s = setup_with("").await;
    let task = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
    let prompts = Arc::clone(&s.core.tasks.prompts);
    let mut events = s.core.events();
    let asking = tokio::spawn(async move { prompts.ask(task, Prompt::Passphrase { key: "q".into() }).await });
    let id = loop {
        if let Event::Prompt { id, .. } = &*events.recv().await.unwrap() {
            break *id;
        }
    };
    let text = |t: &str| Answer::Text(rmlx_types::Secret::new(t));
    let theirs = s.core.answer(&actor(OWNER), None, id, text("owner-guess")).await;
    assert!(matches!(theirs, Err(crate::core::CoreError::Answer(_))), "{theirs:?}");
    s.core.answer(&actor(USER), None, id, text("mine")).await.unwrap();
    assert_eq!(asking.await.unwrap(), Ok(text("mine")));
}

struct Late {
    after: Duration,
}

impl Provider for Late {
    fn id(&self) -> &str {
        "late"
    }
}

#[async_trait]
impl Cloner for Late {
    fn accepts(&self, _: &Source, _: &Destination) -> Accept {
        Accept::Yes(1)
    }

    async fn copy(&self, _: &CloneJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        ctx.progress.set_total(u64::MAX / 2);
        tokio::time::sleep(self.after).await;
        Ok(Uploaded::default())
    }
}

#[tokio::test]
async fn a_clone_is_not_refused_for_space_or_after_it_is_done() {
    for (toml, after) in [("STORAGE_LIMIT = 1.0", SIZE_POLL * 3), ("CLONE_LIMIT = 1.0", Duration::ZERO)] {
        let s = setup_extra(toml, Extra { cloners: vec![Arc::new(Late { after })], ..Extra::default() }).await;
        let mut rx = s.core.events();
        let clone = TaskSpec { engine: EngineHint::Clone, ..spec(USER) };
        let id = s.core.submit(&actor(USER), None, clone).await.unwrap();
        loop {
            match next(&s.core, &mut rx).await {
                Event::TaskDone { task, .. } if task == id => break,
                Event::TaskFailed { key, .. } => panic!("{toml}: {key}"),
                _ => {}
            }
        }
    }
}
