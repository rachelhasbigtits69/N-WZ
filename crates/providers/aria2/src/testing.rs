//! Fake aria2 daemon for tests, JSON-RPC and WebSocket. `Fake::start`, `moving`: run it; `set`, `prepare`, `status`,
//! `added`, `requests`, `push`, `listening`: drive and inspect it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::SinkExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

pub(crate) const SECRET: &str = "s3cret";

#[derive(Debug, Default)]
pub(crate) struct State {
    pub downloads: HashMap<String, Value>,
    pub requests: Vec<Value>,
    added: u32,
    seen: u32,
    prepared: Option<Value>,
    moves: bool,
}

#[derive(Debug)]
pub(crate) struct Fake {
    pub port: u16,
    pub state: Arc<Mutex<State>>,
    push: broadcast::Sender<String>,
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
        let (push, _) = broadcast::channel(16);
        let (shared, pushes) = (Arc::clone(&state), push.clone());
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(connection(stream, Arc::clone(&shared), pushes.clone()));
            }
        });
        Self { port, state, push, task }
    }

    pub fn moving() -> Self {
        let fake = Self::start();
        fake.state.lock().unwrap().moves = true;
        fake
    }

    pub fn set(&self, gid: &str, status: Value) {
        let mut status = status;
        status["gid"] = json!(gid);
        self.state.lock().unwrap().downloads.insert(gid.into(), status);
    }

    pub fn prepare(&self, status: Value) {
        self.state.lock().unwrap().prepared = Some(status);
    }

    pub fn status(&self, gid: &str) -> String {
        let state = self.state.lock().unwrap();
        state.downloads.get(gid).and_then(|d| d["status"].as_str()).unwrap_or_default().to_owned()
    }

    pub async fn added(&self) -> String {
        loop {
            {
                let mut state = self.state.lock().unwrap();
                if state.added > state.seen {
                    state.seen += 1;
                    return format!("g{}", state.seen);
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    pub fn requests(&self) -> Vec<Value> {
        self.state.lock().unwrap().requests.clone()
    }

    pub fn push(&self, method: &str, gid: &str) {
        let text = json!({"jsonrpc": "2.0", "method": format!("aria2.{method}"), "params": [{"gid": gid}]});
        let _ = self.push.send(text.to_string());
    }

    pub async fn listening(&self) {
        while self.push.receiver_count() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

async fn connection(stream: TcpStream, state: Arc<Mutex<State>>, pushes: broadcast::Sender<String>) {
    let mut head = [0; 2048];
    let n = loop {
        let n = stream.peek(&mut head).await.unwrap_or(0);
        if n == 0 || head[..n].windows(4).any(|w| w == b"\r\n\r\n") {
            break n;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    };
    if String::from_utf8_lossy(&head[..n]).to_ascii_lowercase().contains("upgrade: websocket") {
        websocket(stream, pushes).await;
    } else {
        http(stream, &state).await;
    }
}

async fn websocket(stream: TcpStream, pushes: broadcast::Sender<String>) {
    let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else { return };
    let mut pushes = pushes.subscribe();
    while let Ok(text) = pushes.recv().await {
        if socket.send(Message::text(text)).await.is_err() {
            return;
        }
    }
}

async fn http(stream: TcpStream, state: &Mutex<State>) {
    let mut stream = BufReader::new(stream);
    let (mut line, mut length) = (String::new(), 0);
    while stream.read_line(&mut line).await.unwrap_or(0) > 2 {
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse().unwrap_or(0);
        }
        line.clear();
    }
    let mut body = vec![0; length];
    if stream.read_exact(&mut body).await.is_err() {
        return;
    }
    let request: Value = serde_json::from_slice(&body).unwrap_or_default();
    let answer = {
        let mut state = state.lock().unwrap();
        let state = &mut *state;
        state.requests.push(request.clone());
        let method = request["method"].as_str().unwrap_or_default();
        let params = request["params"].as_array().cloned().unwrap_or_default();
        if method == "system.multicall" {
            let calls = params.first().and_then(Value::as_array).cloned().unwrap_or_default();
            let results: Vec<Value> = calls
                .iter()
                .map(|c| match answer(state, c["methodName"].as_str().unwrap_or_default(), c["params"].as_array()) {
                    Ok(v) => json!([v]),
                    Err(fault) => fault,
                })
                .collect();
            json!({"jsonrpc": "2.0", "id": request["id"], "result": results})
        } else {
            match answer(state, method, Some(&params)) {
                Ok(v) => json!({"jsonrpc": "2.0", "id": request["id"], "result": v}),
                Err(fault) => json!({"jsonrpc": "2.0", "id": request["id"], "error": fault}),
            }
        }
    };
    let body = answer.to_string();
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = stream.get_mut().write_all(format!("{head}{body}").as_bytes()).await;
}

fn answer(state: &mut State, method: &str, params: Option<&Vec<Value>>) -> Result<Value, Value> {
    let params = params.cloned().unwrap_or_default();
    if params.first().and_then(Value::as_str) != Some(&format!("token:{SECRET}")) {
        return Err(json!({"code": 1, "message": "Unauthorized"}));
    }
    let gid = params.get(1).and_then(Value::as_str).unwrap_or_default().to_owned();
    let missing = || json!({"code": 1, "message": format!("GID {gid} is not found")});
    match method {
        "aria2.tellStatus" => {
            let download = state.downloads.get_mut(&gid).ok_or_else(missing)?;
            if state.moves {
                step(download);
            }
            Ok(download.clone())
        }
        "aria2.getVersion" => Ok(json!({"version": "1.37.0"})),
        "aria2.addUri" | "aria2.addTorrent" => {
            if params.get(1).is_some_and(|uris| uris.to_string().contains("refuse")) {
                return Err(json!({"code": 1, "message": "No URI to download."}));
            }
            let options = params.last().cloned().unwrap_or_default();
            state.added += 1;
            let gid = format!("g{}", state.added);
            let status = if options["pause"] == "true" { "paused" } else { "active" };
            let made = state.moves.then(|| torrent(status, &options["dir"]));
            let mut download = state.prepared.take().or(made).unwrap_or_else(|| {
                let magnet =
                    method == "aria2.addUri" && params[1][0].as_str().is_some_and(|u| u.starts_with("magnet:"));
                let files =
                    if magnet { json!([{"index": "1", "path": "[METADATA]x", "length": "0"}]) } else { json!([]) };
                json!({"status": status, "dir": options["dir"], "files": files})
            });
            download["gid"] = json!(gid);
            state.downloads.insert(gid.clone(), download);
            Ok(json!(gid))
        }
        "aria2.unpause" => set(state, &gid, "active").ok_or_else(missing),
        "aria2.forcePause" => set(state, &gid, "paused").ok_or_else(missing),
        "aria2.forceRemove" => match state.downloads.get(&gid).map(|d| d["status"].clone()) {
            Some(status) if ["active", "paused", "waiting"].iter().any(|s| status == *s) => {
                set(state, &gid, "removed").ok_or_else(missing)
            }
            _ => Err(json!({"code": 1, "message": format!("Active Download not found for GID#{gid}")})),
        },
        "aria2.removeDownloadResult" => state.downloads.remove(&gid).map(|_| json!("OK")).ok_or_else(missing),
        "aria2.changeOption" => {
            if let (Some(download), Some(list)) = (state.downloads.get_mut(&gid), params[2]["select-file"].as_str()) {
                for file in download["files"].as_array_mut().into_iter().flatten() {
                    file["selected"] = json!(list.split(',').any(|i| file["index"] == i).to_string());
                }
            }
            Ok(json!("OK"))
        }
        "aria2.changeGlobalOption" => Ok(json!("OK")),
        "aria2.tellActive" => Ok(listed(state, &["active"])),
        "aria2.tellWaiting" => Ok(listed(state, &["waiting", "paused"])),
        "aria2.getGlobalOption" => Ok(json!({"max-download-limit": "0", "split": "5"})),
        _ => Err(json!({"code": 1, "message": format!("No such method: {method}")})),
    }
}

fn listed(state: &State, statuses: &[&str]) -> Value {
    Value::Array(state.downloads.values().filter(|d| statuses.iter().any(|s| d["status"] == *s)).cloned().collect())
}

fn set(state: &mut State, gid: &str, status: &str) -> Option<Value> {
    state.downloads.get_mut(gid)?["status"] = json!(status);
    Some(json!(gid))
}

const PIECE: u64 = 1024;
const PIECES: u64 = 3;

fn torrent(status: &str, dir: &Value) -> Value {
    let dir = dir.as_str().unwrap_or_default();
    let files: Vec<Value> = ["a", "b", "c"]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            json!({"index": (i + 1).to_string(), "path": format!("{dir}/Fake/{name}.bin"),
                "length": (PIECE * PIECES).to_string(), "completedLength": "0", "selected": "true"})
        })
        .collect();
    json!({"status": status, "seeder": "false", "dir": dir, "bittorrent": {"info": {"name": "Fake"}}, "files": files,
        "totalLength": "0", "completedLength": "0"})
}

fn number(value: &Value) -> u64 {
    value.as_str().and_then(|n| n.parse().ok()).unwrap_or(0)
}

fn step(download: &mut Value) {
    if download["status"] != "active" || download["seeder"] == "true" {
        return;
    }
    let Some(files) = download["files"].as_array_mut() else { return };
    let mut selected: Vec<&mut Value> = files.iter_mut().filter(|f| f["selected"] == "true").collect();
    let total: u64 = selected.iter().map(|f| number(&f["length"])).sum();
    let mut done: u64 = selected.iter().map(|f| number(&f["completedLength"])).sum();
    let next = selected.iter_mut().find(|f| number(&f["completedLength"]) < number(&f["length"]));
    let failed = match next {
        Some(file) => append(file["path"].as_str().unwrap_or_default()).map_or_else(Some, |()| {
            file["completedLength"] = json!((number(&file["completedLength"]) + PIECE).to_string());
            done += PIECE;
            None
        }),
        None => {
            download["seeder"] = json!("true");
            None
        }
    };
    if let Some(error) = failed {
        download["status"] = json!("error");
        download["errorMessage"] = json!(error.to_string());
    }
    download["totalLength"] = json!(total.to_string());
    download["completedLength"] = json!(done.to_string());
}

fn append(path: &str) -> std::io::Result<()> {
    use std::io::Write;
    let path = std::path::Path::new(path);
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    std::fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(&[7; PIECE as usize])
}
