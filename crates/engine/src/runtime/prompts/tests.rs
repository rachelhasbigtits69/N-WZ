//! Tests of prompt answering, timeouts, cancellation, link secrets and the per-user card limit.

use std::sync::Arc;
use std::time::Duration;

use rmlx_types::{
    Answer, AskError, Asker, Event, OptionValue, Progress, Prompt, PromptFile, PromptId, Settings, TaskCtx, TaskId,
    UserId,
};
use tokio_util::sync::CancellationToken;

use super::{AnswerError, MAX_CARDS, Prompts};
use crate::runtime::events::Events;

fn setup() -> (Arc<Prompts>, tokio::sync::broadcast::Receiver<Arc<Event>>) {
    let events = Arc::new(Events::new(8));
    let rx = events.subscribe();
    (Arc::new(Prompts::new(events, Duration::from_secs(60))), rx)
}

fn choose() -> Prompt {
    Prompt::choose("q", vec!["a".into(), "b".into()])
}

fn two_files() -> Prompt {
    Prompt::SelectFiles(vec![
        PromptFile { path: "a.mkv".into(), size: 1 },
        PromptFile { path: "b.srt".into(), size: 2 },
    ])
}

async fn asked(rx: &mut tokio::sync::broadcast::Receiver<Arc<Event>>) -> PromptId {
    match &*rx.recv().await.expect("an event") {
        Event::Prompt { id, .. } => *id,
        other => panic!("expected a prompt, got {other:?}"),
    }
}

async fn ended_event(rx: &mut tokio::sync::broadcast::Receiver<Arc<Event>>, task: TaskId, id: PromptId) {
    assert_eq!(*rx.recv().await.expect("an event"), Event::PromptEnded { task, id });
}

#[tokio::test]
async fn an_answer_resumes_the_provider() {
    let (prompts, mut rx) = setup();
    let waiting = tokio::spawn({
        let prompts = Arc::clone(&prompts);
        async move { prompts.ask(TaskId(1), choose()).await }
    });
    let id = asked(&mut rx).await;
    assert_eq!(prompts.task(id), Some(TaskId(1)));
    assert_eq!(prompts.answer(id, Answer::Chosen(2)), Err(AnswerError::Invalid));
    assert_eq!(prompts.answer(id, Answer::Confirmed(true)), Err(AnswerError::Invalid));
    assert_eq!(prompts.answer(id, Answer::Chosen(1)), Ok(()));
    assert_eq!(waiting.await.expect("joins"), Ok(Answer::Chosen(1)));
    assert_eq!(prompts.answer(id, Answer::Chosen(1)), Err(AnswerError::Ended));
    assert_eq!(prompts.task(id), None);
}

#[tokio::test(start_paused = true)]
async fn a_timeout_ends_the_wait() {
    let (prompts, mut rx) = setup();
    assert_eq!(prompts.ask(TaskId(1), choose()).await, Err(AskError::Timeout));
    let id = asked(&mut rx).await;
    assert_eq!(prompts.answer(id, Answer::Chosen(0)), Err(AnswerError::Ended));
}

struct NoSettings;
impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

#[tokio::test]
async fn a_cancel_ends_the_wait() {
    let (prompts, mut rx) = setup();
    let cancel = CancellationToken::new();
    let ctx = TaskCtx {
        id: TaskId(1),
        progress: Arc::new(Progress::default()),
        cancel: cancel.clone(),
        folder: "downloads/1".into(),
        settings: Arc::new(NoSettings),
        asker: Arc::clone(&prompts) as Arc<dyn Asker>,
        files: Arc::new(rmlx_types::NoFiles),
        leech: None,
        media: None,
        prober: None,
        sessions: None,
    };
    let waiting = tokio::spawn(async move { ctx.ask(choose()).await });
    let id = asked(&mut rx).await;
    cancel.cancel();
    assert_eq!(waiting.await.expect("joins"), Err(AskError::Cancelled));
    assert_eq!(prompts.answer(id, Answer::Chosen(0)), Err(AnswerError::Ended));
}

