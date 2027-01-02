//! Parser of the `openai-compat` event stream. `Sse::push`: body bytes in; `Sse::finish`: text, tool calls by index,
//! `Usage`, `Stop`; `chunk`: one chunk; `tool_call`: assembles a call's pieces, size-limited. A refusal or content
//! filter ends as a refusal; some servers say `stop` despite tool calls.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::llm::{LlmError, Stop, TurnEvent, Usage};
use crate::sse::Lines;

const MAX_TOOL_INPUT: usize = 64 << 10;

#[derive(Debug)]
struct Call {
    id: Option<String>,
    name: Option<String>,
    input: String,
}

#[derive(Debug)]
pub(super) struct Sse {
    lines: Lines,
    text: String,
    calls: BTreeMap<u64, Call>,
    usage: Usage,
    finish_reason: Option<String>,
    refused: bool,
    done: bool,
}

impl Default for Sse {
    fn default() -> Self {
        Self {
            lines: Lines::default(),
            text: String::new(),
            calls: BTreeMap::new(),
            usage: Usage { input: 0, output: 0, cache_read: 0, cache_write: 0 },
            finish_reason: None,
            refused: false,
            done: false,
        }
    }
}

impl Sse {
    pub(super) fn push(&mut self, chunk: &[u8]) -> Result<(), LlmError> {
        for data in self.lines.push(chunk)? {
            if data == "[DONE]" {
                self.done = true;
                continue;
            }
            let chunk = serde_json::from_str::<Value>(&data).map_err(|_| LlmError::BadAnswer)?;
            self.chunk(&chunk)?;
        }
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<Vec<TurnEvent>, LlmError> {
        let Some(reason) = self.finish_reason.take() else { return Err(LlmError::BadAnswer) };
        if !self.done || !self.lines.is_empty() {
            return Err(LlmError::BadAnswer);
        }
        let mut events = Vec::new();
        if !self.text.is_empty() {
            events.push(TurnEvent::Text(std::mem::take(&mut self.text)));
        }
        let calls = std::mem::take(&mut self.calls);
        let had_calls = !calls.is_empty();
        for (index, call) in calls {
            let Some(name) = call.name else { return Err(LlmError::BadAnswer) };
            let id = call.id.unwrap_or_else(|| format!("call_{index}"));
            let parsed = if call.input.is_empty() { Ok(json!({})) } else { serde_json::from_str::<Value>(&call.input) };
            match parsed {
                Ok(input) => events.push(TurnEvent::ToolCall { id, name, input }),
                Err(_) => events.push(TurnEvent::BadToolCall {
                    id,
                    name,
                    input: json!({}),
                    error: json!({ "INVALID_JSON": call.input }).to_string(),
                }),
            }
        }
        events.push(TurnEvent::Usage(self.usage));
        let stop = if self.refused || reason == "content_filter" {
            Stop::Refusal { category: None }
        } else {
            match reason.as_str() {
                "length" => Stop::Length,
                "tool_calls" | "function_call" => Stop::ToolUse,
                "stop" if had_calls => Stop::ToolUse,
                _ => Stop::End,
            }
        };
        events.push(TurnEvent::Stop(stop));
        Ok(events)
    }

    fn chunk(&mut self, chunk: &Value) -> Result<(), LlmError> {
        if chunk.get("error").is_some() {
            return Err(LlmError::BadAnswer);
        }
        if let Some(usage) = chunk.get("usage").filter(|usage| usage.is_object()) {
            self.usage(usage);
        }
        let Some(choice) = chunk.get("choices").and_then(Value::as_array).and_then(|choices| choices.first()) else {
            return Ok(());
        };
        if let Some(delta) = choice.get("delta") {
            if let Some(content) = delta.get("content").and_then(Value::as_str).filter(|content| !content.is_empty()) {
                self.text.push_str(content);
            }
            if delta.get("refusal").and_then(Value::as_str).is_some_and(|r| !r.is_empty()) {
                self.refused = true;
            }
            if let Some(pieces) = delta.get("tool_calls").and_then(Value::as_array) {
                for piece in pieces {
                    self.tool_call(piece)?;
                }
            }
        }
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish_reason = Some(reason.into());
        }
        Ok(())
    }

    fn usage(&mut self, usage: &Value) {
        let tokens = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0).min(u32::MAX as u64) as u32;
        let cached = usage
            .pointer("/prompt_tokens_details/cached_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(u32::MAX as u64) as u32;
        self.usage = Usage {
            input: tokens("prompt_tokens").saturating_sub(cached),
            output: tokens("completion_tokens"),
            cache_read: cached,
            cache_write: 0,
        };
    }

