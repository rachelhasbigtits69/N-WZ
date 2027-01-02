//! The agent loop: model turns and their tool calls through the core's door as the user, bounded by steps, time,
//! tokens and cancel. `run`: one request to an `Outcome`; `auto_first`: whether a `Write` may skip its card; `answer`:
//! reads a whole stream before acting; `calls`: `Read` calls together first, then others alone; `bounded`: ends work
//! on cancel or deadline. History never holds a tool call without its result.

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::future::join_all;
use rmlx_engine::core::Core;
use rmlx_engine::core::CoreError;
use rmlx_engine::core::ops::{Run, ToolDef};
use rmlx_types::{Actor, Effect, Origin, Surface};
use serde_json::Value;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::debug;

use crate::llm::{Block, Effort, Llm, LlmError, Message, ModelRole, Speaker, Stop, Turn, TurnEvent, Usage};

pub const STEPS: usize = 8;
pub const WALL: Duration = Duration::from_secs(120);
pub const CEILING: Duration = Duration::from_secs(600);
const MAX_OUTPUT: u32 = 4096;

#[derive(Debug)]
pub struct Request {
    pub system: Arc<[Block]>,
    pub tools: Arc<[ToolDef]>,
    pub history: Vec<Message>,
    pub context: Option<String>,
    pub auto_first: bool,
}

#[derive(Debug)]
pub struct Outcome {
    pub text: String,
    pub notice: Option<&'static str>,
    pub history: Vec<Message>,
}

#[must_use]
pub fn auto_first(auto_run: bool, outside: bool, history: &[Message]) -> bool {
    auto_run && !outside && !history.iter().flat_map(|m| m.blocks.iter()).any(|b| matches!(b, Block::ToolResult { .. }))
}

pub async fn run(
    llm: &dyn Llm,
    core: &Core,
    actor: &Actor,
    origin: &Origin,
    request: Request,
    cancel: &CancellationToken,
    charge: &(dyn Fn(Usage) -> bool + Sync),
) -> Outcome {
    let actor = Actor { user: actor.user, surface: Surface::Ai };
    let Request { system, tools, mut history, mut context, auto_first } = request;
    let start = Instant::now();
    let mut deadline = Deadline { soft: start + WALL, hard: start + CEILING };
    let mut text = String::new();
    for step in 0..STEPS {
        let turn = Turn {
            system: Arc::clone(&system),
            tools: Arc::clone(&tools),
            history: history.iter().cloned().collect(),
            context: context.clone(),
            effort: Effort::Medium,
            max_output: MAX_OUTPUT,
            model: ModelRole::Main,
        };
        if let Some(sent) = context.take() {
            history.push(Message { speaker: Speaker::System, blocks: Arc::from([Block::Text(sent)]) });
        }
        let answer = match bounded(cancel, Some(deadline.soft), answer(llm, turn)).await.and_then(|a| a) {
            Ok(answer) => answer,
            Err(key) => return Outcome { text, notice: Some(key), history },
        };
        let within = charge(answer.usage);
        text = answer.text;
        let blocks = answer.blocks;
        let notice = match answer.stop {
            Stop::Refusal { .. } => Some("ai.refused"),
            Stop::Length => Some("ai.too_long"),
            Stop::End | Stop::ToolUse => None,
        };
        if notice.is_some() {
            return Outcome { text, notice, history };
        }
        if answer.stop == Stop::End || answer.calls.is_empty() {
            if !blocks.is_empty() {
                history.push(Message { speaker: Speaker::Assistant, blocks: blocks.into() });
            }
            return Outcome { text, notice: None, history };
        }
        if !within {
            return Outcome { text, notice: Some("ai.limit_budget"), history };
        }
        if step + 1 == STEPS {
            break;
        }
        let mode = if step == 0 && auto_first { Run::AutoFirst } else { Run::Ask };
        let results = calls(core, &actor, origin, &tools, answer.calls, mode, cancel, &mut deadline).await;
        let results = match results {
            Ok(results) => results,
            Err(key) => return Outcome { text, notice: Some(key), history },
        };
        history.push(Message { speaker: Speaker::Assistant, blocks: blocks.into() });
        history.push(Message { speaker: Speaker::User, blocks: results.into() });
    }
    Outcome { text, notice: Some("ai.limit_steps"), history }
}

struct Answer {
    text: String,
    blocks: Vec<Block>,
    calls: Vec<Call>,
    usage: Usage,
    stop: Stop,
}

