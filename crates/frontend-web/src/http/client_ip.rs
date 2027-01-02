//! The caller's real address. `Proxy`: a `TRUSTED_PROXIES` address or prefix, `trusted`: all of them; `client_ip`:
//! reads forwarding headers only from a trusted peer, walking from the right so clients can't prepend themselves;
//! `resolve`: middleware storing `ClientIp`, which warns once
//! about a proxy nobody declared.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Once;

use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::{HeaderMap, StatusCode, request::Parts};
use axum::middleware::Next;
use axum::response::Response;

use crate::http::Live;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Proxy {
    addr: IpAddr,
    bits: u8,
}

impl Proxy {
    pub fn parse(entry: &str) -> Option<Self> {
        let (text, bits) = match entry.split_once('/') {
            None => (entry, None),
            Some((text, bits)) => (text, Some(bits.parse::<u8>().ok()?)),
        };
        let addr: IpAddr = text.parse().ok()?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let bits = match bits {
            None => max,
            Some(bits) if bits <= max => bits,
            Some(_) => return None,
        };
        Some(Self { addr, bits })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr.to_canonical(), ip.to_canonical()) {
            (IpAddr::V4(a), IpAddr::V4(b)) => masked(u128::from(u32::from(a)), u128::from(u32::from(b)), self.bits, 32),
            (IpAddr::V6(a), IpAddr::V6(b)) => masked(u128::from(a), u128::from(b), self.bits, 128),
            _ => false,
        }
    }
}

fn masked(a: u128, b: u128, bits: u8, width: u8) -> bool {
    bits <= width && {
        let shift = u128::from(width - bits);
        (a >> shift) == (b >> shift)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub IpAddr);

impl<S> FromRequestParts<S> for ClientIp
where
    S: Send + Sync,
{
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<Self>().copied().ok_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trusted: &[Proxy]) -> IpAddr {
    let peer = peer.to_canonical();
    if !trusted.iter().any(|proxy| proxy.contains(peer)) {
        return peer;
    }
    let forwarded =
        headers.get_all("x-forwarded-for").iter().filter_map(|value| value.to_str().ok()).collect::<Vec<_>>().join(",");
    if !forwarded.is_empty() {
        let entries: Vec<Option<IpAddr>> = forwarded.split(',').map(entry_ip).collect();
        for entry in entries.iter().rev() {
            match entry {
                None => return peer,
                Some(ip) if !trusted.iter().any(|proxy| proxy.contains(*ip)) => return *ip,
                Some(_) => {}
            }
        }
        if let Some(Some(leftmost)) = entries.first() {
            return *leftmost;
        }
        return peer;
    }
    headers
        .get("x-real-ip")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<IpAddr>().ok())
        .map(|ip| ip.to_canonical())
        .unwrap_or(peer)
}

fn entry_ip(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    entry
        .parse::<IpAddr>()
        .ok()
        .or_else(|| entry.parse::<SocketAddr>().ok().map(|addr| addr.ip()))
        .map(|ip| ip.to_canonical())
}

pub fn trusted(live: &Live) -> Vec<Proxy> {
    let parse = |entry: String| match Proxy::parse(&entry) {
        Some(proxy) => Some(proxy),
        None => {
            tracing::warn!(%entry, "unparsable TRUSTED_PROXIES entry");
            None
        }
    };
    live.strings("TRUSTED_PROXIES").into_iter().filter_map(parse).collect()
}

pub async fn resolve(State(live): State<Live>, mut req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or_else(|| IpAddr::V4(Ipv4Addr::UNSPECIFIED), |info| info.0.ip());
    let proxies = trusted(&live);
    let near = match peer.to_canonical() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    };
    if near && req.headers().contains_key("x-forwarded-for") && !proxies.iter().any(|proxy| proxy.contains(peer)) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            tracing::warn!(%peer, "a proxy or tunnel sends the visitors, but it isn't in TRUSTED_PROXIES, so they all share one sign-in limit");
        });
    }
    let ip = client_ip(peer, req.headers(), &proxies);
    req.extensions_mut().insert(ClientIp(ip));
    next.run(req).await
}
