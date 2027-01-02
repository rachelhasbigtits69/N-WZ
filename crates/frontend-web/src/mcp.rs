//! The MCP endpoint over Streamable HTTP, one JSON-RPC message per POST, off unless `ENABLE_MCP`, and for API tokens
//! only, never cookies. `mcp`: checks off, origin, token, then message; `check`: protocol version and mirrored
//! headers, for both protocol versions; `reply`, `Fault`: fixed-text errors that leak nothing.

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{FromRequest, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use rmlx_types::OptionValue;
use serde_json::{Value, json};

use crate::api::events::origin_ok;
use crate::auth::token;
use crate::error;
use crate::state::Web;

mod tools;

#[cfg(test)]
mod tests;

const MODERN: &str = "2026-07-28";
const LEGACY: &str = "2025-11-25";
const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";

pub fn routes() -> Router<Web> {
    Router::new().route("/mcp", any(mcp))
}

struct Fault {
    status: StatusCode,
    code: i64,
    message: &'static str,
    data: Option<Value>,
}

const fn fault(status: StatusCode, code: i64, message: &'static str) -> Fault {
    Fault { status, code, message, data: None }
}

const fn invalid_request() -> Fault {
    fault(StatusCode::BAD_REQUEST, -32600, "Invalid Request")
}

const fn mismatch() -> Fault {
    fault(StatusCode::BAD_REQUEST, -32020, "Header mismatch")
}

fn unsupported(requested: &str) -> Fault {
    Fault {
        data: Some(json!({ "supported": [MODERN, LEGACY], "requested": requested })),
        ..fault(StatusCode::BAD_REQUEST, -32022, "Unsupported protocol version")
    }
}

fn reply(id: Option<&Value>, result: Result<Value, Fault>) -> Response {
    let (status, mut body) = match result {
        Ok(mut result) => {
            result["resultType"] = json!("complete");
            (StatusCode::OK, json!({ "jsonrpc": "2.0", "result": result }))
        }
        Err(fault) => {
            let mut error = json!({ "code": fault.code, "message": fault.message });
            if let Some(data) = fault.data {
                error["data"] = data;
            }
            (fault.status, json!({ "jsonrpc": "2.0", "error": error }))
        }
    };
    if let Some(id) = id {
        body["id"] = id.clone();
    }
    (status, Json(body)).into_response()
}

async fn mcp(State(web): State<Web>, req: Request) -> Response {
    if web.core.setting("ENABLE_MCP") != Some(OptionValue::Bool(true)) {
        return error::not_found(req.uri().clone()).await;
    }
    if req.method() != Method::POST {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")]).into_response();
    }
    let (parts, body) = req.into_parts();
    if let Some(origin) = parts.headers.get(header::ORIGIN)
        && !origin.to_str().is_ok_and(|origin| origin_ok(&web, &parts.headers, origin))
    {
        return reply(None, Err(fault(StatusCode::FORBIDDEN, -32600, "Forbidden origin")));
    }
    let bearer = match token::bearer(&parts, &web).await {
        Ok(bearer) => bearer,
        Err(status) => return status.into_response(),
    };
    let headers = parts.headers.clone();
    let bytes = match Bytes::from_request(Request::from_parts(parts, body), &web).await {
        Ok(bytes) => bytes,
        Err(rejection) => return rejection.into_response(),
    };
    let Ok(message) = serde_json::from_slice::<Value>(&bytes) else {
        return reply(None, Err(fault(StatusCode::BAD_REQUEST, -32700, "Parse error")));
    };
    let (Some("2.0"), Some(method)) =
        (message.get("jsonrpc").and_then(Value::as_str), message.get("method").and_then(Value::as_str))
    else {
        return reply(None, Err(invalid_request()));
    };
    let id = match message.get("id") {
        None => return StatusCode::ACCEPTED.into_response(),
        Some(id) if id.is_string() || id.is_i64() || id.is_u64() => id,
        Some(_) => return reply(None, Err(invalid_request())),
    };
    let params = message.get("params");
    if let Err(fault) = check(&headers, method, params) {
        return reply(Some(id), Err(fault));
    }
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": LEGACY,
            "capabilities": { "tools": {} },
            "serverInfo": server_info(),
        })),
        "server/discover" => Ok(json!({
            "supportedVersions": [MODERN, LEGACY],
            "capabilities": { "tools": {} },
            "_meta": { "io.modelcontextprotocol/serverInfo": server_info() },
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tools::list(&web, &bearer).await),
        "tools/call" => tools::call(&web, &bearer, params).await,
        _ => Err(fault(StatusCode::NOT_FOUND, -32601, "Method not found")),
    };
    reply(Some(id), result)
}

fn server_info() -> Value {
    json!({ "name": "rmlx", "version": env!("CARGO_PKG_VERSION") })
}

fn check(headers: &HeaderMap, method: &str, params: Option<&Value>) -> Result<(), Fault> {
    let meta = params.and_then(|params| params.get("_meta"));
    let declared = meta.and_then(|meta| meta.get(META_VERSION));
    let version = match headers.get("mcp-protocol-version") {
        None => None,
        Some(value) => Some(value.to_str().map_err(|_| unsupported(""))?),
    };
    match version {
        None | Some(LEGACY) if declared.is_some() => Err(mismatch()),
        None | Some(LEGACY) => Ok(()),
        Some(MODERN) => {
            if declared.is_none() || !meta.and_then(|meta| meta.get(META_CAPABILITIES)).is_some_and(Value::is_object) {
                return Err(fault(StatusCode::BAD_REQUEST, -32602, "Missing request metadata"));
            }
            let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
            let named = method != "tools/call"
                || text("mcp-name").is_some_and(|name| {
                    params.and_then(|params| params.get("name")).and_then(Value::as_str) == Some(name)
                });
            if declared.and_then(Value::as_str) == Some(MODERN) && text("mcp-method") == Some(method) && named {
                Ok(())
            } else {
                Err(mismatch())
            }
        }
        Some(other) => Err(unsupported(other)),
    }
}
