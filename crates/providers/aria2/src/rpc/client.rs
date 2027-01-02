//! aria2 JSON-RPC over HTTP through the guarded client, every call carrying the secret token. `Rpc::call`,
//! `multicall`: requests; `RpcError`: unreachable versus refused.

use std::net::{Ipv4Addr, SocketAddr};

use rmlx_net::header::{CONTENT_TYPE, HeaderValue};
use rmlx_net::{Client, Method, Request, Url};
use rmlx_types::Secret;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum RpcError {
    #[error("aria2 is unreachable: {0}")]
    Transport(String),
    #[error("{message}")]
    Aria2 { code: i64, message: String },
}

#[derive(Debug, Deserialize)]
struct Fault {
    code: i64,
    message: String,
}

impl From<Fault> for RpcError {
    fn from(fault: Fault) -> Self {
        Self::Aria2 { code: fault.code, message: fault.message }
    }
}

#[derive(Debug, Deserialize)]
struct Answer {
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<Fault>,
}

#[derive(Debug, Clone)]
pub(crate) struct Rpc {
    http: Client,
    url: Url,
    token: String,
}

impl Rpc {
    pub fn new(port: u16, secret: &Secret) -> Result<Self, RpcError> {
        let http = Client::trusted(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).map_err(transport)?;
        let url = Url::parse(&format!("http://127.0.0.1:{port}/jsonrpc")).map_err(transport)?;
        Ok(Self { http, url, token: format!("token:{}", secret.expose()) })
    }

    pub async fn call(&self, method: &str, params: Vec<Value>) -> Result<Value, RpcError> {
        self.send(method, self.with_token(params)).await
    }

    pub async fn multicall(&self, calls: Vec<(&str, Vec<Value>)>) -> Result<Vec<Result<Value, RpcError>>, RpcError> {
        if calls.is_empty() {
            return Ok(Vec::new());
        }
        let batch = calls
            .into_iter()
            .map(|(method, params)| json!({"methodName": method, "params": self.with_token(params)}))
            .collect();
        let Value::Array(results) = self.send("system.multicall", vec![Value::Array(batch)]).await? else {
            return Err(RpcError::Transport("system.multicall didn't answer a list".into()));
        };
        Ok(results
            .into_iter()
            .map(|one| match one {
                Value::Array(mut wrapped) if wrapped.len() == 1 => Ok(wrapped.remove(0)),
                fault => Err(serde_json::from_value::<Fault>(fault).map_or_else(transport, RpcError::from)),
            })
            .collect())
    }

    fn with_token(&self, mut params: Vec<Value>) -> Vec<Value> {
        params.insert(0, Value::String(self.token.clone()));
        params
    }

    async fn send(&self, method: &str, params: Vec<Value>) -> Result<Value, RpcError> {
        let body = json!({"jsonrpc": "2.0", "id": "rmlx", "method": method, "params": params});
        let mut request = Request::new(Method::POST, self.url.clone());
        request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        *request.body_mut() = Some(body.to_string().into());
        let response = self.http.execute(request).await.map_err(transport)?;
        let bytes = response.bytes().await.map_err(|e| transport(e.without_url()))?;
        match serde_json::from_slice::<Answer>(&bytes).map_err(transport)? {
            Answer { error: Some(fault), .. } => Err(fault.into()),
            Answer { result, .. } => Ok(result.unwrap_or(Value::Null)),
        }
    }
}

fn transport(error: impl std::fmt::Display) -> RpcError {
    RpcError::Transport(error.to_string())
}
