//! Local HTTP fixture server. `FixtureServer`: serves fixed bytes, fake shortener answers, download pages and stalled
//! responses; `stalled`: connections still open; `fixture_bytes`: deterministic content; `refused_url`: a dead port.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

#[derive(Debug)]
pub struct FixtureServer {
    addr: SocketAddr,
    connections: Arc<AtomicUsize>,
    stalled: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

pub const SHORT_LINK: &str = r#"{"status":"success","url":"https://sho.rt/1","shortenedUrl":"https://sho.rt/1"}"#;

pub const PAGE: &str = "<html><a href=\"/bytes/10\">download</a></html>";

#[must_use]
pub fn fixture_bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i % 251) as u8).collect()
}

impl FixtureServer {
    pub async fn start() -> io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let (connections, stalled) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (count, held) = (Arc::clone(&connections), Arc::clone(&stalled));
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::Relaxed);
                tokio::spawn(serve(stream, Arc::clone(&held)));
            }
        });
        Ok(Self { addr, connections, stalled, task })
    }

    #[must_use]
    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn stalled(&self) -> usize {
        self.stalled.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
}

pub fn refused_url() -> io::Result<String> {
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    Ok(format!("http://127.0.0.1:{port}/"))
}

impl Drop for FixtureServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(stream: TcpStream, stalled: Arc<AtomicUsize>) -> io::Result<()> {
    let mut stream = BufReader::new(stream);
    let mut request = String::new();
    stream.read_line(&mut request).await?;
    let mut header = String::new();
    while stream.read_line(&mut header).await? > 2 {
        header.clear();
    }
    let path = request.split(' ').nth(1).unwrap_or_default();
    let size = |prefix| path.strip_prefix(prefix).and_then(|n| n.parse::<usize>().ok());
    let (status, length, body) = match (size("/bytes/"), size("/slow/")) {
        (Some(n), _) => ("200 OK", n, fixture_bytes(n)),
        (_, Some(n)) => ("200 OK", n, fixture_bytes(n / 2)),
        _ if path.starts_with("/api") => ("200 OK", SHORT_LINK.len(), SHORT_LINK.as_bytes().to_vec()),
        _ if path.ends_with(".html") => ("200 OK", PAGE.len(), PAGE.as_bytes().to_vec()),
        _ => ("404 Not Found", 0, Vec::new()),
    };
    let kind = if path.ends_with(".html") { "text/html; charset=utf-8" } else { "application/octet-stream" };
    let head =
        format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nContent-Type: {kind}\r\nConnection: close\r\n\r\n");
    stream.get_mut().write_all(head.as_bytes()).await?;
    stream.get_mut().write_all(&body).await?;
    if body.len() < length {
        stalled.fetch_add(1, Ordering::Relaxed);
        while matches!(stream.read(&mut [0; 64]).await, Ok(1..)) {}
        stalled.fetch_sub(1, Ordering::Relaxed);
        return Ok(());
    }
    stream.get_mut().shutdown().await
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use super::{FixtureServer, SHORT_LINK, fixture_bytes};

    async fn get(server: &FixtureServer, path: &str) -> Vec<u8> {
        let addr = server.url("").trim_start_matches("http://").to_owned();
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        response
    }

    #[tokio::test]
    async fn serves_fixture_bytes_and_404_for_the_rest() {
        let server = FixtureServer::start().await.unwrap();
        let response = get(&server, "/bytes/300").await;
        assert!(response.starts_with(b"HTTP/1.1 200 OK\r\nContent-Length: 300\r\n"));
        assert!(response.ends_with(&fixture_bytes(300)));
        assert!(get(&server, "/nope").await.starts_with(b"HTTP/1.1 404"));
        assert_eq!(server.connections(), 2);
    }

    #[tokio::test]
    async fn api_answers_as_a_link_shortener() {
        let server = FixtureServer::start().await.unwrap();
        let response = get(&server, "/api?api=key&url=https%3A%2F%2Ft.me%2Fx").await;
        assert!(response.starts_with(b"HTTP/1.1 200 OK\r\n"));
        assert!(response.ends_with(SHORT_LINK.as_bytes()));
    }

    #[tokio::test]
    async fn slow_sends_half_then_stalls() {
        let server = FixtureServer::start().await.unwrap();
        let addr = server.url("").trim_start_matches("http://").to_owned();
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(b"GET /slow/8 HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
        let head = "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n";
        let mut response = vec![0; head.len() + 4];
        stream.read_exact(&mut response).await.unwrap();
        assert_eq!(response, [head.as_bytes(), &fixture_bytes(4)].concat());
        let more = tokio::time::timeout(Duration::from_millis(200), stream.read(&mut [0; 1])).await;
        assert!(more.is_err(), "sent more than half, or hung up");
        assert_eq!(server.stalled(), 1);
        drop(stream);
        tokio::time::timeout(Duration::from_secs(2), async {
            while server.stalled() > 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}
