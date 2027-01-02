//! A scripted fake `Llm` for tests. `ScriptedLlm`: plays back scripted turns, `with_json` answers, and `sent` returns
//! every `Turn` received.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use futures_util::stream;
use serde_json::Value;

use crate::llm::{Llm, LlmError, Turn, TurnEvent, TurnStream, Usage};

#[derive(Debug, Default)]
pub(crate) struct ScriptedLlm {
    sent: Mutex<Vec<Turn>>,
    script: Mutex<VecDeque<Vec<TurnEvent>>>,
    answers: Mutex<VecDeque<Value>>,
}

impl ScriptedLlm {
    pub(crate) fn new(turns: Vec<Vec<TurnEvent>>) -> Self {
        Self { sent: Mutex::new(Vec::new()), script: Mutex::new(turns.into()), answers: Mutex::new(VecDeque::new()) }
    }

    pub(crate) fn with_json(self, answers: Vec<Value>) -> Self {
        *self.answers.lock().unwrap_or_else(PoisonError::into_inner) = answers.into();
        self
    }

    pub(crate) fn sent(&self) -> Vec<Turn> {
        self.sent.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[async_trait]
impl Llm for ScriptedLlm {
    async fn turn(&self, turn: Turn) -> Result<TurnStream, LlmError> {
        self.sent.lock().unwrap_or_else(PoisonError::into_inner).push(turn);
        let events = self.script.lock().unwrap_or_else(PoisonError::into_inner).pop_front().unwrap_or_default();
        Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
    }

    async fn json(&self, turn: Turn, _schema: &Value) -> Result<(Value, Usage), LlmError> {
        self.sent.lock().unwrap_or_else(PoisonError::into_inner).push(turn);
        let answer =
            self.answers.lock().unwrap_or_else(PoisonError::into_inner).pop_front().ok_or(LlmError::BadAnswer)?;
        Ok((answer, Usage { input: 0, output: 0, cache_read: 0, cache_write: 0 }))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use futures_util::TryStreamExt;
    use serde_json::json;

    use super::ScriptedLlm;
    use crate::llm::{Block, Effort, Llm, Message, ModelRole, Speaker, Stop, Turn, TurnEvent};

    #[tokio::test]
    async fn the_fake_plays_its_turns_and_records_each_request() {
        let llm = ScriptedLlm::new(vec![
            vec![TurnEvent::Text("hi".into()), TurnEvent::Stop(Stop::End)],
            vec![
                TurnEvent::ToolCall { id: "t1".into(), name: "answer".into(), input: json!({"prompt": "why"}) },
                TurnEvent::Stop(Stop::ToolUse),
            ],
        ]);
        let user = Message { speaker: Speaker::User, blocks: Arc::from(vec![Block::Text("hello".into())]) };
        let first = Turn {
            system: Arc::from([]),
            tools: Arc::from([]),
            history: Arc::from(vec![user.clone()]),
            context: None,
            effort: Effort::Low,
            max_output: 1024,
            model: ModelRole::Main,
        };

        let first_events: Vec<_> = llm.turn(first.clone()).await.unwrap().try_collect().await.unwrap();
        let answer = Message { speaker: Speaker::Assistant, blocks: Arc::from(vec![Block::Text("hi".into())]) };
        let second = Turn { history: first.history.iter().cloned().chain([answer.clone()]).collect(), ..first };
        let second_events: Vec<_> = llm.turn(second).await.unwrap().try_collect().await.unwrap();

        assert_eq!(first_events, vec![TurnEvent::Text("hi".into()), TurnEvent::Stop(Stop::End)]);
        assert_eq!(
            second_events,
            vec![
                TurnEvent::ToolCall { id: "t1".into(), name: "answer".into(), input: json!({"prompt": "why"}) },
                TurnEvent::Stop(Stop::ToolUse),
            ]
        );
        let sent = llm.sent();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].history.as_ref(), [user.clone()].as_slice());
        assert_eq!(sent[1].history.as_ref(), [user, answer].as_slice());
        assert!(Arc::ptr_eq(&sent[0].history[0].blocks, &sent[1].history[0].blocks));
    }
}
