//! Request limits. `rate`: per-address, capability-route and per-token counters; `RateTable`: bounded fixed-window
//! table holding token hashes, never tokens; `prefix`: IPv6 counts by /64; `body`: 413 over the cap; `upload_timeout`:
//! ends stalled uploads.

use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use aws_lc_rs::digest::{SHA256, digest};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use http_body_util::Limited;
use tower_http::timeout::TimeoutBody;

use crate::error;
use crate::http::client_ip::ClientIp;

#[cfg(test)]
mod tests;

const UPLOAD_TIMEOUT: Duration = Duration::from_secs(30);

const BODY_CAP: usize = 1024 * 1024;
const UPLOAD_CAP: usize = 16 * 1024 * 1024;

const CAPABILITY: &[&str] = &[
    "/stream/",
    "/dl/",
    "/xstrm/",
    "/playlist/",
    "/m3u/",
    "/poster/",
    "/subs/",
    "/api/stream/",
    "/api/tracks/",
    "/api/playlist/",
    "/api/merge/",
];

#[derive(Debug, Clone)]
pub struct Limits {
    pub address: u32,
    pub capability: u32,
    pub token: u32,
    pub window: Duration,
    pub entries: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { address: 600, capability: 240, token: 600, window: Duration::from_secs(60), entries: 10_000 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Class {
    Address,
    Capability,
    Token,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Address(IpAddr),
    Token([u8; 16]),
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    start: Instant,
    count: u32,
}

pub struct RateTable {
    limits: Limits,
    state: Mutex<HashMap<(Class, Key), Entry>>,
}

impl fmt::Debug for RateTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RateTable").field("limits", &self.limits).finish_non_exhaustive()
    }
}

impl RateTable {
    pub fn new(limits: Limits) -> Self {
        Self { limits, state: Mutex::new(HashMap::new()) }
    }

    fn hit(&self, class: Class, key: Key, now: Instant) -> Result<(), Duration> {
        let limit = match class {
            Class::Address => self.limits.address,
            Class::Capability => self.limits.capability,
            Class::Token => self.limits.token,
        };
        let mut table = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = table.get_mut(&(class, key)) {
            let elapsed = now.duration_since(entry.start);
            if elapsed >= self.limits.window {
                entry.start = now;
                entry.count = 1;
                return Ok(());
            }
            if entry.count >= limit {
                return Err(self.limits.window - elapsed);
            }
            entry.count += 1;
            return Ok(());
        }
        if table.len() >= self.limits.entries {
            table.retain(|_, entry| now.duration_since(entry.start) < self.limits.window);
            if table.len() >= self.limits.entries {
                return Err(self.limits.window);
            }
        }
        table.insert((class, key), Entry { start: now, count: 1 });
        Ok(())
    }
}

pub(crate) fn prefix(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !u128::from(u64::MAX))),
    }
}

fn is_capability(path: &str) -> bool {
    CAPABILITY.iter().any(|route| path.starts_with(route))
}

fn token_key(token: &str) -> Key {
    let bytes = digest(&SHA256, token.as_bytes());
    let mut key = [0u8; 16];
    key.copy_from_slice(&bytes.as_ref()[..16]);
    Key::Token(key)
}

fn bearer(headers: &HeaderMap) -> Option<Key> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token_key(token.trim()))
}

fn refuse(path: &str, wait: Duration) -> Response {
    let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() != 0);
    let mut response = error::respond(path, StatusCode::TOO_MANY_REQUESTS, "Too Many Requests");
    response.headers_mut().insert(header::RETRY_AFTER, seconds.max(1).into());
    response
}

pub async fn rate(State(table): State<Arc<RateTable>>, req: Request, next: Next) -> Response {
    let now = Instant::now();
    let path = req.uri().path();
    let Some(ip) = req.extensions().get::<ClientIp>().copied() else {
        return next.run(req).await;
    };
    let token = bearer(req.headers());
    let class = if is_capability(path) { Class::Capability } else { Class::Address };
    if let Err(wait) = table.hit(class, Key::Address(prefix(ip.0)), now) {
        return refuse(path, wait);
    }
    if let Some(token) = token
        && let Err(wait) = table.hit(Class::Token, token, now)
    {
        return refuse(path, wait);
    }
    next.run(req).await
}

pub async fn body(req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let uploads = ["/qbit/", "/nzb/", "/panel/files/", "/panel/plugins/file", "/tasks/file"];
    let cap = if uploads.iter().any(|at| path.starts_with(at)) { UPLOAD_CAP } else { BODY_CAP };
    let length = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if length.is_some_and(|length| length > cap as u64) {
        return error::respond(path, StatusCode::PAYLOAD_TOO_LARGE, "Payload Too Large");
    }
    let (parts, body) = req.into_parts();
    let req = Request::from_parts(parts, axum::body::Body::new(Limited::new(body, cap)));
    next.run(req).await
}

pub async fn upload_timeout(req: Request, next: Next) -> Response {
    let req = req.map(|body| axum::body::Body::new(TimeoutBody::new(UPLOAD_TIMEOUT, body)));
    next.run(req).await
}
