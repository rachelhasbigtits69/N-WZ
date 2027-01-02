//! Test fake HTTP server and stored files. `Fake::start`: serves requests; `pickle`: a minimal token pickle; `Stored`:
//! task files.

#![expect(clippy::unwrap_used, reason = "the fake fails the test as a #[test] would")]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rmlx_types::{FileScope, StoredFile, StoredLookup, TaskError, TaskFiles};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Req {
    pub fn decoded(&self) -> String {
        let form = String::from_utf8_lossy(&self.body);
        let bytes = form.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at] == b'%'
                && let Some(hex) = bytes.get(at + 1..at + 3).and_then(|h| std::str::from_utf8(h).ok())
                && let Ok(byte) = u8::from_str_radix(hex, 16)
            {
                out.push(byte);
                at += 3;
            } else {
                out.push(bytes[at]);
                at += 1;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }
}

#[derive(Debug, Clone)]
pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    #[must_use]
    pub fn json(status: u16, body: &str) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.as_bytes().to_vec(),
        }
    }
}

pub struct Fake {
    url: String,
    pub seen: Arc<Mutex<Vec<Req>>>,
    task: JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fake {
    pub fn start(handler: impl Fn(&Req) -> Resp + Send + Sync + 'static) -> Self {
        let std = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        std.set_nonblocking(true).unwrap();
        let url = format!("http://{}", std.local_addr().unwrap());
        let listener = TcpListener::from_std(std).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let handler = Arc::new(handler);
        let task = tokio::spawn({
            let seen = Arc::clone(&seen);
            async move {
                while let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(answer(stream, handler.clone(), Arc::clone(&seen)));
                }
            }
        });
        Self { url, seen, task }
    }

    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }
}

async fn answer(stream: TcpStream, handler: Arc<dyn Fn(&Req) -> Resp + Send + Sync>, seen: Arc<Mutex<Vec<Req>>>) {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or("").to_owned(), parts.next().unwrap_or("").to_owned());
    let mut headers = Vec::new();
    let mut length = 0;
    loop {
        line.clear();
        if stream.read_line(&mut line).await.unwrap_or(0) <= 2 {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let (name, value) = (name.trim().to_ascii_lowercase(), value.trim().to_owned());
            if name == "content-length" {
                length = value.parse().unwrap();
            }
            headers.push((name, value));
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.unwrap();
    let req = Req { method, path, headers, body };
    seen.lock().unwrap().push(req.clone());
    let resp = handler(&req);
    let mut head = format!("HTTP/1.1 {} X\r\nContent-Length: {}\r\n", resp.status, resp.body.len());
    for (name, value) in &resp.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("Connection: close\r\n\r\n");
    let out = stream.get_mut();
    let _ = out.write_all(head.as_bytes()).await;
    let _ = out.write_all(&resp.body).await;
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

#[derive(Debug, Default)]
pub struct Stored {
    pub own: Option<Vec<u8>>,
    pub bot: Option<Vec<u8>>,
    pub folder: PathBuf,
}

#[async_trait]
impl TaskFiles for Stored {
    async fn copy_in(&self, file: StoredFile, scope: FileScope) -> Result<Option<PathBuf>, TaskError> {
        let bytes = match (file, scope) {
            (StoredFile::TokenPickle, FileScope::Own) => &self.own,
            (StoredFile::TokenPickle, FileScope::Bot) => &self.bot,
            _ => return Ok(None),
        };
        let Some(bytes) = bytes else { return Ok(None) };
        let path = self.folder.join(format!(".stored-{file:?}"));
        std::fs::write(&path, bytes).map_err(|e| TaskError::failed("core.unavailable", e.to_string()))?;
        Ok(Some(path))
    }
}

#[async_trait]
impl StoredLookup for Stored {
    async fn exists(&self, file: StoredFile, scope: FileScope) -> Result<bool, TaskError> {
        Ok(match (file, scope) {
            (StoredFile::TokenPickle, FileScope::Own) => self.own.is_some(),
            (StoredFile::TokenPickle, FileScope::Bot) => self.bot.is_some(),
            _ => false,
        })
    }
}