#[tokio::test(start_paused = true)]
async fn select_files_waits_until_cancelled() {
    let (prompts, mut rx) = setup();
    let asking = tokio::spawn({
        let prompts = Arc::clone(&prompts);
        async move { prompts.ask(TaskId(1), two_files()).await }
    });
    let id = asked(&mut rx).await;
    tokio::time::advance(Duration::from_secs(600)).await;
    assert!(prompts.pending_prompt(id).is_some(), "still pending after 10 minutes");
    asking.abort();
    let joined = asking.await.expect_err("an aborted task never finishes");
    assert!(joined.is_cancelled());
    ended_event(&mut rx, TaskId(1), id).await;
    assert_eq!(prompts.pending_prompt(id), None);
}

#[tokio::test]
async fn answering_a_choose_emits_prompt_ended() {
    let (prompts, mut rx) = setup();
    let waiting = tokio::spawn({
        let prompts = Arc::clone(&prompts);
        async move { prompts.ask(TaskId(1), choose()).await }
    });
    let id = asked(&mut rx).await;
    assert_eq!(prompts.answer(id, Answer::Chosen(0)), Ok(()));
    assert_eq!(waiting.await.expect("joins"), Ok(Answer::Chosen(0)));
    ended_event(&mut rx, TaskId(1), id).await;
}

#[tokio::test]
async fn a_link_secret_dies_with_its_prompt() {
    let (prompts, mut rx) = setup();
    let waiting = tokio::spawn({
        let prompts = Arc::clone(&prompts);
        async move { prompts.ask(TaskId(1), choose()).await }
    });
    let id = asked(&mut rx).await;
    let link = prompts.link(id, UserId(7)).expect("randomness").expect("the prompt is pending");
    assert_eq!(link.len(), 22);
    assert_eq!(prompts.by_link(&link), Some((id, UserId(7))));
    assert_eq!(prompts.answer(id, Answer::Chosen(0)), Ok(()));
    assert_eq!(waiting.await.expect("joins"), Ok(Answer::Chosen(0)));
    assert_eq!(prompts.by_link(&link), None);
    assert_eq!(prompts.link(id, UserId(7)), Ok(None));
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_card_ends_as_a_timeout() {
    let (prompts, mut rx) = setup();
    let card = Prompt::Confirm { key: "ai.card".into(), diff: None };
    let waiting = tokio::spawn({
        let prompts = Arc::clone(&prompts);
        async move { prompts.ask_user(UserId(3), None, card).expect("room for a card").await }
    });
    let id = match &*rx.recv().await.expect("an event") {
        Event::UserPrompt { user: UserId(3), chat: None, id, .. } => *id,
        other => panic!("expected a card, got {other:?}"),
    };
    assert_eq!((prompts.user(id), prompts.task(id), prompts.pending_prompt(id)), (Some(UserId(3)), None, None));
    assert_eq!(waiting.await.expect("joins"), Err(AskError::Timeout));
    assert_eq!(*rx.recv().await.expect("an event"), Event::UserPromptEnded { user: UserId(3), id });
    assert_eq!(prompts.user(id), None);
}

#[tokio::test]
async fn a_user_has_at_most_max_cards_waiting() {
    let (prompts, mut rx) = setup();
    let card = || Prompt::Confirm { key: "ai.card".into(), diff: None };
    let mut waits: Vec<_> =
        (0..MAX_CARDS).map(|_| Box::pin(prompts.ask_user(UserId(3), None, card()).unwrap())).collect();
    assert!(prompts.ask_user(UserId(3), None, card()).is_none(), "one past the cap");
    let mut shown = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let Event::UserPrompt { id, .. } = &*event {
            shown.push(*id);
        }
    }
    assert_eq!(shown.len(), MAX_CARDS, "the refused card was never shown");
    assert!(prompts.ask_user(UserId(4), None, card()).is_some(), "another user's card");
    prompts.answer(shown[0], Answer::Confirmed(false)).unwrap();
    assert_eq!(waits.remove(0).await, Ok(Answer::Confirmed(false)));
    assert!(prompts.ask_user(UserId(3), None, card()).is_some(), "an answered card frees its place");
}
