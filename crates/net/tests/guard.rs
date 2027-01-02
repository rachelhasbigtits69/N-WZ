//! Tests the guarded client's refusal of schemes, private addresses, rebinding names, redirects and undeclared plugin
//! hosts.

#![cfg(test)]

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use rmlx_net::dns::{Addrs, Name, Resolve, Resolving};
use rmlx_net::{Client, Error, Method, Refused, Request, Url, check_scheme};
use rmlx_types::Role;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const OK: &str = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

struct Fake(IpAddr);

impl Resolve for Fake {
    fn resolve(&self, _: Name) -> Resolving {
        let addr = SocketAddr::new(self.0, 0);
        Box::pin(async move { Ok(Box::new(std::iter::once(addr)) as Addrs) })
    }
}

fn loopback() -> Arc<dyn Resolve> {
    Arc::new(Fake("127.0.0.1".parse().unwrap()))
}

async fn fixture(response: &'static str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0; 4096];
            let _ = stream.read(&mut buf).await;
            let _ = stream.write_all(response.as_bytes()).await;
        }
    });
    addr
}

fn refused(result: Result<rmlx_net::Response, Error>) -> Refused {
    match result {
        Err(Error::Refused(refused)) => refused,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn scheme_allowlist() {
    let check = |link: &str, declared: &[&str]| check_scheme(&Url::parse(link).unwrap(), declared);
    for link in ["http://a.test/", "https://a.test/", "ftp://a.test/f", "magnet:?xt=urn:btih:abc"] {
        assert_eq!(check(link, &[]), Ok(()));
    }
    assert_eq!(check("file:///etc/passwd", &[]), Err(Refused::Scheme("file".into())));
    assert_eq!(check("mega://x", &[]), Err(Refused::Scheme("mega".into())));
    assert_eq!(check("mega://x", &["mega"]), Ok(()));
}

#[tokio::test]
async fn client_refuses_file_scheme() {
    let client = Client::with_resolver(Role::Owner, true, loopback()).unwrap();
    assert_eq!(refused(client.get("file:///etc/passwd").await), Refused::Scheme("file".into()));
}

#[tokio::test]
async fn name_resolving_to_loopback_is_refused_for_users() {
    let port = fixture(OK).await.port();
    let url = format!("http://fixture.test:{port}/");
    let user = Client::with_resolver(Role::User, false, loopback()).unwrap();
    assert_eq!(refused(user.get(&url).await), Refused::Address("127.0.0.1".parse().unwrap()));

    for (role, allow_private_urls) in [(Role::Owner, false), (Role::User, true)] {
        let client = Client::with_resolver(role, allow_private_urls, loopback()).unwrap();
        assert_eq!(client.get(&url).await.unwrap().status(), 200);
    }
}

#[tokio::test]
async fn ip_literals_are_checked_without_the_resolver() {
    let client = Client::with_resolver(Role::User, false, Arc::new(Fake("8.8.8.8".parse().unwrap()))).unwrap();
    for (url, ip) in [("http://[::ffff:10.0.0.1]/", "::ffff:10.0.0.1"), ("http://0x7f.1/", "127.0.0.1")] {
        assert_eq!(refused(client.get(url).await), Refused::Address(ip.parse().unwrap()));
    }
}

#[tokio::test]
async fn trusted_client_reaches_only_its_address() {
    let addr = fixture(OK).await;
    let client = Client::trusted(addr).unwrap();
    assert_eq!(client.get(&format!("http://{addr}/")).await.unwrap().status(), 200);
    assert_eq!(refused(client.get(&format!("http://localhost:{}/", addr.port())).await), Refused::Untrusted);
    assert_eq!(refused(client.get(&format!("http://127.0.0.1:{}/", addr.port() ^ 1)).await), Refused::Untrusted);
}

#[tokio::test]
async fn the_no_follow_client_answers_a_redirect_as_it_is() {
    let addr = fixture(
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://elsewhere.invalid/v1/messages\r\n\
         Content-Length: 0\r\nConnection: close\r\n\r\n",
    )
    .await;
    let client = Client::guarded_no_follow(Role::Owner, false).unwrap();
    let response = client.get(&format!("http://{addr}/v1/messages")).await.unwrap();
    assert_eq!(response.status(), 307);
}

#[tokio::test]
async fn redirect_to_metadata_is_refused() {
    let addr = fixture(
        "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\n\
         Content-Length: 0\r\nConnection: close\r\n\r\n",
    )
    .await;
    let client = Client::trusted(addr).unwrap();
    assert_eq!(
        refused(client.get(&format!("http://{addr}/")).await),
        Refused::Address("169.254.169.254".parse().unwrap())
    );
}

#[tokio::test]
async fn a_request_is_checked_when_it_runs() {
    let addr = fixture(OK).await;
    let client = Client::with_resolver(Role::User, false, loopback()).unwrap();
    let mut request = Request::new(Method::GET, Url::parse("http://93.184.215.14/").unwrap());
    *request.url_mut() = Url::parse(&format!("http://{addr}/")).unwrap();
    assert_eq!(refused(client.execute(request).await), Refused::Address("127.0.0.1".parse().unwrap()));
}

#[tokio::test]
async fn no_spelling_of_loopback_reaches_it() {
    let p = fixture(OK).await.port();
    let client = Client::with_resolver(Role::User, false, loopback()).unwrap();
    for url in [
        format!("http://2130706433:{p}/"),
        format!("http://017700000001:{p}/"),
        format!("http://0177.0.0.1:{p}/"),
        format!("http://0x7f000001:{p}/"),
        format!("http://127.1:{p}/"),
        format!("http://127.0.0.1.:{p}/"),
        format!("http://%31%32%37.0.0.1:{p}/"),
        format!("http://8.8.8.8:80@127.0.0.1:{p}/"),
        format!("http://0:{p}/"),
        format!("http://localhost:{p}/"),
        format!("http://[::ffff:7f00:1]:{p}/"),
        format!("http://[::127.0.0.1]:{p}/"),
        format!("http://[::1]:{p}/"),
        format!("http://[64:ff9b::7f00:1]:{p}/"),
        format!("http://[2002:7f00:1::]:{p}/"),
        format!("http://[::ffff:0:7f00:1]:{p}/"),
        format!("http:/127.0.0.1:{p}/"),
        format!(r"http:\\127.0.0.1:{p}/"),
    ] {
        assert!(client.get(&url).await.is_err(), "{url} reached loopback");
    }
}

#[tokio::test]
async fn a_plugin_reaches_only_declared_public_hosts() {
    let hosts = ["fixture.test".parse().unwrap(), "*.example.com".parse().unwrap()];
    let client = Client::for_plugin_with_resolver(&hosts, true, Arc::new(Fake("10.0.0.1".parse().unwrap()))).unwrap();
    assert_eq!(refused(client.get("http://fixture.test/").await), Refused::Address("10.0.0.1".parse().unwrap()));
    assert_eq!(refused(client.get("http://example.com.evil/").await), Refused::Undeclared("example.com.evil".into()));
    assert_eq!(refused(client.get("http://8.8.8.8/").await), Refused::Undeclared("8.8.8.8".into()));
}
