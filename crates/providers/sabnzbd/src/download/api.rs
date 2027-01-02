//! SABnzbd's API client; the API key never reaches errors, `Debug` output or traces. `Api`: version, servers, misc
//! config, categories, `add_file`, queue, history, pause and resume, deletions, files, `blocked`: the error when every
//! server is switched off; `login`: the web page's cookie from the login form, which takes the last one as long as it
//! holds, and none from a version before 5.2, where `basic` is enough; `lenient`, `whole`: numbers sent as text.

use std::fmt;
use std::net::{Ipv4Addr, SocketAddr};

use base64::Engine as _;
use rmlx_net::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, HeaderValue, SET_COOKIE};
use rmlx_net::{Client, Method, Request, Url};
use rmlx_types::Secret;
use serde::Deserialize;
use serde_json::Value;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ApiError {
    #[error("SABnzbd is unreachable: {0}")]
    Transport(String),
    #[error("SABnzbd answered {status}: {text}")]
    Status { status: u16, text: String },
    #[error("SABnzbd's answer is not valid JSON: {0}")]
    Json(String),
    #[error("SABnzbd refused the call: {0}")]
    Refused(String),
}

fn transport(error: impl std::fmt::Display) -> ApiError {
    ApiError::Transport(error.to_string())
}

#[derive(Debug)]
pub(crate) struct Add {
    pub nzb: Vec<u8>,
    pub name: String,
    pub password: String,
    pub category: String,
    pub priority: i32,
    pub pp: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct Slot {
    #[serde(rename = "nzo_id")]
    pub id: String,
    #[serde(rename = "filename")]
    pub name: String,
    pub status: String,
    #[serde(deserialize_with = "lenient")]
    pub mb: f64,
    #[serde(deserialize_with = "lenient")]
    pub mbleft: f64,
    pub timeleft: String,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct Done {
    #[serde(rename = "nzo_id")]
    pub id: String,
    pub status: String,
    pub fail_message: String,
    pub action_line: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct NzbFile {
    #[serde(rename = "nzf_id")]
    pub id: String,
    #[serde(rename = "filename")]
    pub name: String,
    #[serde(deserialize_with = "whole")]
    pub bytes: u64,
}

fn lenient<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Number(number) => number.as_f64().unwrap_or(0.0),
        Value::String(text) => text.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    })
}

fn whole<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Number(number) => number.as_u64().unwrap_or(0),
        Value::String(text) => text.trim().parse::<f64>().map_or(0, |bytes| bytes as u64),
        _ => 0,
    })
}

const BOUNDARY: &str = "rmlx-sabnzbd-9f3a2c";

pub(crate) struct Api {
    http: Client,
    base: Url,
    key: Secret,
    cookie: tokio::sync::Mutex<Option<Secret>>,
}

impl fmt::Debug for Api {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Api").field("port", &self.base.port()).finish_non_exhaustive()
    }
}

