//! Parser of the `claude` event stream. `Sse::push`: body bytes in, split anywhere; `Sse::finish`: content, one
//! `Usage`, one `Stop`; `block_stop`: completes blocks, never keeping empty text; `tool_call`: parses input,
//! size-limited, broken input becomes an error result. A fallback to another model voids earlier tool calls.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::llm::{LlmError, Stop, TurnEvent, Usage};
use crate::sse::Lines;

const MAX_TOOL_INPUT: usize = 64 << 10;

#[derive(Debug)]
enum Block {
    Tool { id: String, name: String, input: String },
    Other(Value),
}

#[derive(Debug)]
pub(super) struct Sse {
    lines: Lines,
    blocks: HashMap<u64, Block>,
    content: Vec<TurnEvent>,
    usage: Usage,
    stop_reason: Option<String>,
    stop_category: Option<String>,
    stopped: bool,
}

impl Default for Sse {
    fn default() -> Self {
        Self {
            lines: Lines::default(),
            blocks: HashMap::new(),
            content: Vec::new(),
            usage: Usage { input: 0, output: 0, cache_read: 0, cache_write: 0 },
            stop_reason: None,
            stop_category: None,
            stopped: false,
        }
    }
}

impl Sse {
    pub(super) fn push(&mut self, chunk: &[u8]) -> Result<(), LlmError> {
        for data in self.lines.push(chunk)? {
            let event = serde_json::from_str::<Value>(&data).map_err(|_| LlmError::BadAnswer)?;
            self.event(&event)?;
        }
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<Vec<TurnEvent>, LlmError> {
        if !self.stopped || !self.blocks.is_empty() || !self.lines.is_empty() {
            return Err(LlmError::BadAnswer);
        }
        let Some(reason) = self.stop_reason else { return Err(LlmError::BadAnswer) };
        let stop = match reason.as_str() {
            "tool_use" => Stop::ToolUse,
            "max_tokens" | "model_context_window_exceeded" => Stop::Length,
            "refusal" => Stop::Refusal { category: self.stop_category },
            _ => Stop::End,
        };
        self.content.push(TurnEvent::Usage(self.usage));
        self.content.push(TurnEvent::Stop(stop));
        Ok(self.content)
    }

    fn event(&mut self, event: &Value) -> Result<(), LlmError> {
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                if let Some(usage) = event.pointer("/message/usage") {
                    self.merge_usage(usage);
                }
            }
            Some("content_block_start") => self.block_start(event)?,
            Some("content_block_delta") => self.block_delta(event)?,
            Some("content_block_stop") => self.block_stop(event)?,
            Some("message_delta") => self.message_delta(event),
            Some("message_stop") => self.stopped = true,
            Some("ping") => {}
            Some("error") => {
                if event.pointer("/error/type").and_then(Value::as_str) == Some("overloaded_error") {
                    return Err(LlmError::Status(529));
                }
                return Err(LlmError::BadAnswer);
            }
            _ => {}
        }
        Ok(())
    }

    fn merge_usage(&mut self, usage: &Value) {
        let replace = |key: &str, slot: &mut u32| {
            if let Some(tokens) = usage.get(key).and_then(Value::as_u64) {
                *slot = tokens.min(u32::MAX as u64) as u32;
            }
        };
        replace("input_tokens", &mut self.usage.input);
        replace("output_tokens", &mut self.usage.output);
        replace("cache_read_input_tokens", &mut self.usage.cache_read);
        replace("cache_creation_input_tokens", &mut self.usage.cache_write);
    }

    fn block_start(&mut self, event: &Value) -> Result<(), LlmError> {
        let Some(index) = event.get("index").and_then(Value::as_u64) else { return Err(LlmError::BadAnswer) };
        let Some(block) = event.get("content_block") else { return Err(LlmError::BadAnswer) };
        let block = if block.get("type").and_then(Value::as_str) == Some("tool_use") {
            let Some(id) = block.get("id").and_then(Value::as_str) else { return Err(LlmError::BadAnswer) };
            let Some(name) = block.get("name").and_then(Value::as_str) else { return Err(LlmError::BadAnswer) };
            Block::Tool { id: id.into(), name: name.into(), input: String::new() }
        } else {
            Block::Other(block.clone())
        };
        self.blocks.insert(index, block);
        Ok(())
    }

    fn block_delta(&mut self, event: &Value) -> Result<(), LlmError> {
        let Some(index) = event.get("index").and_then(Value::as_u64) else { return Err(LlmError::BadAnswer) };
        let Some(delta) = event.get("delta") else { return Err(LlmError::BadAnswer) };
        let Some(block) = self.blocks.get_mut(&index) else { return Err(LlmError::BadAnswer) };
        if delta.get("type").and_then(Value::as_str) == Some("input_json_delta") {
            let Block::Tool { input, .. } = block else { return Err(LlmError::BadAnswer) };
            let Some(part) = delta.get("partial_json").and_then(Value::as_str) else { return Err(LlmError::BadAnswer) };
            input.push_str(part);
            if input.len() > MAX_TOOL_INPUT {
                return Err(LlmError::BadAnswer);
            }
            return Ok(());
        }
        let Block::Other(Value::Object(block)) = block else { return Ok(()) };
        let Some(delta) = delta.as_object() else { return Ok(()) };
        for (key, value) in delta {
            if key == "type" {
                continue;
            }
            let Value::String(text) = value else { continue };
            let slot = block.entry(key.clone()).or_insert_with(|| Value::String(String::new()));
            if let Value::String(kept) = slot {
                kept.push_str(text);
            }
        }
        Ok(())
    }

    fn block_stop(&mut self, event: &Value) -> Result<(), LlmError> {
        let Some(index) = event.get("index").and_then(Value::as_u64) else { return Err(LlmError::BadAnswer) };
        let Some(block) = self.blocks.remove(&index) else { return Err(LlmError::BadAnswer) };
        match block {
            Block::Tool { id, name, input } => self.tool_call(id, name, input),
            Block::Other(block) => match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let Some(text) = block.get("text").and_then(Value::as_str) else { return Err(LlmError::BadAnswer) };
                    if !text.is_empty() {
                        self.content.push(TurnEvent::Text(text.into()));
                    }
                }
                Some("fallback") => {
                    self.content.retain(|item| {
                        matches!(item, TurnEvent::Text(_))
                            || matches!(item, TurnEvent::Opaque(value)
                                if value.get("type").and_then(Value::as_str) == Some("fallback"))
                    });
                    self.content.push(TurnEvent::Opaque(block));
                }
                _ => self.content.push(TurnEvent::Opaque(block)),
            },
        }
        Ok(())
    }

    fn tool_call(&mut self, id: String, name: String, input: String) {
        let parsed = if input.is_empty() { Ok(json!({})) } else { serde_json::from_str::<Value>(&input) };
        match parsed {
            Ok(input) => self.content.push(TurnEvent::ToolCall { id, name, input }),
            Err(_) => self.content.push(TurnEvent::BadToolCall {
                id,
                name,
                input: json!({}),
                error: json!({ "INVALID_JSON": input }).to_string(),
            }),
        }
    }

    fn message_delta(&mut self, event: &Value) {
        if let Some(delta) = event.get("delta") {
            if let Some(reason) = delta.get("stop_reason").and_then(Value::as_str) {
                self.stop_reason = Some(reason.into());
            }
            if let Some(category) = delta.pointer("/stop_details/category").and_then(Value::as_str) {
                self.stop_category = Some(category.into());
            }
        }
        if let Some(usage) = event.get("usage") {
            self.merge_usage(usage);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::llm::{LlmError, Stop, TurnEvent, Usage};

    use super::{MAX_TOOL_INPUT, Sse};
    use crate::sse::{MAX_BODY, MAX_LINE};

    const FIXTURE: &str = include_str!("../../tests/fixtures/claude/tools.sse");

    fn feed(sse: &mut Sse, body: &str) {
        for chunk in body.as_bytes().chunks(7) {
            sse.push(chunk).unwrap();
        }
    }

    #[test]
    fn a_recorded_turn_gives_its_events_in_order() {
        let mut sse = Sse::default();
        feed(&mut sse, FIXTURE);
        let events = sse.finish().unwrap();
        assert_eq!(
            events,
            vec![
                TurnEvent::Opaque(json!({
                    "type": "thinking",
                    "thinking": "The user wants their tasks and a search.",
                    "signature": "EqQBCgIaAhIM1gbcDa9GJwZA2b3hGgxV"
                })),
                TurnEvent::Text("Je regarde vos tâches et je cherche.".into()),
                TurnEvent::ToolCall {
                    id: "toolu_01T1".into(),
                    name: "list_tasks".into(),
                    input: json!({ "all": true })
                },
                TurnEvent::ToolCall {
                    id: "toolu_01T2".into(),
                    name: "search".into(),
                    input: json!({ "query": "ubuntu 24.04 iso" })
                },
                TurnEvent::Usage(Usage { input: 1200, output: 87, cache_read: 4000, cache_write: 300 }),
                TurnEvent::Stop(Stop::ToolUse),
            ]
        );
        for event in &events {
            if let TurnEvent::Opaque(block) = event {
                assert_eq!(
                    serde_json::to_string(block).unwrap(),
                    r#"{"type":"thinking","thinking":"The user wants their tasks and a search.","signature":"EqQBCgIaAhIM1gbcDa9GJwZA2b3hGgxV"}"#
                );
            }
        }
    }

    #[test]
    fn a_cut_stream_is_an_error_with_no_tool_call() {
        let mut sse = Sse::default();
        let cut = FIXTURE.find(r#"data: {"type":"content_block_stop","index":3}"#).unwrap_or(FIXTURE.len());
        feed(&mut sse, &FIXTURE[..cut]);
        assert_eq!(sse.finish(), Err(LlmError::BadAnswer));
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
        let open = json!({"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "t", "name": "n", "input": {}}});
        let delta = |piece: &str| {
            format!(
                "data: {}\n",
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": piece}})
            )
        };
        sse.push(format!("data: {open}\n").as_bytes()).unwrap();
        assert!(sse.push(delta(&"a".repeat(MAX_TOOL_INPUT / 2)).as_bytes()).is_ok());
        assert!(sse.push(delta(&"a".repeat(MAX_TOOL_INPUT / 2 + 1)).as_bytes()).is_err());
    }

    #[test]
    fn a_fallback_voids_the_tool_calls_before_it() {
        let lines = [
            json!({"type": "message_start", "message": {"usage": {"input_tokens": 10, "output_tokens": 1}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "t0", "name": "cancel_all", "input": {}}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": "{}"}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "content_block_start", "index": 1, "content_block": {"type": "fallback", "model": "claude-x"}}),
            json!({"type": "content_block_stop", "index": 1}),
            json!({"type": "content_block_start", "index": 2, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 2, "delta": {"type": "text_delta", "text": "I can't do that."}}),
            json!({"type": "content_block_stop", "index": 2}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 5}}),
            json!({"type": "message_stop"}),
        ];
        let mut sse = Sse::default();
        feed(&mut sse, &lines.iter().map(|line| format!("data: {line}\n\n")).collect::<String>());
        let events = sse.finish().unwrap();
        assert!(!events.iter().any(|e| matches!(e, TurnEvent::ToolCall { .. })), "{events:?}");
        assert!(events.contains(&TurnEvent::Opaque(json!({"type": "fallback", "model": "claude-x"}))), "{events:?}");
        assert!(events.contains(&TurnEvent::Text("I can't do that.".into())), "{events:?}");
    }
}
