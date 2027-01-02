//! Fake AI seams. `FakeAssistant`: scripted replies, records asks and failures; `FakeComplete`: one fixed answer,
//! records prompts and actors; `text`: plain reply.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use rmlx_types::{Actor, AiError, Ask, Assistant, Complete, Failure, Origin, Reply};

#[derive(Debug, Default)]
pub struct FakeAssistant {
    replies: Mutex<VecDeque<Reply>>,
    asks: Mutex<Vec<(Actor, Ask)>>,
    explanations: Mutex<Vec<(Actor, Failure)>>,
}

impl FakeAssistant {
    #[must_use]
    pub fn new(replies: Vec<Reply>) -> Self {
        Self { replies: Mutex::new(replies.into()), asks: Mutex::new(Vec::new()), explanations: Mutex::new(Vec::new()) }
    }

    pub fn asked(&self) -> Vec<Ask> {
        self.asks.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(_, ask)| ask.clone()).collect()
    }

    pub fn explained(&self) -> Vec<Failure> {
        self.explanations.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(_, f)| f.clone()).collect()
    }

    fn next(&self) -> Reply {
        let next = self.replies.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
        next.unwrap_or_else(|| text(AiError::Off.key()))
    }
}

#[async_trait]
impl Assistant for FakeAssistant {
    async fn ask(&self, actor: &Actor, _: &Origin, ask: Ask) -> Reply {
        self.asks.lock().unwrap_or_else(PoisonError::into_inner).push((*actor, ask));
        self.next()
    }

    async fn explain(&self, actor: &Actor, _: &Origin, failure: Failure) -> Reply {
        self.explanations.lock().unwrap_or_else(PoisonError::into_inner).push((*actor, failure));
        self.next()
    }
}

#[must_use]
fn text(text: &str) -> Reply {
    Reply { text: text.into(), ..Reply::default() }
}

#[derive(Debug)]
pub struct FakeComplete {
    answer: Result<String, AiError>,
    calls: Mutex<Vec<(Actor, String)>>,
}

impl FakeComplete {
    #[must_use]
    pub fn new(answer: Result<String, AiError>) -> Self {
        Self { answer, calls: Mutex::new(Vec::new()) }
    }

    pub fn prompts(&self) -> Vec<String> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(_, prompt)| prompt.clone()).collect()
    }

    pub fn actors(&self) -> Vec<Actor> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(actor, _)| *actor).collect()
    }
}

#[async_trait]
impl Complete for FakeComplete {
    async fn complete(&self, actor: &Actor, prompt: &str, _: Option<&str>) -> Result<String, AiError> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).push((*actor, prompt.into()));
        self.answer.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_types::{Actor, AiError, Ask, Assistant, Complete, Origin, Surface, UserId};

    use super::{FakeAssistant, FakeComplete, text};

    #[tokio::test]
    async fn the_fakes_answer_through_their_traits() {
        let (actor, origin) = (Actor { user: UserId(1), surface: Surface::Telegram }, Origin::Api { token: 1 });
        let fake = Arc::new(FakeAssistant::new(vec![text("hi")]));
        let assistant: Arc<dyn Assistant> = fake.clone();
        let ask = Ask { text: "hello".into(), quoted: None, lang: "en".into() };
        assert_eq!(assistant.ask(&actor, &origin, ask.clone()).await, text("hi"));
        assert_eq!(assistant.ask(&actor, &origin, ask.clone()).await, text("ai.off"));
        assert_eq!(fake.asked(), vec![ask.clone(), ask]);

        let fake = Arc::new(FakeComplete::new(Err(AiError::Budget)));
        let completer: Arc<dyn Complete> = fake.clone();
        assert_eq!(completer.complete(&actor, "count", None).await, Err(AiError::Budget));
        assert_eq!(fake.prompts(), vec!["count".to_string()]);
    }
}