impl Api {
    pub(crate) fn new(port: u16, key: &Secret) -> Result<Self, ApiError> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let http = Client::trusted(addr).map_err(transport)?;
        let base = Url::parse(&format!("http://{addr}/nzb/api")).map_err(transport)?;
        Ok(Self { http, base, key: key.clone(), cookie: tokio::sync::Mutex::default() })
    }

    pub(crate) fn addr(&self) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, self.base.port().unwrap_or_default()))
    }

    pub(crate) fn key(&self) -> &Secret {
        &self.key
    }

    pub(crate) fn basic(&self) -> Secret {
        let login = format!("admin:{}", self.key.expose());
        Secret::new(format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(login)))
    }

    pub(crate) async fn login(&self) -> Result<Option<Secret>, ApiError> {
        let mut cookie = self.cookie.lock().await;
        let mut request = Request::new(Method::POST, self.base.join("login").map_err(transport)?);
        let headers = request.headers_mut();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/x-www-form-urlencoded"));
        let basic = self.basic();
        for (name, secret) in [(AUTHORIZATION, Some(&basic)), (COOKIE, cookie.as_ref())] {
            if let Some(secret) = secret {
                headers.insert(name, HeaderValue::from_str(secret.expose()).map_err(transport)?);
            }
        }
        *request.body_mut() = Some(format!("username=admin&password={}", self.key.expose()).into());
        let http = Client::trusted_no_follow(self.addr()).map_err(transport)?;
        let answer = http.execute(request).await.map_err(transport)?;
        if !answer.status().is_redirection() {
            return Err(ApiError::Refused("the login to its web page failed".into()));
        }
        let set = answer.headers().get_all(SET_COOKIE).iter().filter_map(|value| value.to_str().ok());
        if let Some(fresh) = set.filter_map(|value| value.split(';').next()).find(|v| v.starts_with("sabnzbd_user=")) {
            *cookie = Some(Secret::new(fresh));
        }
        Ok(cookie.clone())
    }

    pub(crate) async fn version(&self) -> Result<String, ApiError> {
        let answer = self.call(&[("mode", "version")]).await?;
        answer["version"].as_str().map(str::to_owned).ok_or_else(|| ApiError::Json("no version".into()))
    }

    pub(crate) async fn servers(&self) -> Result<Vec<String>, ApiError> {
        let answer = self.call(&[("mode", "get_config"), ("section", "servers")]).await?;
        let servers = answer["config"]["servers"].as_array().map_or(&[] as &[Value], |servers| servers.as_slice());
        Ok(servers.iter().filter_map(|s| s["name"].as_str().map(str::to_owned)).collect())
    }

    pub(crate) async fn blocked(&self) -> Result<Option<String>, ApiError> {
        let answer = self.call(&[("mode", "fullstatus"), ("skip_dashboard", "1")]).await?;
        let servers = answer["status"]["servers"].as_array().map_or(&[] as &[Value], |servers| servers.as_slice());
        if servers.iter().any(|server| server["serveractive"] != Value::Bool(false)) {
            return Ok(None);
        }
        Ok(servers.iter().find_map(|s| s["servererror"].as_str().filter(|e| !e.is_empty()).map(str::to_owned)))
    }

    pub(crate) async fn set_server(&self, fields: &[(String, String)]) -> Result<(), ApiError> {
        let mut params: Vec<(&str, &str)> = vec![("mode", "set_config"), ("section", "servers")];
        params.extend(fields.iter().map(|(name, value)| (name.as_str(), value.as_str())));
        self.call(&params).await.map(drop)
    }

    pub(crate) async fn delete_server(&self, name: &str) -> Result<(), ApiError> {
        self.call(&[("mode", "del_config"), ("section", "servers"), ("keyword", name)]).await.map(drop)
    }

    pub(crate) async fn misc(&self) -> Result<Vec<(String, String)>, ApiError> {
        let answer = self.call(&[("mode", "get_config"), ("section", "misc")]).await?;
        Ok(answer["config"]["misc"]
            .as_object()
            .map_or(Vec::new(), |misc| misc.iter().map(|(key, value)| (key.clone(), text(value))).collect()))
    }

    pub(crate) async fn set_misc(&self, key: &str, value: &str) -> Result<(), ApiError> {
        self.call(&[("mode", "set_config"), ("section", "misc"), ("keyword", key), ("value", value)]).await.map(drop)
    }

    pub(crate) async fn reset_misc(&self, keys: &[String]) -> Result<(), ApiError> {
        let mut params: Vec<(&str, &str)> = vec![("mode", "set_config_default")];
        params.extend(keys.iter().map(|key| ("keyword", key.as_str())));
        self.call(&params).await.map(drop)
    }

    pub(crate) async fn create_category(&self, name: &str, dir: &str) -> Result<(), ApiError> {
        self.call(&[("mode", "set_config"), ("section", "categories"), ("name", name), ("dir", dir)]).await.map(drop)
    }

    pub(crate) async fn delete_category(&self, name: &str) -> Result<(), ApiError> {
        self.call(&[("mode", "del_config"), ("section", "categories"), ("keyword", name)]).await.map(drop)
    }

    pub(crate) async fn add_file(&self, add: &Add) -> Result<String, ApiError> {
        let mut fields: Vec<(&str, String)> = vec![
            ("apikey", self.key.expose().to_owned()),
            ("output", "json".into()),
            ("mode", "addfile".into()),
            ("nzbname", add.name.clone()),
        ];
        if !add.password.is_empty() {
            fields.push(("password", add.password.clone()));
        }
        fields.push(("cat", add.category.clone()));
        fields.push(("priority", add.priority.to_string()));
        fields.push(("pp", add.pp.to_string()));
        let mut body = Vec::new();
        for (name, value) in &fields {
            body.extend(
                format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").bytes(),
            );
        }
        body.extend(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"name\"; filename=\"task.nzb\"\r\n\
             Content-Type: application/x-nzb\r\n\r\n"
            )
            .bytes(),
        );
        body.extend_from_slice(&add.nzb);
        body.extend(format!("\r\n--{BOUNDARY}--\r\n").bytes());
        let mut request = Request::new(Method::POST, self.base.clone());
        let kind = format!("multipart/form-data; boundary={BOUNDARY}");
        request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_str(&kind).map_err(transport)?);
        *request.body_mut() = Some(body.into());
        let answer = self.send(request).await?;
        answer["nzo_ids"]
            .as_array()
            .and_then(|ids| ids.first())
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| ApiError::Refused("no job id in the answer".into()))
    }

    pub(crate) async fn queue(&self, id: Option<&str>) -> Result<Vec<Slot>, ApiError> {
        let answer = self.call(&listing("queue", id)).await?;
        Ok(parse(slots(&answer, "queue")))
    }

    pub(crate) async fn history(&self, id: Option<&str>) -> Result<Vec<Done>, ApiError> {
        let answer = self.call(&listing("history", id)).await?;
        Ok(parse(slots(&answer, "history")))
    }

    pub(crate) async fn pause(&self, id: &str) -> Result<(), ApiError> {
        self.call(&[("mode", "queue"), ("name", "pause"), ("value", id)]).await.map(drop)
    }

    pub(crate) async fn resume(&self, id: &str) -> Result<(), ApiError> {
        self.call(&[("mode", "queue"), ("name", "resume"), ("value", id)]).await.map(drop)
    }

    pub(crate) async fn pause_all(&self) -> Result<(), ApiError> {
        self.call(&[("mode", "pause")]).await.map(drop)
    }

    pub(crate) async fn resume_all(&self) -> Result<(), ApiError> {
        self.call(&[("mode", "resume")]).await.map(drop)
    }

    pub(crate) async fn delete_job(&self, id: &str, files: bool) -> Result<bool, ApiError> {
        let params = [("mode", "queue"), ("name", "delete"), ("value", id), ("del_files", on(files))];
        let answer = self.call(&params).await?;
        Ok(answer["status"] == Value::Bool(true))
    }

    pub(crate) async fn delete_history(&self, id: &str, files: bool) -> Result<bool, ApiError> {
        let params =
            [("mode", "history"), ("name", "delete"), ("value", id), ("archive", "0"), ("del_files", on(files))];
        let answer = self.call(&params).await?;
        Ok(answer["status"] == Value::Bool(true))
    }

    pub(crate) async fn files(&self, id: &str) -> Result<Vec<NzbFile>, ApiError> {
        let answer = self.call(&[("mode", "get_files"), ("value", id)]).await?;
        let files = answer["files"].as_array().map_or(&[] as &[Value], |files| files.as_slice());
        Ok(parse(files))
    }

    pub(crate) async fn remove_files(&self, id: &str, nzf_ids: &[String]) -> Result<(), ApiError> {
        self.call(&[("mode", "queue"), ("name", "delete_nzf"), ("value", id), ("value2", &nzf_ids.join(","))])
            .await
            .map(drop)
    }

    async fn call(&self, params: &[(&str, &str)]) -> Result<Value, ApiError> {
        let mut url = self.base.clone();
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("apikey", self.key.expose());
            query.append_pair("output", "json");
            for (name, value) in params {
                query.append_pair(name, value);
            }
        }
        self.send(Request::new(Method::GET, url)).await
    }

    async fn send(&self, request: Request) -> Result<Value, ApiError> {
        let response = self.http.execute(request).await.map_err(transport)?;
        let status = response.status();
        let text = response.text().await.map_err(|e| transport(e.without_url()))?;
        if !status.is_success() {
            return Err(ApiError::Status { status: status.as_u16(), text });
        }
        let answer: Value = serde_json::from_str(&text).map_err(|e| ApiError::Json(e.to_string()))?;
        if answer["status"] == Value::Bool(false) {
            let error = answer["error"].as_str().unwrap_or("no error given");
            return Err(ApiError::Refused(error.to_owned()));
        }
        Ok(answer)
    }
}

fn listing<'a>(mode: &'a str, id: Option<&'a str>) -> Vec<(&'a str, &'a str)> {
    let mut params = vec![("mode", mode)];
    if let Some(id) = id {
        params.push(("nzo_ids", id));
    }
    params
}

fn slots<'a>(answer: &'a Value, node: &str) -> &'a [Value] {
    answer[node]["slots"].as_array().map_or(&[] as &[Value], |slots| slots.as_slice())
}

fn parse<T: serde::de::DeserializeOwned>(slots: &[Value]) -> Vec<T> {
    slots.iter().filter_map(|slot| T::deserialize(slot).ok()).collect()
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn on(files: bool) -> &'static str {
    if files { "1" } else { "0" }
}
