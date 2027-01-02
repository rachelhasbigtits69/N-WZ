//! A fake JDownloader local API for tests on a loopback port, random unless `on` names it. `Fake::answer`,
//! `Fake::fail`: script replies per path; `calls`, `removed`, `total`, `wait_called`: inspect recorded requests;
//! `log_calls_into`: orders calls against test events.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

#[derive(Debug, Default)]
struct State {
    answers: HashMap<String, Vec<Value>>,
    failures: HashMap<String, String>,
    calls: HashMap<String, Vec<Value>>,
    log: Option<Arc<Mutex<Vec<String>>>>,
}

#[derive(Debug)]
pub(crate) struct Fake {
    pub(crate) port: u16,
    state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fake {
    pub(crate) fn start() -> Self {
        Self::on(0)
    }

    pub(crate) fn on(port: u16) -> Self {
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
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

    pub(crate) fn answer(&self, path: &str, data: Value) {
        self.state.lock().unwrap().answers.entry(path.into()).or_default().push(data);
    }

    pub(crate) fn fail(&self, path: &str, kind: &str) {
        self.state.lock().unwrap().failures.insert(path.into(), kind.into());
    }

    pub(crate) fn log_calls_into(&self, log: Arc<Mutex<Vec<String>>>) {
        self.state.lock().unwrap().log = Some(log);
    }

    pub(crate) fn calls(&self, path: &str) -> Vec<Value> {
        self.state.lock().unwrap().calls.get(path).cloned().unwrap_or_default()
    }

    pub(crate) fn removed(&self) -> Vec<(String, String)> {
        self.calls("/linkgrabberv2/removeLinks")
            .iter()
            .map(|call| {
                let params = &call["params"];
                (params[0].to_string(), params[1].to_string())
            })
            .collect()
    }

    pub(crate) fn total(&self) -> usize {
        self.state.lock().unwrap().calls.values().map(Vec::len).sum()
    }

    pub(crate) async fn wait_called(&self, path: &str) -> Vec<Value> {
        let waited = async {
            loop {
                let calls = self.calls(path);
                if !calls.is_empty() {
                    return calls;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(30), waited).await.unwrap_or_default()
    }
}

async fn connection(stream: TcpStream, state: Arc<Mutex<State>>) {
    let mut stream = BufReader::new(stream);
    let (mut line, mut head) = (String::new(), Vec::new());
    while stream.read_line(&mut line).await.unwrap_or(0) > 2 {
        head.push(line.trim_end().to_owned());
        line.clear();
    }
    let length = head
        .iter()
        .find_map(|h| {
            let (k, v) = h.split_once(':')?;
            k.eq_ignore_ascii_case("content-length").then(|| v.trim().to_owned())
        })
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    if stream.read_exact(&mut body).await.is_err() {
        return;
    }
    let request = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
    let rid = request.get("rid").cloned().unwrap_or(Value::Null);
    let path = request.get("url").and_then(Value::as_str).unwrap_or_default().to_owned();
    let answer = {
        let mut state = state.lock().unwrap();
        state.calls.entry(path.clone()).or_default().push(request);
        if let Some(log) = &state.log {
            log.lock().unwrap().push(format!("call:{path}"));
        }
        match state.failures.get(&path) {
            Some(kind) => json!({"type": kind, "src": "DEVICE"}),
            None => {
                let data = match state.answers.get_mut(&path) {
                    Some(queue) if queue.len() > 1 => queue.remove(0),
                    Some(queue) => queue.first().cloned().unwrap_or(Value::Null),
                    None => Value::Null,
                };
                json!({"data": data, "rid": rid})
            }
        }
    };
    let text = answer.to_string();
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        text.len()
    );
    let _ = stream.get_mut().write_all(format!("{head}{text}").as_bytes()).await;
}
