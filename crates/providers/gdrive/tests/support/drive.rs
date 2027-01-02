//! Fake Drive API and token endpoint for tests. `FakeDrive::start`: serves nodes; `Stored`, `pickle`, `accounts`:
//! credential files; `OnFake`: provider on the fake.

#![expect(clippy::unwrap_used, reason = "the fake fails the test as a #[test] would")]

#[allow(dead_code, reason = "the download tests use none of it")]
#[path = "drive/upload.rs"]
pub mod upload;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use aws_lc_rs::encoding::AsDer;
use aws_lc_rs::rsa::{KeyPair, KeySize};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use rmlx_net::Url;
use rmlx_provider_gdrive::GDrive;
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, FileScope, Provider, Source, StoredFile, TaskCtx,
    TaskError, TaskFiles,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

pub const FOLDER: &str = "application/vnd.google-apps.folder";
pub const DOC: &str = "application/vnd.google-apps.document";

#[derive(Debug, Clone, Default)]
pub struct Node {
    pub name: String,
    pub mime: String,
    pub parent: Option<String>,
    pub body: Vec<u8>,
    pub shortcut: Option<(String, String)>,
}

pub fn file(name: &str, parent: Option<&str>, body: &[u8]) -> Node {
    Node {
        name: name.into(),
        mime: "video/mp4".into(),
        parent: parent.map(Into::into),
        body: body.into(),
        ..Node::default()
    }
}

#[derive(Debug, Default)]
pub struct State {
    pub nodes: HashMap<String, Node>,
    pub drives: Vec<(String, String)>,
    pub limited: HashSet<String>,
    pub fail_media: usize,
    pub seen: Vec<String>,
    pub base: String,
    pub uploads: upload::Uploads,
    pub cancel_on_copy: Option<Cancel>,
}

#[derive(Clone)]
pub struct Cancel(Arc<dyn Fn() + Send + Sync>);

impl Cancel {
    #[allow(dead_code, reason = "only the clone test fires one")]
    #[must_use]
    pub fn on_copy(fire: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(fire))
    }

    pub fn fire(&self) {
        (self.0)();
    }
}

impl std::fmt::Debug for Cancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cancel")
    }
}

#[derive(Debug)]
pub struct FakeDrive {
    pub url: String,
    pub state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}

impl Drop for FakeDrive {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeDrive {
    pub fn start(nodes: impl IntoIterator<Item = (&'static str, Node)>) -> Self {
        let std = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        std.set_nonblocking(true).unwrap();
        let url = format!("http://{}", std.local_addr().unwrap());
        let nodes = nodes.into_iter().map(|(id, node)| (id.to_owned(), node)).collect();
        let state = Arc::new(Mutex::new(State { nodes, base: url.clone(), ..State::default() }));
        let listener = TcpListener::from_std(std).unwrap();
        let shared = Arc::clone(&state);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(answer(stream, Arc::clone(&shared)));
            }
        });
        Self { url, state, task }
    }

    #[allow(dead_code, reason = "not every test binary limits an account")]
    pub fn limit_for(&self, who: &'static str, time: std::time::Duration) {
        let state = Arc::clone(&self.state);
        state.lock().unwrap().limited.insert(who.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(time).await;
            state.lock().unwrap().limited.remove(who);
        });
    }

    pub fn token_uri(&self) -> String {
        format!("{}/token", self.url)
    }

    pub fn seen(&self) -> Vec<String> {
        self.state.lock().unwrap().seen.clone()
    }
}