    fn tool_call(&mut self, piece: &Value) -> Result<(), LlmError> {
        let Some(index) = piece.get("index").and_then(Value::as_u64) else { return Err(LlmError::BadAnswer) };
        let call = self.calls.entry(index).or_insert_with(|| Call { id: None, name: None, input: String::new() });
        if call.id.is_none() {
            call.id = piece.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()).map(str::to_owned);
        }
        if call.name.is_none() {
            call.name = piece
                .pointer("/function/name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .map(str::to_owned);
        }
        if let Some(arguments) = piece.pointer("/function/arguments").and_then(Value::as_str) {
            call.input.push_str(arguments);
            if call.input.len() > MAX_TOOL_INPUT {
                return Err(LlmError::BadAnswer);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::llm::{LlmError, Stop, TurnEvent, Usage};

    use super::{MAX_TOOL_INPUT, Sse};
    use crate::sse::{MAX_BODY, MAX_LINE};

    const TOOLS: &str = include_str!("../../tests/fixtures/openai/tools.sse");
    const REFUSAL: &str = include_str!("../../tests/fixtures/openai/refusal.sse");
    const LENGTH: &str = include_str!("../../tests/fixtures/openai/length.sse");

    fn feed(sse: &mut Sse, body: &str) {
        for chunk in body.as_bytes().chunks(7) {
            sse.push(chunk).unwrap();
        }
    }

    #[test]
    fn two_interleaved_tool_calls_come_out_whole() {
        let mut sse = Sse::default();
        feed(&mut sse, TOOLS);
        let events = sse.finish().unwrap();
        assert_eq!(
            events,
            vec![
                TurnEvent::Text("Je regarde vos tâches et je cherche.".into()),
                TurnEvent::ToolCall {
                    id: "call_01T1".into(),
                    name: "list_tasks".into(),
                    input: json!({ "all": true })
                },
                TurnEvent::ToolCall {
                    id: "call_01T2".into(),
                    name: "search".into(),
                    input: json!({ "query": "ubuntu 24.04 iso" })
                },
                TurnEvent::Usage(Usage { input: 1200, output: 87, cache_read: 300, cache_write: 0 }),
                TurnEvent::Stop(Stop::ToolUse),
            ]
        );
    }

    #[test]
    fn a_content_filter_is_a_refusal_and_a_cut_stream_is_an_error() {
        let mut sse = Sse::default();
        feed(&mut sse, REFUSAL);
        let events = sse.finish().unwrap();
        assert_eq!(events.last(), Some(&TurnEvent::Stop(Stop::Refusal { category: None })));

        let cut = TOOLS.find("data: [DONE]").unwrap_or(TOOLS.len());
        let mut sse = Sse::default();
        feed(&mut sse, &TOOLS[..cut]);
        assert_eq!(sse.finish(), Err(LlmError::BadAnswer));

        let mut sse = Sse::default();
        feed(&mut sse, LENGTH);
        let events = sse.finish().unwrap();
        assert_eq!(events.last(), Some(&TurnEvent::Stop(Stop::Length)));
    }

    #[test]
    fn oversized_input_is_refused() {
        let mut sse = Sse::default();
        let mut refused = false;
        for chunk in vec![b'a'; MAX_LINE + 1].chunks(64 * 1024) {
            if sse.push(chunk).is_err() {
                refused = true;
                break;
            }
        }
        assert!(refused, "a line over MAX_LINE is refused while it grows");

        let mut sse = Sse::default();
        let comments = b":\n".repeat(MAX_BODY / 2);
        assert!(sse.push(&comments).is_ok());
        assert!(sse.push(b":\n").is_err(), "a body over MAX_BODY is refused");

        let mut sse = Sse::default();
        let arguments = |piece: &str| {
            format!(
                "data: {}\n",
                json!({ "choices": [ { "index": 0, "delta": { "tool_calls": [
                    { "index": 0, "function": { "arguments": piece } }
                ] }, "finish_reason": null } ] })
            )
        };
        assert!(sse.push(arguments(&"a".repeat(MAX_TOOL_INPUT / 2)).as_bytes()).is_ok());
        assert!(sse.push(arguments(&"a".repeat(MAX_TOOL_INPUT / 2 + 1)).as_bytes()).is_err());
    }
}
