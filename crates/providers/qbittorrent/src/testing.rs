//! A fake qBittorrent WebUI for tests. `Fake::start`, `moving` (writes file pieces on each poll); `expire`, `prepare`,
//! `set`, `files`, `found`: script it; `requests`, `listed`, `called`: inspect it; `field`: reads a form field.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

pub(crate) const PASSWORD: &str = "s3cret";

#[derive(Debug, Clone)]
pub(crate) struct Seen {
    pub path: String,
    pub form: String,
    pub cookie: Option<String>,
    pub referer: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct State {
    pub torrents: Vec<Value>,
    pub files: HashMap<String, Value>,
    pub plugins: Vec<Value>,
    pub results: Vec<Value>,
    pub requests: Vec<Seen>,
    logins: u32,
    added: u32,
    prepared: Option<Value>,
    moves: bool,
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

    pub fn moving() -> Self {
        let fake = Self::start();
        fake.state.lock().unwrap().moves = true;
        fake
    }

    pub fn expire(&self) {
        self.state.lock().unwrap().logins += 1;
    }

    pub fn prepare(&self, torrent: Value) {
        self.state.lock().unwrap().prepared = Some(torrent);
    }

    pub fn set(&self, hash: &str, fields: Value) {
        let mut state = self.state.lock().unwrap();
        if let Some(torrent) = state.torrents.iter_mut().find(|t| t["hash"] == hash) {
            for (k, v) in fields.as_object().unwrap() {
                torrent[k] = v.clone();
            }
        }
    }

    pub fn files(&self, hash: &str, files: Value) {
        self.state.lock().unwrap().files.insert(hash.into(), files);
    }

    pub fn found(&self, results: Vec<Value>) {
        self.state.lock().unwrap().results = results;
    }

    pub fn requests(&self) -> Vec<Seen> {
        self.state.lock().unwrap().requests.clone()
    }

    pub fn listed(&self) -> Vec<Value> {
        self.state.lock().unwrap().torrents.clone()
    }

    pub async fn called(&self, path: &str) -> String {
        loop {
            if let Some(seen) = self.requests().into_iter().rev().find(|r| r.path.ends_with(path)) {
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
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let form = if body.is_empty() { query.to_owned() } else { String::from_utf8_lossy(&body).into_owned() };
    let seen = Seen { path: path.to_owned(), form, cookie: header("cookie"), referer: header("referer") };
    let (status, cookie, text) = answer(&mut state.lock().unwrap(), seen);
    let cookie = cookie.map(|c| format!("Set-Cookie: {c}; HttpOnly; path=/\r\n")).unwrap_or_default();
    let head = format!("HTTP/1.1 {status}\r\n{cookie}Content-Length: {}\r\nConnection: close\r\n\r\n", text.len());
    let _ = stream.get_mut().write_all(format!("{head}{text}").as_bytes()).await;
}

fn field(form: &str, name: &str) -> Option<String> {
    if let Some(at) = form.find(&format!("name=\"{name}\"\r\n\r\n")) {
        let rest = &form[at + name.len() + 11..];
        return rest.split("\r\n").next().map(str::to_owned);
    }
    url::form_urlencoded::parse(form.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

fn answer(state: &mut State, seen: Seen) -> (&'static str, Option<String>, String) {
    let ok = |text: &str| ("200 OK", None, text.to_owned());
    let path = seen.path.trim_start_matches("/api/v2/").to_owned();
    let form = seen.form.clone();
    let valid = format!("SID=c{}", state.logins);
    state.requests.push(seen.clone());
    if path == "auth/login" {
        return if field(&form, "password").as_deref() == Some(PASSWORD) {
            ("204 No Content", Some(valid), String::new())
        } else {
            ok("Fails.")
        };
    }
    if seen.cookie.as_deref() != Some(valid.as_str()) {
        return ("403 Forbidden", None, "Forbidden".into());
    }
    let hash = field(&form, "hash").or_else(|| field(&form, "hashes")).unwrap_or_default();
    let mut set_state = |to: fn(&str) -> &'static str| {
        for torrent in state.torrents.iter_mut().filter(|t| t["hash"] == hash.as_str()) {
            let now = torrent["state"].as_str().unwrap_or_default().to_owned();
            torrent["state"] = json!(to(&now));
        }
    };
    match path.as_str() {
        "app/webapiVersion" => ok("2.11.2"),
        "app/version" => ok("v5.0.0"),
        "torrents/add" => {
            if field(&form, "urls").is_some_and(|u| u.contains("dup")) {
                return ("409 Conflict", None, "Conflict".into());
            }
            state.added += 1;
            let stopped = field(&form, "stopped").as_deref() == Some("true");
            let hash = format!("h{}", state.added);
            let mut torrent = state.prepared.take().unwrap_or_else(|| json!({"state": "metaDL"}));
            if state.moves {
                let savepath = field(&form, "savepath").unwrap_or_default();
                torrent = json!({"state": "downloading", "name": "Fake", "save_path": savepath});
                let files = ["a", "b", "c"].iter().enumerate();
                let files: Vec<Value> = files
                    .map(|(i, n)| json!({"index": i, "name": format!("Fake/{n}.bin"), "size": PIECE * PIECES, "priority": 1, "done": 0}))
                    .collect();
                state.files.insert(hash.clone(), json!(files));
            }
            if stopped {
                torrent["state"] = json!("stoppedDL");
            }
            torrent["hash"] = json!(hash);
            torrent["tags"] = json!(field(&form, "tags").unwrap_or_default());
            state.torrents.push(torrent);
            ok("Ok.")
        }
        "torrents/info" => {
            if state.moves {
                for torrent in &mut state.torrents {
                    let files = state.files.get_mut(torrent["hash"].as_str().unwrap_or_default());
                    step(torrent, files.and_then(Value::as_array_mut).map(Vec::as_mut_slice).unwrap_or_default());
                }
            }
            ok(&Value::Array(state.torrents.clone()).to_string())
        }
        "torrents/files" => ok(&state.files.get(&hash).cloned().unwrap_or_else(|| json!([])).to_string()),
        "torrents/start" => {
            set_state(|s| if s == "stoppedDL" { "downloading" } else { "stalledUP" });
            ok("")
        }
        "torrents/stop" => {
            set_state(|s| if s.ends_with("DL") || s == "metaDL" { "stoppedDL" } else { "stoppedUP" });
            ok("")
        }
        "torrents/delete" => {
            state.torrents.retain(|t| t["hash"] != hash.as_str());
            ok("")
        }
        "torrents/filePrio" => {
            let priority = field(&form, "priority").and_then(|p| p.parse::<u64>().ok()).unwrap_or(1);
            let ids = field(&form, "id").unwrap_or_default();
            for file in state.files.get_mut(&hash).and_then(Value::as_array_mut).into_iter().flatten() {
                if ids.split('|').any(|id| file["index"] == id.parse::<u64>().unwrap_or(u64::MAX)) {
                    file["priority"] = json!(priority);
                }
            }
            ok("")
        }
        "torrents/renameFile" => {
            let (old, new) = (field(&form, "oldPath").unwrap_or_default(), field(&form, "newPath").unwrap_or_default());
            for file in state.files.get_mut(&hash).and_then(Value::as_array_mut).into_iter().flatten() {
                if file["name"].as_str() == Some(old.as_str()) {
                    file["name"] = json!(new);
                }
            }
            ok("")
        }
        "torrents/renameFolder" => {
            let (old, new) = (field(&form, "oldPath").unwrap_or_default(), field(&form, "newPath").unwrap_or_default());
            let prefix = format!("{old}/");
            for file in state.files.get_mut(&hash).and_then(Value::as_array_mut).into_iter().flatten() {
                let renamed = file["name"]
                    .as_str()
                    .and_then(|name| name.strip_prefix(&prefix).map(|rest| format!("{new}/{rest}")));
                if let Some(name) = renamed {
                    file["name"] = json!(name);
                }
            }
            ok("")
        }
        "torrents/reannounce" | "torrents/recheck" | "torrents/deleteTags" | "app/setPreferences" => ok(""),
        "search/plugins" => ok(&Value::Array(state.plugins.clone()).to_string()),
        "search/installPlugin" => {
            let sources = field(&form, "sources").unwrap_or_default();
            for source in sources.split('|') {
                let last = source.rsplit('/').next().unwrap_or_default();
                let name = last.split_once('.').map_or(last, |(stem, _)| stem);
                state.plugins.retain(|p| p["name"] != name);
                state.plugins.push(json!({"name": name, "fullName": name, "enabled": true}));
            }
            ok("")
        }
        "search/uninstallPlugin" => {
            let names = field(&form, "names").unwrap_or_default();
            for name in names.split('|') {
                state.plugins.retain(|p| p["name"] != name);
            }
            ok("")
        }
        "search/start" => ok("{\"id\": 1}"),
        "search/status" => {
            let status = json!([{"id": 1, "status": "Stopped", "total": state.results.len()}]);
            ok(&status.to_string())
        }
        "search/results" => {
            let body = json!({"results": state.results, "status": "Stopped", "total": state.results.len()});
            ok(&body.to_string())
        }
        "search/delete" => ok(""),
        _ => ("404 Not Found", None, String::new()),
    }
}

const PIECE: u64 = 1024;
const PIECES: u64 = 3;

fn step(torrent: &mut Value, files: &mut [Value]) {
    if torrent["state"] != "downloading" {
        return;
    }
    let mut wanted: Vec<&mut Value> = files.iter_mut().filter(|f| f["priority"] != 0).collect();
    let size: u64 = wanted.iter().map(|f| f["size"].as_u64().unwrap_or(0)).sum();
    let mut done: u64 = wanted.iter().map(|f| f["done"].as_u64().unwrap_or(0)).sum();
    if let Some(file) = wanted.iter_mut().find(|f| f["done"].as_u64() < f["size"].as_u64()) {
        let path = std::path::Path::new(torrent["save_path"].as_str().unwrap_or_default())
            .join(file["name"].as_str().unwrap_or_default());
        if append(&path).is_err() {
            torrent["state"] = json!("error");
            return;
        }
        file["done"] = json!(file["done"].as_u64().unwrap_or(0) + PIECE);
        done += PIECE;
    }
    if done == size {
        torrent["state"] = json!("uploading");
    }
    torrent["size"] = json!(size);
    torrent["amount_left"] = json!(size - done);
}

fn append(path: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    std::fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(&[7; PIECE as usize])
}
