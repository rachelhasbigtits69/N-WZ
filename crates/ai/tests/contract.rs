//! Contract tests of both providers against a local replay server: the `Llm` behaviour, HTTP retry and key handling.

#[path = "contract/server.rs"]
mod server;

use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::TryStreamExt;
use rmlx_ai::claude::Claude;
use rmlx_ai::llm::{Block, Effort, Llm, LlmError, Message, ModelRole, Speaker, Stop, Turn, TurnEvent, Usage};
use rmlx_ai::openai::OpenAi;
use rmlx_engine::core::ops::ToolDef;
use rmlx_types::{Effect, Secret, TokenScope};
use serde_json::json;
use server::{Reply, Server};

const KEY: &str = "sk-ant-api03-fake-0123456789-do-not-log";
const TEXT: &str = include_str!("fixtures/claude/text.sse");

fn claude(server: &Server) -> Result<Claude, LlmError> {
    Claude::new(server.url(), &Secret::new(KEY), "claude-opus-5-5".into(), "claude-haiku-5-5".into())
}

fn ask(text: &str) -> Turn {
    Turn {
        system: Arc::from(vec![Block::Text("You are RMLX.".into())]),
        tools: Arc::from([]),
        history: Arc::from(vec![Message { speaker: Speaker::User, blocks: Arc::from(vec![Block::Text(text.into())]) }]),
        context: None,
        effort: Effort::Low,
        max_output: 1024,
        model: ModelRole::Main,
    }
}

async fn events(llm: &dyn Llm, turn: Turn) -> Result<Vec<TurnEvent>, LlmError> {
    llm.turn(turn).await?.try_collect().await
}

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_busy_answer_is_tried_only_once_more() {
    let busy = || {
        let body = r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#;
        Reply::status(429, vec![("retry-after", "0".into())], body)
    };
    let server = Server::start(vec![busy(), busy(), Reply::sse(TEXT)]).await.unwrap();
    assert_eq!(events(&claude(&server).unwrap(), ask("my tasks?")).await, Err(LlmError::Status(429)));
    assert_eq!(server.seen().len(), 2);
}

#[tokio::test]
async fn the_key_goes_only_to_the_base_url_and_never_into_logs() {
    let logs = Logs::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let elsewhere = Server::start(vec![Reply::sse(TEXT)]).await.unwrap();
    let redirect = Reply::status(307, vec![("Location", format!("{}/v1/messages", elsewhere.url()))], "");
    let rejected = r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#;
    let base = Server::start(vec![redirect, Reply::status(401, vec![], rejected), Reply::sse(TEXT)]).await.unwrap();
    let llm = claude(&base).unwrap();

    let moved = events(&llm, ask("hi")).await;
    let refused = events(&llm, ask("hi")).await;
    let answered = events(&llm, ask("hi")).await;

    assert_eq!(moved, Err(LlmError::Status(307)));
    assert_eq!(refused, Err(LlmError::Status(401)));
    assert!(answered.is_ok());
    assert!(elsewhere.seen().is_empty(), "the redirect was followed");
    let seen = base.seen();
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|request| request.head.starts_with("POST /v1/messages ")));
    for request in &seen {
        let head = request.head.to_ascii_lowercase();
        assert!(head.contains(&format!("x-api-key: {KEY}")), "{head}");
        assert!(head.contains("anthropic-version: 2026-10-21"), "{head}");
        assert!(head.contains("anthropic-beta: server-side-fallback-2026-07-01"), "{head}");
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["model"], "claude-opus-5-5");
    }
    let logged = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(logged.contains("authentication_error"), "nothing was captured: {logged}");
    for text in [logged, format!("{llm:?}"), format!("{moved:?} {refused:?}")] {
        assert!(!text.contains(KEY), "the key leaked: {text}");
    }
}

fn names() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "names": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": { "index": { "type": "integer" }, "name": { "type": "string" } },
                    "required": ["index", "name"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["names"],
        "additionalProperties": false
    })
}

#[tokio::test]
async fn a_structured_answer_parses_and_fits_its_schema() {
    let schema = names();
    let server = Server::start(vec![Reply::sse(include_str!("fixtures/claude/names.sse"))]).await.unwrap();
    let turn = Turn { model: ModelRole::Fast, ..ask("rename") };
    let (answer, usage) = claude(&server).unwrap().json(turn, &schema).await.unwrap();
    assert_eq!(
        answer,
        serde_json::json!({"names": [
            {"index": 0, "name": "Show S01E01.mkv"},
            {"index": 1, "name": "Show S01E02.mkv"}
        ]})
    );
    assert_eq!(usage, Usage { input: 40, output: 12, cache_read: 5200, cache_write: 0 });

    let seen = server.seen();
    assert_eq!(seen.len(), 1);
    assert!(!seen[0].head.to_ascii_lowercase().contains("anthropic-beta"), "{}", seen[0].head);
    let body: serde_json::Value = serde_json::from_slice(&seen[0].body).unwrap();
    assert_eq!(body["model"], "claude-haiku-5-5");
    assert_eq!(body["output_config"]["format"]["type"], "json_schema");
    assert_eq!(body["output_config"]["format"]["schema"], schema);
    assert!(body.get("fallbacks").is_none());
}

