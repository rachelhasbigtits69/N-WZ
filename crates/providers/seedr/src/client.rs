//! The Seedr API client; tokens stay in memory and errors never carry passwords or tokens. `Transport`, `Http`:
//! guarded POSTs; `Client::connect`, `refresh`, `api` (retries once on `expired_token`), `add_torrent`, `list`,
//! `space`, `fetch_file`, `delete`; `credentials`: the user's, else the bot's, never the bot's password with a user's
//! email.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rmlx_net::Client as NetClient;
use rmlx_net::header::{CONTENT_TYPE, HeaderValue};
use rmlx_net::{Method, Request, Url};
use rmlx_types::{OptionValue, Role, Secret, Settings, TaskError, readable};
use serde_json::{Value, json};

const TOKEN_URL: &str = "https://www.seedr.cc/oauth_test/token.php";
const RESOURCE_URL: &str = "https://www.seedr.cc/oauth_test/resource.php";
const CLIENT_ID: &str = "seedr_chrome";
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub(crate) struct Failure(pub String);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<Failure> for TaskError {
    fn from(failure: Failure) -> Self {
        TaskError::with_args("tg_seedr.error", &[("error", &failure.0)], failure.0.clone())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Endpoint {
    Token,
    Resource,
}

#[async_trait]
pub(crate) trait Transport: Send + Sync {
    async fn post(&self, endpoint: Endpoint, query: &[(&str, &str)], form: &[(&str, &str)]) -> Result<Value, Failure>;
}

pub(crate) struct Http(Result<NetClient, String>);

impl Http {
    pub(crate) fn new() -> Self {
        Self(NetClient::guarded(Role::User, false).map_err(|error| error.to_string()))
    }
}

#[async_trait]
impl Transport for Http {
    async fn post(&self, endpoint: Endpoint, query: &[(&str, &str)], form: &[(&str, &str)]) -> Result<Value, Failure> {
        let client = self.0.as_ref().map_err(|error| Failure(format!("Seedr request failed: {error}")))?;
        let mut url = Url::parse(match endpoint {
            Endpoint::Token => TOKEN_URL,
            Endpoint::Resource => RESOURCE_URL,
        })
        .map_err(|error| Failure(format!("Seedr request failed: {error}")))?;
        url.query_pairs_mut().extend_pairs(query.iter().copied());
        let body = form
            .iter()
            .map(|(key, value)| format!("{key}={}", utf8_percent_encode(value, NON_ALPHANUMERIC)))
            .collect::<Vec<_>>()
            .join("&");
        let mut request = Request::new(Method::POST, url);
        request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/x-www-form-urlencoded"));
        *request.body_mut() = Some(body.into());
        let response = tokio::time::timeout(TIMEOUT, client.execute(request))
            .await
            .map_err(|_| Failure("Seedr request failed: the endpoint didn't answer".into()))?
            .map_err(|error| Failure(format!("Seedr request failed: {error}")))?;
        let bytes = tokio::time::timeout(TIMEOUT, response.bytes())
            .await
            .map_err(|_| Failure("Seedr returned an invalid response!".into()))?
            .map_err(|_| Failure("Seedr returned an invalid response!".into()))?;
        serde_json::from_slice(&bytes).map_err(|_| Failure("Seedr returned an invalid response!".into()))
    }
}

struct Tokens {
    access: Secret,
    refresh: Secret,
}

pub(crate) struct Added {
    pub id: String,
    pub title: String,
}

pub(crate) struct Client {
    transport: Arc<dyn Transport>,
    tokens: Mutex<Tokens>,
}

impl Client {
    pub(crate) async fn connect(transport: Arc<dyn Transport>, email: &str, password: &str) -> Result<Self, Failure> {
        if email.is_empty() || password.is_empty() {
            return Err(Failure("Seedr Credentials not provided!".into()));
        }
        let form = [
            ("username", email),
            ("password", password),
            ("grant_type", "password"),
            ("client_id", CLIENT_ID),
            ("type", "login"),
        ];
        let answer = transport.post(Endpoint::Token, &[], &form).await?;
        let Some(access) = answer.get("access_token").and_then(Value::as_str) else {
            let detail = answer
                .get("error_description")
                .and_then(Value::as_str)
                .or_else(|| answer.get("error").and_then(Value::as_str))
                .map_or_else(|| answer.to_string(), str::to_owned);
            return Err(Failure(format!("Seedr Login Failed: {detail}")));
        };
        let refresh = answer.get("refresh_token").and_then(Value::as_str).unwrap_or_default();
        Ok(Self {
            transport,
            tokens: Mutex::new(Tokens { access: Secret::new(access), refresh: Secret::new(refresh) }),
        })
    }

    async fn refresh(&self) -> bool {
        let refresh = {
            let Ok(tokens) = self.tokens.lock() else { return false };
            if tokens.refresh.expose().is_empty() {
                return false;
            }
            tokens.refresh.clone()
        };
        let form = [("refresh_token", refresh.expose()), ("grant_type", "refresh_token"), ("client_id", CLIENT_ID)];
        let Ok(answer) = self.transport.post(Endpoint::Token, &[], &form).await else {
            tracing::warn!("Seedr token refresh failed");
            return false;
        };
        let Some(access) = answer.get("access_token").and_then(Value::as_str) else {
            tracing::warn!("Seedr token refresh failed");
            return false;
        };
        let refresh = answer.get("refresh_token").and_then(Value::as_str);
        let Ok(mut tokens) = self.tokens.lock() else { return false };
        tokens.access = Secret::new(access);
        if let Some(refresh) = refresh {
            tokens.refresh = Secret::new(refresh);
        }
        true
    }

    async fn api(&self, func: &str, form: &[(&str, &str)]) -> Result<Value, Failure> {
        let answer = self.call(func, form).await?;
        if answer.get("error").and_then(Value::as_str) == Some("expired_token") && self.refresh().await {
            return self.call(func, form).await;
        }
        Ok(answer)
    }

    async fn call(&self, func: &str, form: &[(&str, &str)]) -> Result<Value, Failure> {
        let access = {
            let Ok(tokens) = self.tokens.lock() else { return Err(Failure("Seedr request failed".into())) };
            tokens.access.clone()
        };
        let query = [("access_token", access.expose()), ("func", func)];
        self.transport.post(Endpoint::Resource, &query, form).await
    }

    pub(crate) async fn add_torrent(&self, link: &str) -> Result<Added, Failure> {
        let answer = self.api("add_torrent", &[("torrent_magnet", link), ("folder_id", "0")]).await?;
        if !answer.is_object() {
            return Err(Failure(format!("Seedr API returned invalid response: {answer}")));
        }
        let id = id_of(&answer);
        if answer.get("error").is_none()
            && answer.get("result") == Some(&Value::Bool(true))
            && let Some(id) = id
        {
            let title = answer.get("title").and_then(Value::as_str).unwrap_or_default().to_owned();
            return Ok(Added { id, title });
        }
        let raw = answer
            .get("error")
            .or_else(|| answer.get("result"))
            .or_else(|| answer.get("code"))
            .unwrap_or(&answer)
            .clone();
        let text = match &raw {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let lower = text.to_lowercase();
        if lower.contains("not_enough_space") || lower.contains("space") {
            let (max, used) = self.space().await?;
            let free = max.saturating_sub(used);
            return Err(Failure(format!(
                "Not enough space in Seedr account! (Free: {} / Total: {})",
                readable::size(free),
                readable::size(max)
            )));
        }
        if lower.contains("queue_full") {
            return Err(Failure("Seedr account download queue is full! Please clear existing downloads.".into()));
        }
        if lower.contains("invalid") {
            return Err(Failure("Invalid magnet link or torrent!".into()));
        }
        Err(Failure(format!("Seedr add torrent failed: {text}")))
    }

    pub(crate) async fn list(&self, id: &str) -> Result<Value, Failure> {
        self.api("list_contents", &[("content_type", "folder"), ("content_id", id)]).await
    }

    pub(crate) async fn space(&self) -> Result<(u64, u64), Failure> {
        let answer = self.list("0").await?;
        let size = |key: &str| match answer.get(key) {
            Some(Value::Number(number)) => number.as_u64().unwrap_or(0),
            Some(Value::String(text)) => text.trim().parse().unwrap_or(0),
            _ => 0,
        };
        Ok((size("space_max"), size("space_used")))
    }

    pub(crate) async fn fetch_file(&self, id: &str) -> Result<Secret, Failure> {
        let answer = self.api("fetch_file", &[("folder_file_id", id)]).await?;
        if let Value::String(url) = &answer {
            return Ok(Secret::new(url.clone()));
        }
        let url = answer.get("url").and_then(Value::as_str).filter(|url| !url.is_empty()).map(str::to_owned);
        match url {
            Some(url) if answer.get("error").is_none() && answer.get("result") != Some(&Value::Bool(false)) => {
                Ok(Secret::new(url))
            }
            _ => Err(Failure(format!("Seedr fetch_file failed: {answer}"))),
        }
    }

    pub(crate) async fn delete(&self, kind: &str, id: &str) -> Result<(), Failure> {
        let id = match id.parse::<i64>() {
            Ok(number) => Value::from(number),
            Err(_) => Value::from(id),
        };
        let delete_arr = json!([{ "type": kind, "id": id }]).to_string();
        self.api("delete", &[("delete_arr", delete_arr.as_str())]).await.map(|_| ())
    }
}

fn id_of(answer: &Value) -> Option<String> {
    ["torrent_id", "user_torrent_id"].into_iter().find_map(|key| match answer.get(key) {
        Some(Value::Number(number)) if number.as_f64() != Some(0.0) => Some(number.to_string()),
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    })
}

pub(crate) fn credentials(user: &dyn Settings, bot: &dyn Settings) -> Result<(String, String), TaskError> {
    let text = |settings: &dyn Settings, key: &str| match settings.get(key) {
        Some(OptionValue::Str(text)) => Some(text),
        _ => None,
    };
    let bot_email = text(bot, "SEEDR_EMAIL").unwrap_or_default();
    let bot_password = text(bot, "SEEDR_PASSWORD").unwrap_or_default();
    let email = text(user, "SEEDR_EMAIL").filter(|email| !email.is_empty()).unwrap_or_else(|| bot_email.clone());
    let password =
        text(user, "SEEDR_PASSWORD").filter(|password| !password.is_empty()).unwrap_or_else(|| bot_password.clone());
    if email.is_empty() || password.is_empty() || (email != bot_email && password == bot_password) {
        return Err(TaskError::failed(
            "tg_seedr.no_credentials",
            "Seedr credentials are not configured! Please set SEEDR_EMAIL and SEEDR_PASSWORD in /usetting or bot config.",
        ));
    }
    Ok((email, password))
}

#[cfg(test)]
mod tests;
