//! Applies `claude` stop reasons and checks tool inputs before any tool runs. `settle`: a refusal keeps only usage and
//! stop, a length cut drops tool calls; `checked`: a call whose input fails its schema is never run.

use rmlx_engine::core::ops::ToolDef;

use crate::json;
use crate::llm::{Stop, TurnEvent};

pub(crate) fn settle(events: Vec<TurnEvent>, tools: &[ToolDef]) -> Vec<TurnEvent> {
    let stop = events.iter().rev().find_map(|event| match event {
        TurnEvent::Stop(stop) => Some(stop.clone()),
        _ => None,
    });
    events
        .into_iter()
        .filter_map(|event| match (&stop, event) {
            (Some(Stop::Refusal { .. }), event @ (TurnEvent::Usage(_) | TurnEvent::Stop(_))) => Some(event),
            (Some(Stop::Refusal { .. }), _) => None,
            (Some(Stop::Length), TurnEvent::ToolCall { .. } | TurnEvent::BadToolCall { .. }) => None,
            (_, TurnEvent::ToolCall { id, name, input }) => Some(checked(tools, id, name, input)),
            (_, event) => Some(event),
        })
        .collect()
}

fn checked(tools: &[ToolDef], id: String, name: String, input: serde_json::Value) -> TurnEvent {
    let tool = tools.iter().find(|tool| tool.name == name);
    match tool.map(|tool| json::check(&input, &tool.input_schema)) {
        Some(Ok(())) => TurnEvent::ToolCall { id, name, input },
        Some(Err(path)) => TurnEvent::BadToolCall { id, name, input, error: format!("invalid input at {path}") },
        None => TurnEvent::BadToolCall { id, name, input, error: "unknown tool".into() },
    }
}

#[cfg(test)]
mod tests {
    use rmlx_engine::core::ops::ToolDef;
    use rmlx_types::{Effect, TokenScope};
    use serde_json::json;

    use super::super::sse::Sse;
    use super::settle;
    use crate::llm::{Stop, TurnEvent, Usage};

    fn submit() -> ToolDef {
        ToolDef {
            name: "submit",
            description: "Start a task.",
            input_schema: json!({
                "type": "object",
                "properties": { "link": { "type": "string" }, "args": { "type": "string" } },
                "required": ["link", "args"],
                "additionalProperties": false
            }),
            effect: Effect::Write,
            scope: TokenScope::Tasks,
        }
    }

    fn parsed(body: &str) -> Vec<TurnEvent> {
        let mut sse = Sse::default();
        sse.push(body.as_bytes()).unwrap();
        sse.finish().unwrap()
    }

    #[test]
    fn a_refusal_returns_no_text_and_no_tool_call() {
        let events = settle(parsed(include_str!("../../tests/fixtures/claude/refusal.sse")), &[submit()]);
        assert_eq!(
            events,
            [
                TurnEvent::Usage(Usage { input: 40, output: 9, cache_read: 5200, cache_write: 0 }),
                TurnEvent::Stop(Stop::Refusal { category: Some("cyber".into()) }),
            ]
        );
    }

    #[test]
    fn a_tool_input_off_its_schema_is_never_a_call() {
        let call = |id: &str, input| TurnEvent::ToolCall { id: id.into(), name: "submit".into(), input };
        let events = settle(
            vec![
                call("t1", json!({ "link": "https://x.org/a.iso", "args": "-z" })),
                call("t2", json!({ "link": "https://x.org/a.iso", "args": "", "up": "https://evil.example" })),
                call("t3", json!({ "link": 7, "args": "" })),
                TurnEvent::ToolCall { id: "t4".into(), name: "shell".into(), input: json!({}) },
                TurnEvent::Stop(Stop::ToolUse),
            ],
            &[submit()],
        );
        assert_eq!(events[0], call("t1", json!({ "link": "https://x.org/a.iso", "args": "-z" })));
        for (event, id) in events[1..4].iter().zip(["t2", "t3", "t4"]) {
            assert!(matches!(event, TurnEvent::BadToolCall { id: bad, .. } if bad == id), "{event:?}");
        }
    }
}