pub(crate) const fn failed(error: LlmError) -> &'static str {
    match error {
        LlmError::Unreachable => "ai.unreachable",
        LlmError::TooLong => "ai.too_long",
        LlmError::Status(401 | 403) => "ai.key_rejected",
        LlmError::Status(429 | 529) => "ai.busy",
        LlmError::Status(_) | LlmError::BadAnswer => "ai.failed",
    }
}

async fn answer(llm: &dyn Llm, turn: Turn) -> Result<Answer, &'static str> {
    let mut stream = llm.turn(turn).await.map_err(failed)?;
    let mut answer = Answer {
        text: String::new(),
        blocks: Vec::new(),
        calls: Vec::new(),
        usage: Usage { input: 0, output: 0, cache_read: 0, cache_write: 0 },
        stop: Stop::End,
    };
    let mut stopped = false;
    while let Some(event) = stream.next().await {
        match event.map_err(failed)? {
            TurnEvent::Text(text) => {
                answer.text.push_str(&text);
                match answer.blocks.last_mut() {
                    Some(Block::Text(last)) => last.push_str(&text),
                    _ => answer.blocks.push(Block::Text(text)),
                }
            }
            TurnEvent::ToolCall { id, name, input } => {
                answer.blocks.push(Block::ToolUse { id: id.clone(), name: name.clone(), input: input.clone() });
                answer.calls.push(Call { id, name, input, bad: None });
            }
            TurnEvent::BadToolCall { id, name, input, error } => {
                answer.blocks.push(Block::ToolUse { id: id.clone(), name: name.clone(), input: input.clone() });
                answer.calls.push(Call { id, name, input, bad: Some(error) });
            }
            TurnEvent::Opaque(block) => answer.blocks.push(Block::Opaque(block)),
            TurnEvent::Usage(usage) => {
                let sum = &mut answer.usage;
                sum.input += usage.input;
                sum.output += usage.output;
                sum.cache_read += usage.cache_read;
                sum.cache_write += usage.cache_write;
            }
            TurnEvent::Stop(stop) => {
                answer.stop = stop;
                stopped = true;
            }
        }
    }
    if stopped { Ok(answer) } else { Err("ai.failed") }
}

struct Deadline {
    soft: Instant,
    hard: Instant,
}

async fn bounded<T>(
    cancel: &CancellationToken,
    deadline: Option<Instant>,
    work: impl Future<Output = T>,
) -> Result<T, &'static str> {
    let work = cancel.run_until_cancelled(work);
    let done = match deadline {
        Some(at) => tokio::time::timeout_at(at, work).await.map_err(|_| "ai.limit_time")?,
        None => work.await,
    };
    done.ok_or("ai.cancelled")
}

struct Call {
    id: String,
    name: String,
    input: Value,
    bad: Option<String>,
}

#[expect(clippy::too_many_arguments, reason = "one request's state, passed down once")]
async fn calls(
    core: &Core,
    actor: &Actor,
    origin: &Origin,
    tools: &[ToolDef],
    calls: Vec<Call>,
    mode: Run,
    cancel: &CancellationToken,
    deadline: &mut Deadline,
) -> Result<Vec<Block>, &'static str> {
    let reads = |name: &str| tools.iter().any(|t| t.name == name && t.effect == Effect::Read);
    let mut results: Vec<Option<Block>> = vec![None; calls.len()];
    let (mut read, mut other) = (Vec::new(), Vec::new());
    for (at, call) in calls.into_iter().enumerate() {
        match call.bad {
            Some(error) => results[at] = Some(Block::ToolResult { id: call.id, content: error, is_error: true }),
            None if reads(&call.name) => read.push((at, call)),
            None => other.push((at, call)),
        }
    }
    let read = read.into_iter().map(|(at, Call { id, name, input, .. })| async move {
        debug!(tool = %name, "AI tool call");
        (at, result(id, core.call(actor, origin, &name, input, mode).await))
    });
    for (at, block) in bounded(cancel, Some(deadline.soft), join_all(read)).await? {
        results[at] = Some(block);
    }
    for (at, Call { id, name, input, .. }) in other {
        debug!(tool = %name, "AI tool call");
        let started = Instant::now();
        let done = bounded(cancel, Some(deadline.hard), core.call(actor, origin, &name, input, mode)).await?;
        deadline.soft = (deadline.soft + started.elapsed()).min(deadline.hard);
        results[at] = Some(result(id, done));
    }
    Ok(results.into_iter().flatten().collect())
}

fn result(id: String, done: Result<Value, CoreError>) -> Block {
    match done {
        Ok(value) => Block::ToolResult { id, content: value.to_string(), is_error: false },
        Err(error) => Block::ToolResult { id, content: error.key().to_owned(), is_error: true },
    }
}

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
