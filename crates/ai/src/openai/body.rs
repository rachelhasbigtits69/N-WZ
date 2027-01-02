//! Builds the request body of an `openai-compat` turn. `body`: the JSON of one streamed request; `claude_model`: spots
//! Claude models, which are never sent through this provider.

use rmlx_engine::core::ops::ToolDef;
use serde_json::{Map, Value, json};

use crate::llm::{Block, Speaker, Turn};

pub(super) fn claude_model(model: &str) -> bool {
    model.to_ascii_lowercase().contains("claude")
}

pub(super) fn body(turn: &Turn, model: &str, format: Option<&Value>) -> Value {
    let mut map = Map::new();
    map.insert("model".into(), json!(model));
    map.insert("max_tokens".into(), json!(turn.max_output));
    map.insert("stream".into(), json!(true));
    map.insert("stream_options".into(), json!({ "include_usage": true }));
    let mut messages: Vec<Value> = Vec::with_capacity(turn.history.len() + 2);
    let system = texts(&turn.system);
    if !system.is_empty() {
        messages.push(json!({ "role": "system", "content": system }));
    }
    for message in turn.history.iter() {
        match message.speaker {
            Speaker::System => {
                let content = texts(&message.blocks);
                messages.push(json!({ "role": "system", "content": content }));
            }
            Speaker::User => {
                for block in message.blocks.iter() {
                    if let Block::ToolResult { id, content, is_error } = block {
                        let content = if *is_error { format!("Error: {content}") } else { content.clone() };
                        messages.push(json!({ "role": "tool", "tool_call_id": id, "content": content }));
                    }
                }
                let content = texts(&message.blocks);
                if !content.is_empty() {
                    messages.push(json!({ "role": "user", "content": content }));
                }
            }
            Speaker::Assistant => {
                let content = texts(&message.blocks);
                let content = (!content.is_empty()).then_some(content);
                let mut value = json!({ "role": "assistant", "content": content });
                let calls: Vec<Value> = message
                    .blocks
                    .iter()
                    .filter_map(|block| match block {
                        Block::ToolUse { id, name, input } => Some(json!({
                            "id": id,
                            "type": "function",
                            "function": { "name": name, "arguments": input.to_string() }
                        })),
                        _ => None,
                    })
                    .collect();
                if !calls.is_empty() {
                    value["tool_calls"] = Value::Array(calls);
                }
                messages.push(value);
            }
        }
    }
    if let Some(context) = &turn.context {
        messages.push(json!({ "role": "system", "content": context }));
    }
    map.insert("messages".into(), Value::Array(messages));
    if !turn.tools.is_empty() {
        let mut tools: Vec<&ToolDef> = turn.tools.iter().collect();
        tools.sort_by_key(|tool| tool.name);
        let tools: Vec<Value> = tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.input_schema,
                        "strict": true,
                    }
                })
            })
            .collect();
        map.insert("tools".into(), Value::Array(tools));
    }
    if let Some(schema) = format {
        map.insert(
            "response_format".into(),
            json!({
                "type": "json_schema",
                "json_schema": { "name": "answer", "schema": schema, "strict": true }
            }),
        );
    }
    Value::Object(map)
}

