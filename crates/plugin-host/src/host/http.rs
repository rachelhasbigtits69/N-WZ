//! The `http.send` import: only declared hosts, never private addresses, bodies streamed from and to file handles.
//! `send`: runs a request; `body`: builds the request body; `writer`: the handle a response is saved into.

use std::io::Seek;
use std::time::{Duration, Instant};

use reqwest::Body;
use rmlx_net::header::{CONTENT_LENGTH, HeaderName, HeaderValue};
use rmlx_net::{Method, Request, Url};
use rmlx_plugin_api::host::fs::{Folder, Mode};
use rmlx_plugin_api::host::http::{self, Body as Payload, Sink};
use rmlx_plugin_api::host::types::{Error, ErrorKind, FileHandle};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

use super::{State, error, failed, refused};

impl http::Host for State {
    async fn send(&mut self, request: http::Request) -> wasmtime::Result<Result<http::Response, Error>> {
        Ok(self.send(request).await)
    }
}

impl State {
    async fn send(&mut self, request: http::Request) -> Result<http::Response, Error> {
        let url = Url::parse(&request.url).map_err(|e| failed(format!("{}: {e}", request.url)))?;
        let mut out = Request::new(method(request.method), url);
        for (name, value) in &request.headers {
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|e| failed(format!("header {name}: {e}")))?;
            let value = HeaderValue::from_str(value).map_err(|e| failed(format!("header {name}: {e}")))?;
            out.headers_mut().append(name, value);
        }
        if let Some(ms) = request.timeout_ms {
            *out.timeout_mut() = Some(Duration::from_millis(ms.into()));
        }
        if let Some((body, len)) = self.body(request.body)? {
            if let Some(len) = len {
                out.headers_mut().entry(CONTENT_LENGTH).or_insert_with(|| HeaderValue::from(len));
            }
            *out.body_mut() = Some(body);
        }
        let mut save_to = request.save_to.map(|handle| self.writer(handle)).transpose()?;
        let started = Instant::now();
        let client = if request.follow_redirects { &self.plugin.net } else { &self.plugin.net_unfollowed };
        let mut response = client.execute(out).await.map_err(net)?;
        let status = response.status().as_u16();
        let url = response.url().to_string();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| (name.to_string(), String::from_utf8_lossy(value.as_bytes()).into_owned()));
        let headers = headers.collect();
        let (mut body, mut received) = (Vec::new(), 0u64);
        let redirect = !request.follow_redirects && response.status().is_redirection();
        while !redirect && let Some(chunk) = response.chunk().await.map_err(|e| net(e.into()))? {
            received += chunk.len() as u64;
            match (&mut save_to, request.sink) {
                (Some(file), _) => file.write_all(&chunk).await.map_err(|e| failed(e.to_string()))?,
                (None, Sink::Discard) => {}
                (None, Sink::Bytes) if body.len() + chunk.len() > self.plugin.limits.response => {
                    let limit = self.plugin.limits.response;
                    return Err(error(ErrorKind::TooLarge, "plugin_failed", format!("a response over {limit} bytes")));
                }
                (None, Sink::Bytes) => body.extend_from_slice(&chunk),
            }
        }
        if let Some(file) = &mut save_to {
            file.flush().await.map_err(|e| failed(e.to_string()))?;
        }
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(http::Response { status, url, headers, body, received, elapsed_ms })
    }

    fn body(&mut self, body: Payload) -> Result<Option<(Body, Option<u64>)>, Error> {
        Ok(match body {
            Payload::Empty => None,
            Payload::Bytes(bytes) => Some((bytes.into(), None)),
            Payload::Zeros(len) => {
                Some((Body::wrap_stream(ReaderStream::new(tokio::io::repeat(0).take(len))), Some(len)))
            }
            Payload::File(handle) => {
                let task = self.plugin.grants.folder(Folder::Task);
                let open = self.files.get(handle)?;
                if open.mode != Mode::Read {
                    return Err(refused(format!("file handle {handle} is not open for reading")));
                }
                if open.folder == Some(Folder::Task) && !task {
                    return Err(refused("sending a task file needs fs:task"));
                }
                let mut file = open.file.try_clone().map_err(|e| failed(e.to_string()))?;
                let at = file.stream_position().map_err(|e| failed(e.to_string()))?;
                let len = file.metadata().map_err(|e| failed(e.to_string()))?.len().saturating_sub(at);
                Some((tokio::fs::File::from_std(file).into(), Some(len)))
            }
        })
    }

    fn writer(&mut self, handle: FileHandle) -> Result<tokio::fs::File, Error> {
        let open = self.files.get(handle)?;
        if open.mode == Mode::Read {
            return Err(refused(format!("file handle {handle} is not open for writing")));
        }
        Ok(tokio::fs::File::from_std(open.file.try_clone().map_err(|e| failed(e.to_string()))?))
    }
}

fn method(method: http::Method) -> Method {
    match method {
        http::Method::Get => Method::GET,
        http::Method::Head => Method::HEAD,
        http::Method::Post => Method::POST,
        http::Method::Put => Method::PUT,
        http::Method::Patch => Method::PATCH,
        http::Method::Delete => Method::DELETE,
    }
}

fn net(e: rmlx_net::Error) -> Error {
    match e {
        rmlx_net::Error::Refused(refusal) => refused(refusal.to_string()),
        rmlx_net::Error::Http(e) if e.is_timeout() => error(ErrorKind::Timeout, "plugin_failed", e.to_string()),
        e => failed(e.to_string()),
    }
}