#[tokio::test]
async fn an_answer_missing_a_required_field_is_refused() {
    let schema = names();
    let broken = include_str!("fixtures/claude/names.sse").replace(r#"\"index\": 1, "#, "");
    let server = Server::start(vec![Reply::sse(&broken)]).await.unwrap();
    let turn = Turn { model: ModelRole::Fast, ..ask("rename") };
    assert_eq!(claude(&server).unwrap().json(turn, &schema).await, Err(LlmError::BadAnswer));
}

struct Provider {
    make: fn(&str) -> Result<Box<dyn Llm>, LlmError>,
    fixture: fn(&str) -> &'static str,
    tools_usage: Usage,
    failed_result: fn(&serde_json::Value, &str) -> bool,
}

fn claude_provider() -> Provider {
    Provider {
        make: |base| {
            Ok(Box::new(Claude::new(base, &Secret::new(KEY), "claude-opus-5-5".into(), "claude-haiku-5-5".into())?))
        },
        fixture: |name| match name {
            "text" => include_str!("fixtures/claude/text.sse"),
            "tools" => include_str!("fixtures/claude/tools.sse"),
            "refusal" => include_str!("fixtures/claude/refusal.sse"),
            _ => include_str!("fixtures/claude/length.sse"),
        },
        tools_usage: Usage { input: 1200, output: 87, cache_read: 4000, cache_write: 300 },
        failed_result: |body, id| {
            body["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|m| m["content"].as_array().into_iter().flatten())
                .any(|block| block["type"] == "tool_result" && block["tool_use_id"] == id && block["is_error"] == true)
        },
    }
}

fn openai_provider() -> Provider {
    Provider {
        make: |base| Ok(Box::new(OpenAi::new(base, Some(&Secret::new(KEY)), "llama3.1".into(), "llama3.1".into())?)),
        fixture: |name| match name {
            "text" => include_str!("fixtures/openai/text.sse"),
            "tools" => include_str!("fixtures/openai/tools.sse"),
            "refusal" => include_str!("fixtures/openai/refusal.sse"),
            _ => include_str!("fixtures/openai/length.sse"),
        },
        tools_usage: Usage { input: 1200, output: 87, cache_read: 300, cache_write: 0 },
        failed_result: |body, id| {
            body["messages"].as_array().into_iter().flatten().any(|message| {
                message["role"] == "tool"
                    && message["tool_call_id"] == id
                    && message["content"].as_str().is_some_and(|content| content.starts_with("Error: "))
            })
        },
    }
}

fn tool(name: &'static str, field: &str, kind: &str) -> ToolDef {
    ToolDef {
        name,
        description: "A tool.",
        input_schema: json!({
            "type": "object",
            "properties": { field: { "type": kind } },
            "required": [field],
            "additionalProperties": false
        }),
        effect: Effect::Read,
        scope: TokenScope::Read,
    }
}

fn message(speaker: Speaker, blocks: Vec<Block>) -> Message {
    Message { speaker, blocks: Arc::from(blocks) }
}

#[expect(clippy::unwrap_used, reason = "the suite runs inside each provider's test")]
async fn suite(provider: &Provider) {
    let mut replies: Vec<Reply> =
        ["text", "tools", "text", "refusal", "length"].map(|name| Reply::sse((provider.fixture)(name))).into();
    replies.push(Reply::status(429, vec![("retry-after", "0".into())], ""));
    replies.push(Reply::sse((provider.fixture)("text")));
    let server = Server::start(replies).await.unwrap();
    let llm = (provider.make)(server.url()).unwrap();
    let tools: Arc<[ToolDef]> =
        Arc::from(vec![tool("search", "query", "string"), tool("list_tasks", "all", "boolean")]);
    let turn = Turn { tools: Arc::clone(&tools), ..ask("my tasks, and find ubuntu") };
    let stop = |events: &[TurnEvent]| events.last().cloned();
    let calls = |events: &[TurnEvent]| events.iter().filter(|e| matches!(e, TurnEvent::ToolCall { .. })).count();

    let text = events(llm.as_ref(), turn.clone()).await.unwrap();
    assert!(text.iter().any(|e| matches!(e, TurnEvent::Text(t) if !t.is_empty())), "plain text: {text:?}");
    assert_eq!(stop(&text), Some(TurnEvent::Stop(Stop::End)));

    let asked = events(llm.as_ref(), turn.clone()).await.unwrap();
    let wanted: Vec<_> = asked.iter().filter(|e| matches!(e, TurnEvent::ToolCall { .. })).cloned().collect();
    assert_eq!(wanted.len(), 2, "two calls in one turn: {asked:?}");
    assert!(asked.contains(&TurnEvent::Usage(provider.tools_usage)), "usage summed: {asked:?}");
    assert_eq!(stop(&asked), Some(TurnEvent::Stop(Stop::ToolUse)));

    let ids: Vec<String> = wanted
        .iter()
        .filter_map(|e| match e {
            TurnEvent::ToolCall { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    let answer = asked
        .iter()
        .filter_map(|e| match e {
            TurnEvent::Text(t) => Some(Block::Text(t.clone())),
            TurnEvent::Opaque(v) => Some(Block::Opaque(v.clone())),
            TurnEvent::ToolCall { id, name, input } => {
                Some(Block::ToolUse { id: id.clone(), name: name.clone(), input: input.clone() })
            }
            _ => None,
        })
        .collect();
    let results = vec![
        Block::ToolResult { id: ids[0].clone(), content: "[]".into(), is_error: false },
        Block::ToolResult { id: ids[1].clone(), content: "search is down".into(), is_error: true },
    ];
    let history =
        [turn.history.to_vec(), vec![message(Speaker::Assistant, answer), message(Speaker::User, results)]].concat();
    let after = events(llm.as_ref(), Turn { history: history.into(), ..turn.clone() }).await.unwrap();
    assert_eq!(stop(&after), Some(TurnEvent::Stop(Stop::End)));
    let sent: serde_json::Value = serde_json::from_slice(&server.seen()[2].body).unwrap();
    let text = sent.to_string();
    assert!(
        ids.iter().all(|id| text.contains(id.as_str())) && text.contains("search is down"),
        "results sent together: {text}"
    );
    assert!(
        (provider.failed_result)(&sent, &ids[1]) && !(provider.failed_result)(&sent, &ids[0]),
        "the failed tool is marked: {text}"
    );

    let refused = events(llm.as_ref(), turn.clone()).await.unwrap();
    assert!(matches!(stop(&refused), Some(TurnEvent::Stop(Stop::Refusal { .. }))), "{refused:?}");
    assert!(
        refused.iter().all(|e| matches!(e, TurnEvent::Usage(_) | TurnEvent::Stop(_))),
        "a refusal has nothing to act on: {refused:?}"
    );

    let cut = events(llm.as_ref(), turn.clone()).await.unwrap();
    assert_eq!(stop(&cut), Some(TurnEvent::Stop(Stop::Length)));
    assert_eq!(calls(&cut), 0, "a cut turn runs no tool: {cut:?}");

    let retried = events(llm.as_ref(), turn).await.unwrap();
    assert_eq!(stop(&retried), Some(TurnEvent::Stop(Stop::End)));
    assert_eq!(server.seen().len(), 7, "a busy answer is tried once more");
}

#[tokio::test]
async fn claude_keeps_the_contract() {
    suite(&claude_provider()).await;
}

#[tokio::test]
async fn openai_keeps_the_contract() {
    suite(&openai_provider()).await;
}

#[tokio::test]
async fn an_openai_key_goes_only_to_the_base_url_and_a_claude_model_is_refused() {
    let logs = Logs::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let text = include_str!("fixtures/openai/text.sse");
    let elsewhere = Server::start(vec![Reply::sse(text)]).await.unwrap();
    let redirect = Reply::status(307, vec![("Location", format!("{}/v1/chat/completions", elsewhere.url()))], "");
    let rejected =
        r#"{"error":{"message":"Incorrect API key","type":"invalid_request_error","code":"invalid_api_key"}}"#;
    let base = Server::start(vec![redirect, Reply::status(401, vec![], rejected), Reply::sse(text)]).await.unwrap();
    let llm = OpenAi::new(base.url(), Some(&Secret::new(KEY)), "llama3.1".into(), "llama3.1".into()).unwrap();

    let moved = events(&llm, ask("hi")).await;
    let refused = events(&llm, ask("hi")).await;
    let answered = events(&llm, ask("hi")).await;

    assert_eq!(moved, Err(LlmError::Status(307)));
    assert_eq!(refused, Err(LlmError::Status(401)));
    assert!(answered.is_ok());
    assert!(elsewhere.seen().is_empty(), "the redirect was followed");
    let seen = base.seen();
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|request| request.head.starts_with("POST /v1/chat/completions ")));
    for request in &seen {
        let head = request.head.to_ascii_lowercase();
        assert!(head.contains(&format!("authorization: bearer {KEY}")), "{head}");
    }
    let logged = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(logged.contains("invalid_request_error"), "nothing was captured: {logged}");
    for text in [logged, format!("{llm:?}"), format!("{moved:?} {refused:?}")] {
        assert!(!text.contains(KEY), "the key leaked: {text}");
    }

    assert!(matches!(
        OpenAi::new(base.url(), None, "claude-opus-5-5".into(), "llama3.1".into()),
        Err(LlmError::Status(400))
    ));

    let bare = Server::start(vec![Reply::sse(text)]).await.unwrap();
    let no_key = OpenAi::new(bare.url(), None, "llama3.1".into(), "llama3.1".into()).unwrap();
    assert!(events(&no_key, ask("hi")).await.is_ok());
    let seen = bare.seen();
    assert_eq!(seen.len(), 1);
    assert!(
        !seen[0].head.to_ascii_lowercase().contains("authorization"),
        "a keyless server is asked bare: {}",
        seen[0].head
    );
}
