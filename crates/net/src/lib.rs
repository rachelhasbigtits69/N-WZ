//! The one guarded HTTP client, with a scheme allowlist and private-address refusal. `check_scheme`: the scheme
//! allowlist; `Allow`: what a role may reach; `Guard`: checks resolved addresses and connects to exactly those;
//! `Client`: `guarded`, `guarded_with`, `for_plugin` (declared hosts only, never private), `trusted` (one local
//! address), no-follow forms, `execute`, `get`, `head`. Proxies are off, as they would bypass the guard.

mod addr;
mod glob;
pub mod google;
mod link;

use std::error::Error as _;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

pub use glob::HostGlob;
pub use link::check_link;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::redirect::Policy;
pub use reqwest::{Method, Request, Response, StatusCode, Url, dns, header};
use rmlx_types::Role;
use url::Host;

const SCHEMES: [&str; 4] = ["http", "https", "ftp", "magnet"];
const MAX_REDIRECTS: usize = 10;

#[must_use]
pub fn chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut out = error.to_string();
    let mut source = error.source();
    while let Some(inner) = source {
        out.push_str(": ");
        out.push_str(&inner.to_string());
        source = inner.source();
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("the {0}: scheme is not allowed")]
    Scheme(String),
    #[error("{0} is a private or reserved address")]
    Address(IpAddr),
    #[error("not the trusted address")]
    Untrusted,
    #[error("{0} is not a host the plugin declared")]
    Undeclared(String),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("refused: {0}")]
    Refused(Refused),
    #[error("invalid URL: {0}")]
    Url(#[from] url::ParseError),
    #[error(transparent)]
    Http(reqwest::Error),
}

impl From<Refused> for Error {
    fn from(refused: Refused) -> Self {
        Self::Refused(refused)
    }
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        let mut source = error.source();
        while let Some(inner) = source {
            if let Some(refused) = inner.downcast_ref::<Refused>() {
                return Self::Refused(refused.clone());
            }
            source = inner.source();
        }
        Self::Http(error.without_url())
    }
}

pub fn check_scheme(url: &Url, declared: &[&str]) -> Result<(), Refused> {
    let scheme = url.scheme();
    if SCHEMES.contains(&scheme) || declared.contains(&scheme) { Ok(()) } else { Err(Refused::Scheme(scheme.into())) }
}

#[derive(Debug, Clone, Copy)]
enum Allow {
    Public,
    Any,
    Only(SocketAddr),
    PublicOr(IpAddr),
}

impl Allow {
    fn user(role: Role, allow_private_urls: bool) -> Self {
        if role == Role::Owner || allow_private_urls { Self::Any } else { Self::Public }
    }

    fn ip(self, ip: IpAddr) -> Result<(), Refused> {
        let ok = match self {
            Self::Public => addr::is_public(ip),
            Self::Any => true,
            Self::Only(addr) => addr.ip() == ip,
            Self::PublicOr(extra) => extra == ip || addr::is_public(ip),
        };
        if ok { Ok(()) } else { Err(Refused::Address(ip)) }
    }

    fn url(self, url: &Url) -> Result<(), Refused> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(Refused::Scheme(url.scheme().into()));
        }
        self.host(url)
    }

    fn host(self, url: &Url) -> Result<(), Refused> {
        let ip = match url.host() {
            Some(Host::Ipv4(ip)) => IpAddr::V4(ip),
            Some(Host::Ipv6(ip)) => IpAddr::V6(ip),
            _ if matches!(self, Self::Only(_)) => return Err(Refused::Untrusted),
            _ => return Ok(()),
        };
        self.ip(ip)?;
        match self {
            Self::Only(addr) if url.port_or_known_default() != Some(addr.port()) => Err(Refused::Untrusted),
            _ => Ok(()),
        }
    }
}

struct Guard {
    inner: Arc<dyn Resolve>,
    allow: Allow,
}

