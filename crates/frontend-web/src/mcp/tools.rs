//! MCP `tools/list` and `tools/call` as the token's user. `tools`, `list`: narrowed by role, then token scope; `call`:
//! enforces the scope, which the core doesn't check; writes wait on a Telegram card no token can answer; `key`: errors
//! show only the i18n key.

use axum::http::StatusCode;
use rmlx_engine::access::auth::AuthError;
use rmlx_engine::config::settings::ConfigError;
use rmlx_engine::core::CoreError;
use rmlx_engine::core::ops::{Run, ToolDef};
use rmlx_types::Origin;
use serde_json::{Map, Value, json};

use super::{Fault, fault};
use crate::api::scope::{self, Op, covers};
use crate::auth::Bearer;
use crate::state::Web;

const fn invalid_params() -> Fault {
    fault(StatusCode::OK, -32602, "Invalid params")
}

async fn tools(web: &Web, bearer: &Bearer) -> Vec<ToolDef> {
    web.core.tools(&bearer.actor, &Origin::Api { token: bearer.id }).await
}

pub(super) async fn list(web: &Web, bearer: &Bearer) -> Value {
    let tools: Vec<Value> = tools(web, bearer)
        .await
        .into_iter()
        .filter(|tool| covers(bearer.scope, tool.scope))
        .map(|tool| json!({ "name": tool.name, "description": tool.description, "inputSchema": tool.input_schema }))
        .collect();
    json!({ "tools": tools })
}

pub(super) async fn call(web: &Web, bearer: &Bearer, params: Option<&Value>) -> Result<Value, Fault> {
    let name = params.and_then(|params| params.get("name")).and_then(Value::as_str).ok_or_else(invalid_params)?;
    let Some(tool) = tools(web, bearer).await.into_iter().find(|tool| tool.name == name) else {
        return Err(fault(StatusCode::OK, -32602, "Unknown tool"));
    };
    if !covers(bearer.scope, tool.scope) {
        return Ok(result(&json!({ "error": "web_api.scope", "scope": tool.scope }), true));
    }
    let input = match params.and_then(|params| params.get("arguments")) {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(input @ Value::Object(_)) => input.clone(),
        Some(_) => return Err(invalid_params()),
    };
    if tool.name == "list_tasks" && input["all"] == json!(true) && !scope::allows(bearer.scope, Op::ListAllTasks) {
        return Ok(result(&json!({ "error": "web_api.scope", "scope": scope::needs(Op::ListAllTasks) }), true));
    }
    let origin = Origin::Api { token: bearer.id };
    Ok(match web.core.call(&bearer.actor, &origin, tool.name, input, Run::Ask).await {
        Ok(output) => result(&output, false),
        Err(error) => result(&json!({ "error": key(&error) }), true),
    })
}

fn result(value: &Value, failed: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": value.to_string() }], "isError": failed })
}

fn key(error: &CoreError) -> &str {
    match error {
        CoreError::Auth(AuthError::Store(_))
        | CoreError::Random(_)
        | CoreError::UnknownOp(_)
        | CoreError::Config(ConfigError::Toml(_) | ConfigError::Parse(_) | ConfigError::Store(_)) => {
            tracing::warn!(%error, "an MCP tool call failed");
            "core.unavailable"
        }
        _ => error.key(),
    }
}