async fn answer(stream: TcpStream, state: Arc<Mutex<State>>) {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or("").to_owned(), parts.next().unwrap_or("").to_owned());
    let (mut length, mut bearer, mut range, mut content_range) = (0, String::new(), 0, String::new());
    loop {
        line.clear();
        if stream.read_line(&mut line).await.unwrap_or(0) <= 2 {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.parse().unwrap(),
            "authorization" => bearer = value.trim_start_matches("Bearer ").to_owned(),
            "range" => range = value.trim_start_matches("bytes=").trim_end_matches('-').parse().unwrap(),
            "content-range" => value.clone_into(&mut content_range),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.unwrap();
    let url = Url::parse(&format!("http://x{target}")).unwrap();
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let reply = if method == "POST" && url.path() == "/token" {
        token(&String::from_utf8(body).unwrap())
    } else if method != "GET" {
        let request = upload::Request { method: &method, path: url.path(), query: &query, bearer: &bearer, body };
        upload::answer(&state, request, &content_range)
    } else {
        drive(&state, url.path(), &query, &bearer, range)
    };
    let stream = stream.get_mut();
    match reply {
        Reply::Json(status, value) => send(stream, status, "application/json", &[], value.to_string().as_bytes()).await,
        Reply::Bytes(status, headers, bytes) => {
            send(stream, status, "application/octet-stream", &headers, &bytes).await
        }
        Reply::Stall(len) => {
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\n\r\n");
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(&vec![7; len / 2]).await;
            std::future::pending::<()>().await;
        }
    }
}

enum Reply {
    Json(u16, Value),
    Bytes(u16, Vec<String>, Vec<u8>),
    Stall(usize),
}

async fn send(stream: &mut TcpStream, status: u16, kind: &str, headers: &[String], body: &[u8]) {
    let mut head = format!("HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n", body.len());
    for header in headers {
        head.push_str(&format!("{header}\r\n"));
    }
    head.push_str("Connection: close\r\n\r\n");
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body).await;
}

fn error(status: u16, reason: &str, message: &str) -> Reply {
    Reply::Json(status, json!({"error": {"code": status, "message": message, "errors": [{"reason": reason}]}}))
}

fn token(form: &str) -> Reply {
    let decode = |s: &str| percent_encoding::percent_decode_str(s).decode_utf8().unwrap().into_owned();
    let form: HashMap<String, String> =
        form.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (decode(k), decode(v))).collect();
    let token = match form["grant_type"].as_str() {
        "refresh_token" => format!("user-{}", form["refresh_token"]),
        _ => {
            let claims = form["assertion"].split('.').nth(1).unwrap();
            let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).unwrap()).unwrap();
            format!("sa-{}", claims["iss"].as_str().unwrap())
        }
    };
    Reply::Json(200, json!({"access_token": token, "expires_in": 3599, "token_type": "Bearer"}))
}

fn drive(state: &Mutex<State>, path: &str, query: &HashMap<String, String>, bearer: &str, range: usize) -> Reply {
    let mut state = state.lock().unwrap();
    state.seen.push(bearer.to_owned());
    if state.limited.contains(bearer) {
        return error(403, "userRateLimitExceeded", "User Rate Limit Exceeded.");
    }
    if path == "/drive/v3/drives" {
        let drives: Vec<Value> = state.drives.iter().map(|(id, name)| json!({"id": id, "name": name})).collect();
        return Reply::Json(200, json!({"drives": drives}));
    }
    if path == "/drive/v3/files" {
        let q = &query["q"];
        let parent = q.contains(" in parents").then(|| q.split('\'').nth(1).unwrap().to_owned());
        let folders_only = q.contains("mimeType = '");
        let files_only = q.contains("mimeType != '");
        let name = upload::quoted(q, "name = '");
        let mut files: Vec<Value> = state
            .nodes
            .iter()
            .filter(|(_, n)| parent.is_none() || n.parent == parent)
            .filter(|(_, n)| name.as_ref().is_none_or(|name| &n.name == name))
            .filter(|(_, n)| !folders_only || n.mime == FOLDER)
            .filter(|(_, n)| !files_only || n.mime != FOLDER)
            .map(|(id, n)| meta(id, n))
            .collect();
        files.sort_by_key(|f| (f["mimeType"] != FOLDER, f["name"].as_str().unwrap().to_owned()));
        let start: usize = query.get("pageToken").map_or(0, |t| t.parse().unwrap());
        let page: Vec<Value> = files.iter().skip(start).take(2).cloned().collect();
        let next = (start + 2 < files.len()).then(|| (start + 2).to_string());
        return Reply::Json(200, json!({"files": page, "nextPageToken": next}));
    }
    let rest = path.trim_start_matches("/drive/v3/files/");
    let (id, export) = match rest.strip_suffix("/export") {
        Some(id) => (id, true),
        None => (rest, false),
    };
    let Some(node) = state.nodes.get(id).cloned() else {
        return error(404, "notFound", &format!("File not found: {id}."));
    };
    if export {
        return Reply::Bytes(200, vec![], format!("PDF of {}", node.name).into_bytes());
    }
    if query.get("alt").map(String::as_str) != Some("media") {
        return Reply::Json(200, meta(id, &node));
    }
    if id == "stall" {
        return Reply::Stall(node.body.len());
    }
    if node.mime == DOC {
        return error(403, "fileNotDownloadable", "Only files with binary content can be downloaded.");
    }
    if state.fail_media > 0 {
        state.fail_media -= 1;
        return error(503, "backendError", "Backend Error");
    }
    let len = node.body.len();
    let headers = vec![format!("Content-Range: bytes {range}-{}/{len}", len.saturating_sub(1))];
    Reply::Bytes(if range > 0 { 206 } else { 200 }, headers, node.body[range..].to_vec())
}

