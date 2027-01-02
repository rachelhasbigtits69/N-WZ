//! Builds the request body of a `claude` turn. `body`: the JSON of one streamed request; `falls_back`: models taking
//! the server-side refusal fallback; `system_block`, `message_block`: block encoding; `mark_cache`: cache breakpoints.
//! Later turns only append, keeping the cached prefix.

use rmlx_engine::core::ops::ToolDef;
use serde_json::{Map, Value, json};

use crate::llm::{Block, Effort, Speaker, Turn};

pub(super) const VERSION: &str = "2026-10-21";
pub(super) const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

pub(super) fn falls_back(model: &str) -> bool {
    model.starts_with("claude-opus-5")
        || model.starts_with("claude-fable-")
        || model.starts_with("claude-mythos-")
        || model == "claude-sonnet-5-5"
}

pub(super) fn body(turn: &Turn, model: &str, format: Option<&Value>) -> Value {
    let mut map = Map::new();
    map.insert("model".into(), json!(model));
    map.insert("max_tokens".into(), json!(turn.max_output));
    map.insert("stream".into(), json!(true));
    if !turn.system.is_empty() {
        let mut system: Vec<Value> = turn.system.iter().filter_map(system_block).collect();
        if let Some(last) = system.last_mut() {
            mark_cache(last);
        }
        map.insert("system".into(), Value::Array(system));
    }
    if !turn.tools.is_empty() {
        let mut tools: Vec<&ToolDef> = turn.tools.iter().collect();
        tools.sort_by_key(|tool| tool.name);
        let tools: Vec<Value> = tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "input_schema": tool.input_schema,
                    "strict": true,
                    "eager_input_streaming": true,
                })
            })
            .collect();
        map.insert("tools".into(), Value::Array(tools));
    }
    let mut messages: Vec<Value> = Vec::with_capacity(turn.history.len() + usize::from(turn.context.is_some()));
    for message in turn.history.iter() {
        let role = match message.speaker {
            Speaker::User => "user",
            Speaker::Assistant => "assistant",
            Speaker::System => "system",
        };
        let blocks: Vec<Value> = message.blocks.iter().map(message_block).collect();
        messages.push(json!({ "role": role, "content": blocks }));
    }
    if let Some(context) = &turn.context {
        messages.push(json!({ "role": "system", "content": [{ "type": "text", "text": context }] }));
    }
    if let Some(last_user) = turn.history.iter().rposition(|message| message.speaker == Speaker::User)
        && let Some(blocks) =
            messages.get_mut(last_user).and_then(|message| message.get_mut("content")).and_then(Value::as_array_mut)
        && let Some(last) = blocks.last_mut()
    {
        mark_cache(last);
    }
    map.insert("messages".into(), Value::Array(messages));
    let effort = match turn.effort {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
    };
    let mut output_config = Map::new();
    output_config.insert("effort".into(), json!(effort));
    if let Some(schema) = format {
        output_config.insert("format".into(), json!({ "type": "json_schema", "schema": schema }));
    }
    map.insert("output_config".into(), Value::Object(output_config));
    if falls_back(model) {
        map.insert("fallbacks".into(), json!("default"));
    }
    Value::Object(map)
}

fn system_block(block: &Block) -> Option<Value> {
    match block {
        Block::Text(text) => Some(json!({ "type": "text", "text": text })),
        Block::Opaque(value) => Some(value.clone()),
        _ => None,
    }
}

