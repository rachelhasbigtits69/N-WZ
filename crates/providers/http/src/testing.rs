//! Local HTTP servers for tests. `serve`: one body with ranges, names, drops or stalls per `Behaviour`; `serve_paths`:
//! JSON per route, recording targets.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

use rmlx_testkit::fixture_bytes;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Default)]
pub(crate) struct Behaviour {
    pub ranges: bool,
    pub disposition: Option<&'static str>,
    pub drop_once: bool,
    pub stall: bool,
}

#[derive(Debug)]
pub(crate) struct Server {
    pub url: String,
    pub connections: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) async fn serve(len: usize, behaviour: Behaviour) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/dir/file.bin", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicUsize::new(0));
    let (count, dropped) = (Arc::clone(&connections), Arc::new(AtomicBool::new(false)));
    let body = Arc::new(fixture_bytes(len));
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            count.fetch_add(1, SeqCst);
            tokio::spawn(answer(stream, Arc::clone(&body), behaviour.clone(), Arc::clone(&dropped)));
        }
    });
    Server { url, connections, task }
}

async fn answer(stream: TcpStream, body: Arc<Vec<u8>>, b: Behaviour, dropped: Arc<AtomicBool>) {
    let mut stream = BufReader::new(stream);
    let (mut line, mut range) = (String::new(), None);
    while stream.read_line(&mut line).await.unwrap_or(0) > 2 {
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
            let (start, end) = value.trim().split_once('-').unwrap();
            let end = if end.is_empty() { body.len() } else { end.parse::<usize>().unwrap() + 1 };
            range = Some((start.parse::<usize>().unwrap(), end));
        }
        line.clear();
    }
    let (start, end) = range.filter(|_| b.ranges).unwrap_or((0, body.len()));
    let mut head = match range.filter(|_| b.ranges) {
        Some(_) => {
            format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{}\r\n", end - 1, body.len())
        }
        None => "HTTP/1.1 200 OK\r\n".to_owned(),
    };
    if b.ranges {
        head.push_str("Accept-Ranges: bytes\r\n");
    }
    if let Some(d) = b.disposition {
        head.push_str(&format!("Content-Disposition: {d}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", end - start));
    let stream = stream.get_mut();
    let _ = stream.write_all(head.as_bytes()).await;
    let cut = b.stall || (b.drop_once && start > 0 && !dropped.swap(true, SeqCst));
    let send = if cut { start + (end - start) / 2 } else { end };
    let _ = stream.write_all(&body[start..send]).await;
    if b.stall {
        std::future::pending::<()>().await;
    }
    let _ = stream.shutdown().await;
}

#[derive(Debug)]
pub(crate) struct Routes {
    pub url: String,
    pub targets: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl Drop for Routes {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) async fn serve_paths(routes: Vec<(&'static str, String)>) -> Routes {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let targets = Arc::new(Mutex::new(Vec::new()));
    let (routes, seen) = (Arc::new(routes), Arc::clone(&targets));
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(answer_path(stream, Arc::clone(&routes), Arc::clone(&seen)));
        }
    });
    Routes { url, targets, task }
}

async fn answer_path(stream: TcpStream, routes: Arc<Vec<(&'static str, String)>>, targets: Arc<Mutex<Vec<String>>>) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
        return;
    }
    let target = line.split_whitespace().nth(1).unwrap_or_default().to_owned();
    line.clear();
    while reader.read_line(&mut line).await.unwrap_or(0) > 2 {
        line.clear();
    }
    targets.lock().await.push(target.clone());
    let body = routes.iter().find(|(prefix, _)| target.starts_with(prefix)).map(|(_, body)| body.clone());
    let stream = reader.get_mut();
    let Some(body) = body else {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body.as_bytes()).await;
    let _ = stream.shutdown().await;
}