impl Resolve for Guard {
    fn resolve(&self, name: Name) -> Resolving {
        let (resolving, allow) = (self.inner.resolve(name), self.allow);
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = resolving.await?.collect();
            for addr in &addrs {
                allow.ip(addr.ip())?;
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

struct System;

impl Resolve for System {
    fn resolve(&self, name: Name) -> Resolving {
        let host = (name.as_str().to_owned(), 0);
        Box::pin(async move { Ok(Box::new(tokio::net::lookup_host(host).await?) as Addrs) })
    }
}

#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    allow: Allow,
    hosts: Option<Arc<[HostGlob]>>,
}

fn declared(hosts: Option<&[HostGlob]>, url: &Url) -> Result<(), Refused> {
    match hosts {
        Some(hosts) if !hosts.iter().any(|glob| glob.matches_url(url)) => {
            Err(Refused::Undeclared(url.host_str().unwrap_or_default().into()))
        }
        _ => Ok(()),
    }
}

impl Client {
    pub fn guarded(role: Role, allow_private_urls: bool) -> Result<Self, Error> {
        Self::with_resolver(role, allow_private_urls, Arc::new(System))
    }

    pub fn guarded_no_follow(role: Role, allow_private_urls: bool) -> Result<Self, Error> {
        Self::build(Allow::user(role, allow_private_urls), Arc::new(System), None, false)
    }

    pub fn for_plugin(hosts: &[HostGlob], follow: bool) -> Result<Self, Error> {
        Self::for_plugin_with_resolver(hosts, follow, Arc::new(System))
    }

    pub fn for_plugin_with_resolver(
        hosts: &[HostGlob],
        follow: bool,
        resolver: Arc<dyn Resolve>,
    ) -> Result<Self, Error> {
        Self::build(Allow::Public, resolver, Some(hosts.into()), follow)
    }

    pub fn with_resolver(role: Role, allow_private_urls: bool, resolver: Arc<dyn Resolve>) -> Result<Self, Error> {
        Self::build(Allow::user(role, allow_private_urls), resolver, None, true)
    }

    pub fn guarded_with(role: Role, allow_private_urls: bool, extra: IpAddr) -> Result<Self, Error> {
        let allow = match Allow::user(role, allow_private_urls) {
            Allow::Public => Allow::PublicOr(extra),
            other => other,
        };
        Self::build(allow, Arc::new(System), None, true)
    }

    pub fn trusted(addr: SocketAddr) -> Result<Self, Error> {
        Self::build(Allow::Only(addr), Arc::new(System), None, true)
    }

    pub fn trusted_no_follow(addr: SocketAddr) -> Result<Self, Error> {
        Self::build(Allow::Only(addr), Arc::new(System), None, false)
    }

    fn build(
        allow: Allow,
        resolver: Arc<dyn Resolve>,
        hosts: Option<Arc<[HostGlob]>>,
        follow: bool,
    ) -> Result<Self, Error> {
        let redirect_hosts = hosts.clone();
        let redirect = if follow {
            Policy::custom(move |attempt| {
                if attempt.previous().len() > MAX_REDIRECTS {
                    return attempt.error("too many redirects");
                }
                match allow.url(attempt.url()).and_then(|()| declared(redirect_hosts.as_deref(), attempt.url())) {
                    Ok(()) => attempt.follow(),
                    Err(refused) => attempt.error(refused),
                }
            })
        } else {
            Policy::none()
        };
        let http = reqwest::Client::builder()
            .no_proxy()
            .dns_resolver(Guard { inner: resolver, allow })
            .redirect(redirect)
            .build()
            .map_err(Error::Http)?;
        Ok(Self { http, allow, hosts })
    }

    pub async fn execute(&self, request: Request) -> Result<Response, Error> {
        self.allow.url(request.url())?;
        declared(self.hosts.as_deref(), request.url())?;
        Ok(self.http.execute(request).await?)
    }

    pub async fn get(&self, url: &str) -> Result<Response, Error> {
        self.execute(Request::new(Method::GET, Url::parse(url)?)).await
    }

    pub async fn head(&self, url: &str) -> Result<Response, Error> {
        self.execute(Request::new(Method::HEAD, Url::parse(url)?)).await
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    struct Loopback;

    impl Resolve for Loopback {
        fn resolve(&self, _: Name) -> Resolving {
            Box::pin(async { Ok(Box::new(std::iter::once(SocketAddr::from(([127, 0, 0, 1], 0)))) as Addrs) })
        }
    }

    async fn redirecting() -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = stream.read(&mut [0; 4096]).await;
                let response = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://other.test:{port}/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        (port, accepted)
    }

    fn plugin(follow: bool) -> Client {
        Client::build(Allow::Any, Arc::new(Loopback), Some(["a.test".parse().unwrap()].into()), follow).unwrap()
    }

    #[tokio::test]
    async fn a_redirect_to_an_undeclared_host_is_refused() {
        let (port, _) = redirecting().await;
        match plugin(true).get(&format!("http://a.test:{port}/")).await {
            Err(Error::Refused(refused)) => assert_eq!(refused, Refused::Undeclared("other.test".into())),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn an_unfollowed_redirect_returns_its_location_without_connecting() {
        let (port, accepted) = redirecting().await;
        let response = plugin(false).get(&format!("http://a.test:{port}/")).await.unwrap();
        assert_eq!(response.status(), StatusCode::FOUND);
        assert_eq!(response.headers()[header::LOCATION], format!("http://other.test:{port}/").as_str());
        assert_eq!(accepted.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn the_named_private_address_passes_and_another_does_not() {
        let allow = Allow::PublicOr(IpAddr::from([192, 168, 1, 5]));
        assert_eq!(allow.ip(IpAddr::from([192, 168, 1, 5])), Ok(()));
        assert_eq!(allow.ip(IpAddr::from([8, 8, 8, 8])), Ok(()));
        assert!(matches!(allow.ip(IpAddr::from([192, 168, 1, 6])), Err(Refused::Address(_))));
        assert!(matches!(allow.ip(IpAddr::from([127, 0, 0, 1])), Err(Refused::Address(_))));
    }
}
