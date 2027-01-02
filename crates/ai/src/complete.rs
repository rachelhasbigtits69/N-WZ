//! One-shot completions for plugins: fast model, no tools, capped prompt and answer, charged to the calling user.
//! `complete`: text or schema-fitting JSON; `Unbilled`: charges a call dropped before the answer; `Later`: the
//! `Complete` the plugin host holds until `set` hands it `Ai`.

use std::sync::{Arc, OnceLock, Weak};

use async_trait::async_trait;
use futures_util::StreamExt;
use rmlx_types::{Actor, AiError, Complete, UserId};
use serde_json::Value;

use crate::assistant::Ai;
use crate::budget::{Budget, Limits};
use crate::llm::{Block, Effort, Llm, LlmError, Message, ModelRole, Speaker, Stop, Turn, TurnEvent, Usage};

pub const PROMPT: usize = 32 * 1024;
pub const ANSWER: usize = 16 * 1024;
const MAX_OUTPUT: u32 = 4096;

const fn failed(error: LlmError) -> AiError {
    match error {
        LlmError::TooLong => AiError::TooLong,
        LlmError::Unreachable | LlmError::Status(_) | LlmError::BadAnswer => AiError::Failed,
    }
}

pub async fn complete(
    llm: &dyn Llm,
    budget: &Budget,
    limits: &Limits,
    user: UserId,
    own_key: bool,
    prompt: &str,
    schema: Option<&str>,
) -> Result<String, AiError> {
    if prompt.len() > PROMPT {
        return Err(AiError::TooLong);
    }
    let schema = schema.map(serde_json::from_str::<Value>).transpose().map_err(|_| AiError::Failed)?;
    budget.check(user, own_key, limits).map_err(|_| AiError::Budget)?;
    let turn = Turn {
        system: Arc::from([]),
        tools: Arc::from([]),
        history: Arc::from([Message { speaker: Speaker::User, blocks: Arc::from([Block::Text(prompt.into())]) }]),
        context: None,
        effort: Effort::Low,
        max_output: MAX_OUTPUT,
        model: ModelRole::Fast,
    };
    let input = u32::try_from(prompt.len() / 4).unwrap_or(u32::MAX);
    let unbilled = Unbilled {
        charge: Some(Usage { input, output: MAX_OUTPUT, cache_read: 0, cache_write: 0 }),
        budget,
        limits,
        user,
        own_key,
    };
    let called = match schema {
        Some(schema) => {
            llm.json(turn, &schema).await.map_err(failed).map(|(answer, usage)| (answer.to_string(), usage))
        }
        None => text(llm, turn).await,
    };
    unbilled.settled();
    let (answer, usage) = called?;
    budget.charge(user, own_key, usage, limits);
    if answer.len() > ANSWER {
        return Err(AiError::TooLong);
    }
    Ok(answer)
}

struct Unbilled<'a> {
    charge: Option<Usage>,
    budget: &'a Budget,
    limits: &'a Limits,
    user: UserId,
    own_key: bool,
}

impl Unbilled<'_> {
    fn settled(mut self) {
        self.charge = None;
    }
}

impl Drop for Unbilled<'_> {
    fn drop(&mut self) {
        if let Some(usage) = self.charge.take() {
            self.budget.charge(self.user, self.own_key, usage, self.limits);
        }
    }
}

pub(crate) async fn text(llm: &dyn Llm, turn: Turn) -> Result<(String, Usage), AiError> {
    let mut stream = llm.turn(turn).await.map_err(failed)?;
    let (mut text, mut usage) = (String::new(), Usage { input: 0, output: 0, cache_read: 0, cache_write: 0 });
    let mut stop = None;
    while let Some(event) = stream.next().await {
        match event.map_err(failed)? {
            TurnEvent::Text(piece) => text.push_str(&piece),
            TurnEvent::Usage(more) => {
                usage.input += more.input;
                usage.output += more.output;
                usage.cache_read += more.cache_read;
                usage.cache_write += more.cache_write;
            }
            TurnEvent::Stop(end) => stop = Some(end),
            TurnEvent::Opaque(_) => {}
            TurnEvent::ToolCall { .. } | TurnEvent::BadToolCall { .. } => return Err(AiError::Failed),
        }
    }
    match stop {
        Some(Stop::End) => Ok((text, usage)),
        Some(Stop::Length) => Err(AiError::TooLong),
        Some(Stop::ToolUse | Stop::Refusal { .. }) | None => Err(AiError::Failed),
    }
}

