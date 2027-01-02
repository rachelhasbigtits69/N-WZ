//! The listener and the layers around every route. `layers`: headers, CORS, client address, body cap, timeouts and rate
//! limits; `Live`: settings reread on each request; `timeout`: 408, with `/mcp` allowed longer for its card; `port`,
//! `listen`: binding; `serve`: HTTP/1 accept loop, where a connection that sends no request is closed; `Caps`: its
//! limits; `Peers`: connections per address or IPv6 /64, except a proxy's or tunnel's: everyone shares those.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{ConnectInfo, Request};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use hyper::server::conn::http1::Builder;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use rmlx_types::OptionValue;
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::state::Web;

pub mod client_ip;
pub mod cors;
pub mod headers;
pub mod limits;

#[cfg(test)]
mod tests;

const TIMEOUT: Duration = Duration::from_secs(60);
const MCP_TIMEOUT: Duration = Duration::from_secs(150);

const CAPS: Caps = Caps { all: 1024, each: 64, head: Duration::from_secs(10) };

#[derive(Debug, Clone, Copy)]
struct Caps {
    all: usize,
    each: usize,
    head: Duration,
}

#[derive(Debug, Default)]
struct Peers(HashMap<IpAddr, Arc<Semaphore>>);

impl Peers {
    fn admit(&mut self, ip: IpAddr, each: usize) -> Option<OwnedSemaphorePermit> {
        self.0.retain(|_, free| free.available_permits() < each);
        let free = self.0.entry(limits::prefix(ip.to_canonical())).or_insert_with(|| Arc::new(Semaphore::new(each)));
        Arc::clone(free).try_acquire_owned().ok()
    }
}

fn shared(ip: IpAddr, live: &Live) -> bool {
    let near = match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    };
    near || client_ip::trusted(live).iter().any(|proxy| proxy.contains(ip))
}

pub type Read = Arc<dyn Fn(&str) -> Option<OptionValue> + Send + Sync>;

#[derive(Clone)]
pub struct Live {
    pub read: Read,
    pub stream_base: Arc<dyn Fn() -> Option<String> + Send + Sync>,
}

impl fmt::Debug for Live {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Live").finish_non_exhaustive()
    }
}

impl Live {
    pub fn of(web: &Web) -> Self {
        Self {
            read: {
                let core = web.core.clone();
                Arc::new(move |key| core.setting(key))
            },
            stream_base: {
                let core = web.core.clone();
                Arc::new(move || core.stream_base())
            },
        }
    }

    pub fn strings(&self, key: &str) -> Vec<String> {
        match (self.read)(key) {
            Some(OptionValue::List(list)) => list
                .into_iter()
                .filter_map(|value| match value {
                    OptionValue::Str(text) => Some(text),
                    _ => None,
                })
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
                .collect(),
            _ => Vec::new(),
        }
    }
}

pub fn layers(app: Router, web: &Web) -> Router {
    layers_with(app, Live::of(web))
}

pub fn layers_with(app: Router, live: Live) -> Router {
    layers_limits(app, live, limits::Limits::default())
}

pub fn layers_limits(app: Router, live: Live, limits: limits::Limits) -> Router {
    let table = Arc::new(limits::RateTable::new(limits));
    app.layer(axum::middleware::from_fn_with_state(table, limits::rate))
        .layer(axum::middleware::from_fn_with_state(live.clone(), client_ip::resolve))
        .layer(axum::middleware::from_fn(limits::body))
        .layer(axum::middleware::from_fn(limits::upload_timeout))
        .layer(axum::middleware::from_fn(timeout))
        .layer(cors::layer(live.clone()))
        .layer(axum::middleware::from_fn_with_state(live, headers::apply))
}

async fn timeout(req: Request, next: Next) -> Response {
    let limit = if req.uri().path() == "/mcp" { MCP_TIMEOUT } else { TIMEOUT };
    tokio::time::timeout(limit, next.run(req)).await.unwrap_or_else(|_| StatusCode::REQUEST_TIMEOUT.into_response())
}

pub fn port(web: &Web) -> Option<u16> {
    match web.core.setting("PORT") {
        Some(OptionValue::Int(port)) if (1..=65535).contains(&port) => u16::try_from(port).ok(),
        _ if web.core.base_url().is_some() => Some(8080),
        _ => None,
    }
}

pub async fn serve(app: Router, live: Live, listener: TcpListener, stop: CancellationToken) -> io::Result<()> {
    serve_with(app, live, listener, stop, CAPS).await
}

async fn serve_with(
    app: Router,
    live: Live,
    listener: TcpListener,
    stop: CancellationToken,
    caps: Caps,
) -> io::Result<()> {
    let limit = Arc::new(Semaphore::new(caps.all));
    let mut peers = Peers::default();
    let mut tasks = JoinSet::new();
    loop {
        while tasks.try_join_next().is_some() {}
        let permit = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            permit = limit.clone().acquire_owned() => permit.map_err(io::Error::other)?,
        };
        let (stream, peer) = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => (stream, peer),
                Err(err) => {
                    tracing::warn!(%err, "accept");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        let own = if shared(peer.ip(), &live) { None } else { Some(peers.admit(peer.ip(), caps.each)) };
        if matches!(own, Some(None)) {
            continue;
        }
        let service = app.clone().layer(axum::Extension(ConnectInfo(peer)));
        tasks.spawn(async move {
            let _permits = (permit, own);
            let mut builder = Builder::new();
            builder.timer(TokioTimer::new()).header_read_timeout(caps.head);
            let connection = builder.serve_connection(TokioIo::new(stream), TowerToHyperService::new(service));
            if let Err(err) = connection.with_upgrades().await {
                tracing::debug!(%err, "connection");
            }
        });
    }
}

pub async fn listen(web: &Web) -> io::Result<Option<TcpListener>> {
    let Some(port) = port(web) else { return Ok(None) };
    let listener = TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await?;
    tracing::info!("web server listening on 0.0.0.0:{port}");
    Ok(Some(listener))
}
