//! Tests each shortener's API choice, request shape and answer parsing.

use rmlx_net::{Method, Request};

use super::{Api, api, linkvertise, request, short_link};

const LONG: &str = "https://t.me/x";
const FORMED: &str = "https%3A%2F%2Ft.me%2Fx";
const SHORTED: &str = "https%253A%2F%2Ft.me%2Fx";

fn body(request: &Request) -> Option<&[u8]> {
    request.body().as_ref().and_then(|body| body.as_bytes())
}

#[test]
fn each_domain_form_picks_its_api() {
    let table = [
        ("shorte.st", Api::ShorteSt),
        ("api.shorte.st", Api::ShorteSt),
        ("linkvertise.com", Api::Linkvertise),
        ("bitly.com", Api::Bitly),
        ("ouo.io", Api::Ouo),
        ("cutt.ly", Api::Cuttly),
        ("sho.rt", Api::Generic),
    ];
    for (domain, kind) in table {
        assert_eq!(api(domain), kind, "{domain}");
    }
}

#[test]
fn each_answer_gives_its_short_link() {
    let table = [
        (Api::ShorteSt, br#"{"shortenedUrl":"https://shorte.st/x"}"#.as_slice(), Some("https://shorte.st/x")),
        (Api::Bitly, br#"{"link":"https://bit.ly/x"}"#.as_slice(), Some("https://bit.ly/x")),
        (Api::Cuttly, br#"{"url":{"shortLink":"https://cutt.ly/x"}}"#.as_slice(), Some("https://cutt.ly/x")),
        (Api::Ouo, b"https://ouo.io/x\n".as_slice(), Some("https://ouo.io/x")),
        (Api::Generic, br#"{"shortenedUrl":"https://sho.rt/x"}"#.as_slice(), Some("https://sho.rt/x")),
    ];
    for (kind, answer, link) in table {
        assert_eq!(short_link(kind, answer), link.map(str::to_owned), "{kind:?}");
        assert_eq!(short_link(kind, b""), None, "{kind:?}: an empty answer is a failed try");
    }
    for kind in [Api::ShorteSt, Api::Bitly, Api::Cuttly, Api::Generic] {
        assert_eq!(short_link(kind, b"{}"), None, "{kind:?}: a wrong-shaped answer is a failed try");
    }
    assert_eq!(short_link(Api::Ouo, b"  \n "), None, "ouo: only whitespace is empty");
}

#[test]
fn shorte_st_puts_the_token_header_and_the_doubly_encoded_form() {
    let request = request(Api::ShorteSt, "shorte.st", "KEY", LONG).unwrap();
    assert_eq!(request.method(), Method::PUT);
    assert_eq!(request.url().as_str(), "https://api.shorte.st/v1/data/url");
    assert_eq!(request.headers()["public-api-token"], "KEY");
    assert_eq!(request.headers()["content-type"], "application/x-www-form-urlencoded");
    assert_eq!(body(&request), Some(format!("urlToShorten={SHORTED}").as_bytes()));
}

#[test]
fn bitly_posts_the_bearer_and_the_long_url() {
    let request = request(Api::Bitly, "bitly.com", "KEY", LONG).unwrap();
    assert_eq!(request.method(), Method::POST);
    assert_eq!(request.url().as_str(), "https://api-ssl.bit.ly/v4/shorten");
    assert_eq!(request.headers()["authorization"], "Bearer KEY");
    assert_eq!(request.headers()["content-type"], "application/json");
    assert_eq!(body(&request), Some(br#"{"long_url":"https://t.me/x"}"#.as_slice()));
}

#[test]
fn ouo_cuttly_and_an_unknown_host_are_gets_with_the_key_in_the_url() {
    let ouo = request(Api::Ouo, "ouo.io", "KEY", LONG).unwrap();
    assert_eq!(ouo.method(), Method::GET);
    assert_eq!(ouo.url().as_str(), format!("https://ouo.io/api/KEY?s={FORMED}"));
    let cuttly = request(Api::Cuttly, "cutt.ly", "KEY", LONG).unwrap();
    assert_eq!(cuttly.method(), Method::GET);
    assert_eq!(cuttly.url().as_str(), format!("https://cutt.ly/api/api.php?key=KEY&short={FORMED}"));
    let generic = request(Api::Generic, "sho.rt", "KEY", LONG).unwrap();
    assert_eq!(generic.method(), Method::GET);
    assert_eq!(generic.url().as_str(), format!("https://sho.rt/api?api=KEY&url={FORMED}"));
}

#[test]
fn linkvertise_makes_no_call_and_builds_one_of_its_four_links() {
    assert!(request(Api::Linkvertise, "linkvertise.com", "KEY", LONG).is_none());
    let link = linkvertise("KEY", LONG).unwrap();
    let rest = link.strip_prefix("https://").unwrap();
    let (host, rest) = rest.split_once('/').unwrap();
    assert!(["link-to.net", "up-to-down.net", "direct-link.net", "file-link.net"].contains(&host), "{link}");
    let number = rest.strip_prefix("KEY/").unwrap().strip_suffix("/dynamic?r=aHR0cHM6Ly90Lm1lL3g%3D").unwrap();
    let number: f64 = number.parse().unwrap();
    assert!((0.0..1000.0).contains(&number), "{link}");
}
