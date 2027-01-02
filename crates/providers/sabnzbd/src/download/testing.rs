//! A fake SABnzbd for tests. `Fake::start`, `requests`, `called`: run and inspect it; `State`: scripted queue, history
//! and files; `Form`, `login`: its login page, of version 5.2, of an older one, or refusing; `serve`: a tiny HTTP
//! server for NZB fetches.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

pub(crate) const KEY: &str = "k3y-abc123";

#[derive(Debug, Clone)]
pub(crate) struct Seen {
    pub path: String,
    pub form: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Added {
    pub nzb: Vec<u8>,
    pub name: String,
    pub cat: String,
    pub priority: i32,
    pub pp: u8,
    pub password: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) enum Form {
    #[default]
    Session,
    Basic,
    Refused,
}

#[derive(Debug, Default)]
pub(crate) struct State {
    pub form: Form,
    pub logins: u32,
    pub queue: Vec<Value>,
    pub history: Vec<Value>,
    pub files: Vec<Value>,
    pub servers: Vec<Value>,
    pub categories: Vec<Value>,
    pub added: Vec<Added>,
    pub requests: Vec<Seen>,
    count: u32,
}

#[derive(Debug)]
pub(crate) struct Fake {
    pub port: u16,
    pub state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fake {
    pub fn start() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let listener = TcpListener::from_std(listener).unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(connection(stream, Arc::clone(&shared)));
            }
        });
        Self { port, state, task }
    }

    pub fn requests(&self) -> Vec<Seen> {
        self.state.lock().unwrap().requests.clone()
    }

    pub async fn called(&self, part: &str) -> String {
        loop {
            if let Some(seen) = self.requests().into_iter().find(|seen| seen.form.contains(part)) {
                return seen.form;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

async fn connection(stream: TcpStream, state: Arc<Mutex<State>>) {
    let mut stream = BufReader::new(stream);
    let (mut line, mut head) = (String::new(), Vec::new());
    while stream.read_line(&mut line).await.unwrap_or(0) > 2 {
        head.push(line.trim_end().to_owned());
        line.clear();
    }
    let header = |name: &str| {
        head.iter().find_map(|h| {
            let (k, v) = h.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
        })
    };
    let length = header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut body = vec![0; length];
    if stream.read_exact(&mut body).await.is_err() {
        return;
    }
    let target = head.first().and_then(|l| l.split(' ').nth(1)).unwrap_or_default().to_owned();
    if target == "/nzb/login" {
        let cookie = header("cookie").unwrap_or_default();
        let head = login(&mut state.lock().unwrap(), &String::from_utf8_lossy(&body), &cookie);
        let _ = stream.get_mut().write_all(head.as_bytes()).await;
        return;
    }
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let (fields, nzb) = if body.is_empty() {
        (pairs(query), None)
    } else {
        let boundary = header("content-type").and_then(|v| v.split("boundary=").nth(1).map(str::to_owned));
        let mut fields = Vec::new();
        let mut nzb = None;
        for (name, value) in multipart(&body, boundary.as_deref().unwrap_or_default()) {
            if name == "name" {
                nzb = Some(value);
            } else {
                fields.push((name, String::from_utf8_lossy(&value).into_owned()));
            }
        }
        (fields, nzb)
    };
    let form = fields.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let seen = Seen { path: path.to_owned(), form };
    let text = answer(&mut state.lock().unwrap(), seen, &fields, nzb);
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", text.len());
    let _ = stream.get_mut().write_all(format!("{head}{text}").as_bytes()).await;
}

fn login(state: &mut State, body: &str, cookie: &str) -> String {
    let set = match state.form {
        _ if state.form == Form::Refused || body != format!("username=admin&password={KEY}") => {
            return "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nlogin".to_owned();
        }
        Form::Session if cookie != format!("sabnzbd_user=s{}", state.logins) => {
            state.logins += 1;
            format!("Set-Cookie: sabnzbd_user=s{}; HttpOnly; Path=/\r\n", state.logins)
        }
        _ => String::new(),
    };
    format!(
        "HTTP/1.1 303 See Other\r\nLocation: /nzb/\r\n{set}Set-Cookie: sabnzbd_flash=x; Path=/\r\n\
         Content-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

fn pairs(query: &str) -> Vec<(String, String)> {
    query.split('&').filter_map(|pair| pair.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned()))).collect()
}

fn multipart(body: &[u8], boundary: &str) -> Vec<(String, Vec<u8>)> {
    let sep = format!("--{boundary}").into_bytes();
    let mut parts = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.windows(sep.len()).position(|w| w == sep.as_slice()) {
        let (chunk, tail) = rest.split_at(at);
        if !chunk.is_empty() {
            parts.push(part(chunk));
        }
        rest = &tail[sep.len()..];
    }
    parts
}

fn part(mut chunk: &[u8]) -> (String, Vec<u8>) {
    chunk = chunk.strip_prefix(b"\r\n").unwrap_or(chunk);
    let head = chunk.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(0);
    let name = String::from_utf8_lossy(&chunk[..head])
        .split("name=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap_or_default()
        .to_owned();
    let value = &chunk[(head + 4).min(chunk.len())..];
    (name, value.strip_suffix(b"\r\n").unwrap_or(value).to_vec())
}

fn answer(state: &mut State, seen: Seen, fields: &[(String, String)], nzb: Option<Vec<u8>>) -> String {
    let field = |name: &str| fields.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v);
    state.requests.push(seen.clone());
    if seen.path != "/nzb/api" {
        return String::new();
    }
    if field("apikey") != KEY {
        return json!({"status": false, "error": "API Key Incorrect"}).to_string();
    }
    let (mode, section, value) = (field("mode"), field("section"), field("value"));
    match mode {
        "version" => json!({"version": "4.3.2"}).to_string(),
        "addfile" => {
            state.count += 1;
            state.added.push(Added {
                nzb: nzb.unwrap_or_default(),
                name: field("nzbname").to_owned(),
                cat: field("cat").to_owned(),
                priority: field("priority").parse().unwrap_or(0),
                pp: field("pp").parse().unwrap_or(0),
                password: field("password").to_owned(),
            });
            json!({"status": true, "nzo_ids": [format!("SABnzbd_nzo_{}", state.count)]}).to_string()
        }
        "queue" => match field("name") {
            "pause" => {
                mark(&mut state.queue, value, "Paused");
                json!({"status": true}).to_string()
            }
            "resume" => {
                mark(&mut state.queue, value, "Downloading");
                json!({"status": true}).to_string()
            }
            "delete" => {
                state.queue.retain(|slot| slot["nzo_id"].as_str() != Some(value));
                json!({"status": true}).to_string()
            }
            "delete_nzf" => {
                let gone: Vec<&str> = field("value2").split(',').collect();
                state.files.retain(|file| !gone.contains(&file["nzf_id"].as_str().unwrap_or("")));
                json!({"status": true}).to_string()
            }
            _ => json!({"queue": {"slots": picked(&state.queue, field("nzo_ids"))}}).to_string(),
        },
        "fullstatus" => json!({"status": {"servers": state.servers}}).to_string(),
        "history" => {
            if field("name") == "delete" {
                state.history.retain(|slot| slot["nzo_id"].as_str() != Some(value));
                json!({"status": true}).to_string()
            } else {
                json!({"history": {"slots": picked(&state.history, field("nzo_ids"))}}).to_string()
            }
        }
        "get_config" => match section {
            "servers" => json!({"config": {"servers": state.servers}}).to_string(),
            "categories" => json!({"config": {"categories": state.categories}}).to_string(),
            "misc" => json!({"config": {"misc": {"bandwidth_max": "125M", "api_key": KEY}}}).to_string(),
            _ => json!({"config": {}}).to_string(),
        },
        "set_config" => {
            let mut entry = serde_json::Map::new();
            for (name, value) in fields {
                if !matches!(name.as_str(), "mode" | "section" | "apikey" | "output") {
                    entry.insert(name.clone(), json!(value));
                }
            }
            match section {
                "servers" => upsert(&mut state.servers, entry),
                "categories" => upsert(&mut state.categories, entry),
                _ => {}
            }
            json!({"status": true}).to_string()
        }
        "del_config" => {
            let keyword = field("keyword");
            match section {
                "servers" => state.servers.retain(|server| server["name"].as_str() != Some(keyword)),
                "categories" => state.categories.retain(|category| category["name"].as_str() != Some(keyword)),
                _ => {}
            }
            json!({"status": true}).to_string()
        }
        "set_config_default" => json!({"status": true}).to_string(),
        "pause" | "resume" => json!({"status": true}).to_string(),
        "get_files" => json!({"files": state.files}).to_string(),
        _ => json!({"status": false, "error": "no such mode"}).to_string(),
    }
}

fn mark(slots: &mut [Value], id: &str, status: &str) {
    for slot in slots {
        if slot["nzo_id"].as_str() == Some(id) {
            slot["status"] = json!(status);
        }
    }
}

fn picked(slots: &[Value], want: &str) -> Vec<Value> {
    let want: Vec<&str> = want.split(',').filter(|id| !id.is_empty()).collect();
    slots
        .iter()
        .filter(|slot| want.is_empty() || want.contains(&slot["nzo_id"].as_str().unwrap_or("")))
        .cloned()
        .collect()
}

pub(crate) fn serve(status: u16, content_type: &str, body: &[u8]) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let listener = TcpListener::from_std(listener).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let shared = Arc::clone(&seen);
    let (body, status, content_type) = (body.to_vec(), status.to_owned(), content_type.to_owned());
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (seen, body) = (Arc::clone(&shared), body.clone());
            let content_type = content_type.clone();
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                let (mut line, mut head) = (String::new(), Vec::new());
                while stream.read_line(&mut line).await.unwrap_or(0) > 2 {
                    head.push(line.trim_end().to_owned());
                    line.clear();
                }
                if let Some(request) = head.first() {
                    seen.lock().unwrap().push(request.clone());
                }
                let text = match status {
                    200 => "OK",
                    404 => "Not Found",
                    500 => "Internal Server Error",
                    _ => "Status",
                };
                let head = format!(
                    "HTTP/1.1 {status} {text}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.get_mut().write_all(head.as_bytes()).await;
                let _ = stream.get_mut().write_all(&body).await;
            });
        }
    });
    (port, seen)
}

fn upsert(list: &mut Vec<Value>, entry: serde_json::Map<String, Value>) {
    let name = entry.get("name").cloned().unwrap_or_default();
    match list.iter().position(|slot| slot["name"] == name) {
        Some(at) => list[at] = Value::Object(entry),
        None => list.push(Value::Object(entry)),
    }
}