fn message_block(block: &Block) -> Value {
    match block {
        Block::Text(text) => json!({ "type": "text", "text": text }),
        Block::ToolUse { id, name, input } => {
            json!({ "type": "tool_use", "id": id, "name": name, "input": input })
        }
        Block::ToolResult { id, content, is_error } => {
            json!({ "type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error })
        }
        Block::Opaque(value) => value.clone(),
    }
}

fn mark_cache(block: &mut Value) {
    if let Value::Object(map) = block {
        map.insert("cache_control".into(), json!({ "type": "ephemeral" }));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_engine::core::ops::ToolDef;
    use rmlx_types::{Effect, TokenScope};
    use serde_json::{Map, Value, json};

    use crate::llm::{Block, Effort, Message, ModelRole, Speaker, Turn};

    use super::body;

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

    fn strip(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut out = Map::new();
                for (key, item) in map {
                    if key != "cache_control" {
                        out.insert(key.clone(), strip(item));
                    }
                }
                Value::Object(out)
            }
            Value::Array(items) => Value::Array(items.iter().map(strip).collect()),
            _ => value.clone(),
        }
    }

    #[test]
    fn a_two_tool_turn_has_the_golden_body() {
        let turn = turn(
            vec![
                message(Speaker::User, vec![Block::Text("hi".into())]),
                message(
                    Speaker::Assistant,
                    vec![
                        Block::Opaque(json!({ "type": "thinking", "thinking": "", "signature": "sig1" })),
                        Block::ToolUse { id: "t1".into(), name: "list_tasks".into(), input: json!({}) },
                    ],
                ),
                message(
                    Speaker::User,
                    vec![Block::ToolResult { id: "t1".into(), content: "[]".into(), is_error: false }],
                ),
            ],
            "time: 10:00",
            Effort::Medium,
            4096,
        );
        let expected = json!({
            "model": "claude-opus-5-5",
            "max_tokens": 4096,
            "stream": true,
            "system": [
                { "type": "text", "text": "You are RMLX." },
                { "type": "text", "text": "Be brief.", "cache_control": { "type": "ephemeral" } }
            ],
            "tools": [
                {
                    "name": "list_tasks",
                    "description": "List tasks.",
                    "input_schema": { "type": "object", "properties": {}, "required": [], "additionalProperties": false },
                    "strict": true,
                    "eager_input_streaming": true
                },
                {
                    "name": "search",
                    "description": "Search files.",
                    "input_schema": { "type": "object", "properties": {}, "required": [], "additionalProperties": false },
                    "strict": true,
                    "eager_input_streaming": true
                }
            ],
            "messages": [
                { "role": "user", "content": [{ "type": "text", "text": "hi" }] },
                { "role": "assistant", "content": [
                    { "type": "thinking", "thinking": "", "signature": "sig1" },
                    { "type": "tool_use", "id": "t1", "name": "list_tasks", "input": {} }
                ] },
                { "role": "user", "content": [
                    { "type": "tool_result", "tool_use_id": "t1", "content": "[]", "is_error": false,
                      "cache_control": { "type": "ephemeral" } }
                ] },
                { "role": "system", "content": [{ "type": "text", "text": "time: 10:00" }] }
            ],
            "output_config": { "effort": "medium" },
            "fallbacks": "default"
        });
        let got = body(&turn, "claude-opus-5-5", None);
        assert_eq!(text(&got), text(&expected));
        for key in ["thinking", "temperature", "top_p", "top_k", "tool_choice"] {
            assert!(!got.as_object().is_some_and(|map| map.contains_key(key)), "{key} must not be a top-level key");
        }
        assert!(body(&turn, "claude-haiku-5-5", None).get("fallbacks").is_none());
    }

    #[test]
    fn a_second_turn_only_appends() {
        let first = body(
            &turn(vec![message(Speaker::User, vec![Block::Text("hi".into())])], "ctx", Effort::Low, 1024),
            "claude-sonnet-5",
            None,
        );
        let second = body(
            &turn(
                vec![
                    message(Speaker::User, vec![Block::Text("hi".into())]),
                    message(Speaker::System, vec![Block::Text("ctx".into())]),
                    message(Speaker::Assistant, vec![Block::Text("hello".into())]),
                    message(Speaker::User, vec![Block::Text("more".into())]),
                ],
                "ctx2",
                Effort::Low,
                1024,
            ),
            "claude-sonnet-5",
            None,
        );
        let first = strip(&first);
        let second = strip(&second);
        let null = Value::Null;
        assert_eq!(text(first.get("system").unwrap_or(&null)), text(second.get("system").unwrap_or(&null)));
        assert_eq!(text(first.get("tools").unwrap_or(&null)), text(second.get("tools").unwrap_or(&null)));
        let at = |value: &Value, i: usize| -> Value {
            value
                .get("messages")
                .and_then(Value::as_array)
                .and_then(|messages| messages.get(i))
                .cloned()
                .unwrap_or(Value::Null)
        };
        for i in 0..2 {
            assert_eq!(text(&at(&first, i)), text(&at(&second, i)));
        }
    }
}