fn texts(blocks: &[Block]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_engine::core::ops::ToolDef;
    use rmlx_types::{Effect, TokenScope};
    use serde_json::{Value, json};

    use crate::llm::{Block, Effort, Message, ModelRole, Speaker, Turn};

    use super::{body, claude_model};

    fn tool(name: &'static str, description: &'static str) -> ToolDef {
        ToolDef {
            name,
            description,
            input_schema: json!({
                "type": "object",
                "properties": {},
                "required": [],
                "additionalProperties": false
            }),
            effect: Effect::Read,
            scope: TokenScope::Read,
        }
    }

    fn message(speaker: Speaker, blocks: Vec<Block>) -> Message {
        Message { speaker, blocks: Arc::from(blocks) }
    }

    fn turn(history: Vec<Message>, context: &str, effort: Effort, max_output: u32) -> Turn {
        Turn {
            system: Arc::from(vec![Block::Text("You are RMLX.".into()), Block::Text("Be brief.".into())]),
            tools: Arc::from(vec![tool("search", "Search files."), tool("list_tasks", "List tasks.")]),
            history: Arc::from(history),
            context: Some(context.into()),
            effort,
            max_output,
            model: ModelRole::Main,
        }
    }

    fn text(value: &Value) -> String {
        serde_json::to_string(value).unwrap_or_default()
    }

    #[test]
    fn a_two_tool_turn_has_the_golden_body() {
        let turn = turn(
            vec![
                message(Speaker::User, vec![Block::Text("hi".into())]),
                message(
                    Speaker::Assistant,
                    vec![
                        Block::Text("Looking.".into()),
                        Block::ToolUse { id: "t1".into(), name: "list_tasks".into(), input: json!({}) },
                        Block::ToolUse { id: "t2".into(), name: "search".into(), input: json!({ "query": "x" }) },
                    ],
                ),
                message(
                    Speaker::User,
                    vec![
                        Block::ToolResult { id: "t1".into(), content: "[]".into(), is_error: false },
                        Block::ToolResult { id: "t2".into(), content: "down".into(), is_error: true },
                    ],
                ),
            ],
            "time: 10:00",
            Effort::Medium,
            4096,
        );
        let schema = json!({
            "type": "object",
            "properties": { "answer": { "type": "string" } },
            "required": ["answer"],
            "additionalProperties": false
        });
        let expected = json!({
            "model": "llama3.1",
            "max_tokens": 4096,
            "stream": true,
            "stream_options": { "include_usage": true },
            "messages": [
                { "role": "system", "content": "You are RMLX.\n\nBe brief." },
                { "role": "user", "content": "hi" },
                { "role": "assistant", "content": "Looking.", "tool_calls": [
                    { "id": "t1", "type": "function",
                      "function": { "name": "list_tasks", "arguments": "{}" } },
                    { "id": "t2", "type": "function",
                      "function": { "name": "search", "arguments": "{\"query\":\"x\"}" } }
                ] },
                { "role": "tool", "tool_call_id": "t1", "content": "[]" },
                { "role": "tool", "tool_call_id": "t2", "content": "Error: down" },
                { "role": "system", "content": "time: 10:00" }
            ],
            "tools": [
                { "type": "function", "function": {
                    "name": "list_tasks",
                    "description": "List tasks.",
                    "parameters": { "type": "object", "properties": {}, "required": [],
                                     "additionalProperties": false },
                    "strict": true } },
                { "type": "function", "function": {
                    "name": "search",
                    "description": "Search files.",
                    "parameters": { "type": "object", "properties": {}, "required": [],
                                     "additionalProperties": false },
                    "strict": true } }
            ],
            "response_format": {
                "type": "json_schema",
                "json_schema": { "name": "answer", "schema": schema, "strict": true }
            }
        });
        let got = body(&turn, "llama3.1", Some(&schema));
        assert_eq!(text(&got), text(&expected));
        for key in ["tool_choice", "temperature", "reasoning_effort"] {
            assert!(!got.as_object().is_some_and(|map| map.contains_key(key)), "{key} must not be a top-level key");
        }
        let got = body(&turn, "llama3.1", None);
        assert!(got.get("response_format").is_none());
        assert_eq!(
            text(got.get("messages").unwrap_or(&Value::Null)),
            text(expected.get("messages").unwrap_or(&Value::Null))
        );
    }

    #[test]
    fn claude_models_are_recognised() {
        assert!(claude_model("claude-opus-5-5"));
        assert!(claude_model("anthropic/Claude-Sonnet"));
        assert!(!claude_model("llama3.1"));
        assert!(!claude_model("gpt-5"));
    }
}