#[derive(Debug, Default)]
pub struct Later {
    ai: OnceLock<Weak<Ai>>,
}

impl Later {
    pub fn set(&self, ai: &Arc<Ai>) {
        let _ = self.ai.set(Arc::downgrade(ai));
    }
}

#[async_trait]
impl Complete for Later {
    async fn complete(&self, actor: &Actor, prompt: &str, schema: Option<&str>) -> Result<String, AiError> {
        match self.ai.get().and_then(Weak::upgrade) {
            Some(ai) => ai.complete(actor, prompt, schema).await,
            None => Err(AiError::Off),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, UNIX_EPOCH};

    use rmlx_engine::clock::FixedClock;
    use rmlx_types::{AiError, UserId};
    use serde_json::json;

    use super::complete;
    use crate::budget::{Budget, Limits};
    use crate::llm::{ModelRole, Stop, TurnEvent, Usage};
    use crate::testing::ScriptedLlm;

    #[tokio::test]
    async fn a_plugin_gets_no_tools_a_capped_prompt_and_its_users_budget() {
        let budget = Budget::new(Arc::new(FixedClock::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000))));
        let limits = Limits { user: 1000, bot: 1_000_000, zone: "UTC".into() };
        let user = UserId(3);
        let llm = ScriptedLlm::new(vec![vec![
            TurnEvent::Text("hello".into()),
            TurnEvent::Usage(Usage { input: 600, output: 400, cache_read: 0, cache_write: 0 }),
            TurnEvent::Stop(Stop::End),
        ]])
        .with_json(vec![json!({"ok": true})]);

        let long = "x".repeat(40 * 1024);
        assert_eq!(complete(&llm, &budget, &limits, user, false, &long, None).await, Err(AiError::TooLong));
        assert_eq!(complete(&llm, &budget, &limits, user, false, "hi", None).await.as_deref(), Ok("hello"));
        let sent = llm.sent();
        assert!(sent.iter().all(|turn| turn.tools.is_empty() && turn.model == ModelRole::Fast), "{sent:?}");
        assert_eq!(complete(&llm, &budget, &limits, user, false, "again", None).await, Err(AiError::Budget));
        let other = UserId(4);
        let schema = r#"{"type": "object"}"#;
        assert_eq!(
            complete(&llm, &budget, &limits, other, false, "hi", Some(schema)).await.as_deref(),
            Ok(r#"{"ok":true}"#)
        );
        assert_eq!(llm.sent().len(), 2);
    }

    struct Hung;

    #[async_trait::async_trait]
    impl crate::llm::Llm for Hung {
        async fn turn(&self, _: crate::llm::Turn) -> Result<crate::llm::TurnStream, crate::llm::LlmError> {
            std::future::pending().await
        }

        async fn json(
            &self,
            _: crate::llm::Turn,
            _: &serde_json::Value,
        ) -> Result<(serde_json::Value, crate::llm::Usage), crate::llm::LlmError> {
            std::future::pending().await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_dropped_before_its_answer_is_still_charged() {
        let budget = Budget::new(Arc::new(FixedClock::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000))));
        let limits = Limits { user: 1000, bot: 1_000_000, zone: "UTC".into() };
        let user = UserId(3);
        let call = complete(&Hung, &budget, &limits, user, false, "hi", None);
        assert!(tokio::time::timeout(Duration::from_secs(60), call).await.is_err());
        assert_eq!(complete(&Hung, &budget, &limits, user, false, "hi", None).await, Err(AiError::Budget));
    }
}
