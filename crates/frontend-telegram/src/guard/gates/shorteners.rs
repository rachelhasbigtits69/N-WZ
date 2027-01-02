//! Shortener APIs for `shortener.txt` domains. `api`: picks one by domain; `request`: builds the call, over HTTPS so
//! keys aren't sent in clear; `short_link`: reads the answer, rejecting error pages; `linkvertise`: builds its link
//! without a call.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rmlx_net::{Method, Request, Url, header};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Api {
    ShorteSt,
    Linkvertise,
    Bitly,
    Ouo,
    Cuttly,
    Generic,
}

const QUOTE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~').remove(b'/');
const FORM: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~');

pub(super) fn api(domain: &str) -> Api {
    if domain.contains("shorte.st") {
        Api::ShorteSt
    } else if domain.contains("linkvertise") {
        Api::Linkvertise
    } else if domain.contains("bitly.com") {
        Api::Bitly
    } else if domain.contains("ouo.io") {
        Api::Ouo
    } else if domain.contains("cutt.ly") {
        Api::Cuttly
    } else {
        Api::Generic
    }
}

pub(super) fn request(kind: Api, domain: &str, key: &str, long: &str) -> Option<Request> {
    Some(match kind {
        Api::Linkvertise => return None,
        Api::ShorteSt => {
            let mut request = Request::new(Method::PUT, Url::parse("https://api.shorte.st/v1/data/url").ok()?);
            request.headers_mut().insert("public-api-token", header::HeaderValue::from_str(key).ok()?);
            request
                .headers_mut()
                .insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/x-www-form-urlencoded"));
            let quoted = utf8_percent_encode(long, QUOTE).to_string();
            *request.body_mut() = Some(format!("urlToShorten={}", utf8_percent_encode(&quoted, FORM)).into());
            request
        }
        Api::Bitly => {
            let mut request = Request::new(Method::POST, Url::parse("https://api-ssl.bit.ly/v4/shorten").ok()?);
            request
                .headers_mut()
                .insert(header::AUTHORIZATION, header::HeaderValue::from_str(&format!("Bearer {key}")).ok()?);
            request.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/json"));
            *request.body_mut() = Some(serde_json::json!({ "long_url": long }).to_string().into());
            request
        }
        Api::Ouo => {
            let url = Url::parse_with_params(&format!("https://ouo.io/api/{key}"), [("s", long)]).ok()?;
            Request::new(Method::GET, url)
        }
        Api::Cuttly => {
            let url = Url::parse_with_params("https://cutt.ly/api/api.php", [("key", key), ("short", long)]).ok()?;
            Request::new(Method::GET, url)
        }
        Api::Generic => {
            let url = Url::parse_with_params(&format!("https://{domain}/api"), [("api", key), ("url", long)]).ok()?;
            Request::new(Method::GET, url)
        }
    })
}

pub(super) fn short_link(kind: Api, body: &[u8]) -> Option<String> {
    let json = serde_json::from_slice::<serde_json::Value>(body).ok();
    let link = match kind {
        Api::Ouo => std::str::from_utf8(body).ok().map(str::trim).filter(|t| t.starts_with("http")).map(str::to_owned),
        Api::Linkvertise => None,
        Api::ShorteSt | Api::Generic => json?.get("shortenedUrl")?.as_str().map(str::to_owned),
        Api::Bitly => json?.get("link")?.as_str().map(str::to_owned),
        Api::Cuttly => json?.get("url")?.get("shortLink")?.as_str().map(str::to_owned),
    };
    link.filter(|link| !link.is_empty())
}

pub(super) fn linkvertise(key: &str, long: &str) -> Option<String> {
    const HOSTS: [&str; 4] = ["link-to.net", "up-to-down.net", "direct-link.net", "file-link.net"];
    let host = HOSTS[getrandom::u32().ok()? as usize % HOSTS.len()];
    let number = (getrandom::u64().ok()? >> 11) as f64 / (1u64 << 53) as f64 * 1000.0;
    let encoded = STANDARD.encode(long);
    let target = utf8_percent_encode(&encoded, QUOTE);
    Some(format!("https://{host}/{key}/{number}/dynamic?r={target}"))
}

#[cfg(test)]
mod tests;