fn meta(id: &str, node: &Node) -> Value {
    let mut meta = json!({"id": id, "name": node.name, "mimeType": node.mime});
    if let Some((target, mime)) = &node.shortcut {
        meta["mimeType"] = "application/vnd.google-apps.shortcut".into();
        meta["shortcutDetails"] = json!({"targetId": target, "targetMimeType": mime});
    } else if node.mime != FOLDER && node.mime != DOC {
        meta["size"] = node.body.len().to_string().into();
    }
    meta
}

pub fn pickle(refresh: &str, token_uri: &str) -> Vec<u8> {
    let state = BTreeMap::from([
        ("_refresh_token", refresh),
        ("_client_id", "client"),
        ("_client_secret", "secret"),
        ("_token_uri", token_uri),
    ]);
    serde_pickle::to_vec(&state, serde_pickle::SerOptions::new()).unwrap()
}

pub fn accounts(emails: &[&str], token_uri: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (i, email) in emails.iter().enumerate() {
        let der = KeyPair::generate(KeySize::Rsa2048).unwrap().as_der().unwrap();
        let pem =
            format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", STANDARD.encode(der.as_ref()));
        let json =
            json!({"type": "service_account", "client_email": email, "private_key": pem, "token_uri": token_uri});
        zip.start_file(format!("accounts/{i:03}.json"), zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(json.to_string().as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[derive(Debug, Default)]
pub struct Stored {
    pub own_token: Option<Vec<u8>>,
    pub bot_token: Option<Vec<u8>>,
    pub accounts: Option<Vec<u8>>,
    pub folder: PathBuf,
}

#[async_trait]
impl TaskFiles for Stored {
    async fn copy_in(&self, file: StoredFile, scope: FileScope) -> Result<Option<PathBuf>, TaskError> {
        let bytes = match (file, scope) {
            (StoredFile::TokenPickle, FileScope::Own) => &self.own_token,
            (StoredFile::TokenPickle, FileScope::Bot) => &self.bot_token,
            (StoredFile::Accounts, FileScope::Bot) => &self.accounts,
            _ => return Ok(None),
        };
        let Some(bytes) = bytes else { return Ok(None) };
        let path = self.folder.join(format!(".stored-{file:?}"));
        std::fs::write(&path, bytes).map_err(|e| TaskError::failed("core.unavailable", e.to_string()))?;
        Ok(Some(path))
    }
}

#[derive(Debug)]
pub struct OnFake {
    pub drive: FakeDrive,
    pub stored: Arc<Stored>,
}

impl Provider for OnFake {
    fn id(&self) -> &str {
        "gdrive"
    }
}

#[async_trait]
impl Downloader for OnFake {
    fn accepts(&self, source: &Source, hint: &EngineHint) -> Accept {
        GDrive::new(true).accepts(source, hint)
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let ctx = TaskCtx { files: self.stored.clone(), ..ctx.clone() };
        GDrive::new(true).api(&self.drive.url).download(job, &ctx).await
    }
}
