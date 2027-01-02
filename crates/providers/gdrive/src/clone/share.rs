//! Turns share links into Drive links. `is_share_link`: detects them; `resolve`: picks `filepress`, `gdflix` or
//! `sharer`; `web_drive`: only a plain Drive web link is accepted, so a site's prefix can't pick credentials.

use rmlx_net::header::{CONTENT_TYPE, REFERER, SET_COOKIE};
use rmlx_net::{Client, Error as NetError, Method, Request, Response, Url, header};
use rmlx_types::TaskError;
use serde_json::{Value, json};

const AGENT: &str = "Mozilla/5.0 (Windows; U; Windows NT 5.1; en-US) AppleWebKit/534.10 (KHTML, like Gecko) Chrome/7.0.548.0 Safari/534.10";

pub(crate) fn is_share_link(link: &str) -> bool {
    let Some(rest) = link.strip_prefix("https://").or_else(|| link.strip_prefix("http://")) else { return false };
    let nonblank = |tail: &str| tail.chars().next().is_some_and(|c| !c.is_whitespace());
    let mut from = 0;
    while let Some(at) = rest[from..].find(".gdtot.") {
        let start = from + at;
        if start >= 1 && nonblank(&rest[start + 7..]) {
            return true;
        }
        from = start + 7;
    }
    ["filepress", "filebee", "appdrive", "gdflix"]
        .into_iter()
        .any(|site| rest.strip_prefix(site).is_some_and(|after| after.starts_with('.') && nonblank(&after[1..])))
}

pub(crate) async fn resolve(http: &Client, url: &str) -> Result<String, TaskError> {
    let fail = |text: String| TaskError::with_args("ul_gdrive.share", &[("error", &text)], text.clone());
    let host = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .ok_or_else(|| fail("ERROR: Invalid URL".into()))?;
    tracing::info!(%host, "resolving a share link");
    let made = if host.contains("gdflix") {
        gdflix(http, url).await
    } else if host.contains("filepress") || host.contains("filebee") {
        filepress(http, url).await
    } else {
        sharer(http, url).await
    }
    .map_err(fail)?;
    if !web_drive(&made) {
        let host = Url::parse(&made).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_else(|| made.clone());
        return Err(fail(format!("ERROR: Not a Google Drive link: {host}")));
    }
    Ok(made)
}

async fn filepress(http: &Client, url: &str) -> Result<String, String> {
    let part = url.rsplit('/').next().unwrap_or_default();
    let page = http.get(&format!("https://filebee.xyz/file/{part}")).await.map_err(net_error)?;
    let raw = page.url().clone();
    let base = format!("{}://{}", raw.scheme(), raw.host_str().unwrap_or_default());
    let id = raw.path().rsplit('/').next().unwrap_or_default();
    let first =
        api(http, &format!("{base}/api/file/downlaod/"), &base, &json!({"id": id, "method": "publicDownlaod"})).await?;
    let data = first.get("data").filter(|v| !v.is_null()).ok_or("ERROR: KeyError")?;
    let second =
        api(http, &format!("{base}/api/file/downlaod2/"), &base, &json!({"id": data, "method": "publicDownlaod"}))
            .await?;
    let Some(data) = second.get("data").filter(|v| !v.is_null()) else {
        let status = second.get("statusText").and_then(Value::as_str).unwrap_or("KeyError");
        return Err(format!("ERROR: {status}"));
    };
    let data = data.as_str().map_or_else(|| data.to_string(), str::to_owned);
    Ok(format!("https://drive.google.com/uc?id={data}&export=download"))
}

async fn api(http: &Client, url: &str, referer: &str, body: &Value) -> Result<Value, String> {
    let mut request = Request::new(Method::POST, Url::parse(url).map_err(|_| "ERROR: InvalidURL".to_owned())?);
    request.headers_mut().insert(CONTENT_TYPE, header::HeaderValue::from_static("application/json"));
    let referer = header::HeaderValue::from_str(referer).map_err(|_| "ERROR: InvalidURL".to_owned())?;
    request.headers_mut().insert(REFERER, referer);
    *request.body_mut() = Some(body.to_string().into());
    let answer = http.execute(request).await.map_err(net_error)?;
    let text = answer.text().await.map_err(net_error)?;
    serde_json::from_str(&text).map_err(|_| "ERROR: JSONDecodeError".to_owned())
}

async fn gdflix(http: &Client, url: &str) -> Result<String, String> {
    if url.contains("/pack/") {
        return Err("ERROR: gdflix packs can't be cloned".into());
    }
    let page = http.get(url).await.map_err(net_error)?;
    let html = page.text().await.map_err(net_error)?;
    let instant = a_href(&html, "instant").ok_or("ERROR: Instant DL link not found")?;
    let answer = http.get(&instant).await.map_err(net_error)?;
    let location = answer.url().as_str();
    if location == instant {
        return Err("ERROR: File Not Found or Expired".into());
    }
    let url = Url::parse(location).ok();
    let query = url.as_ref().and_then(|u| u.query_pairs().find(|(k, _)| k == "url").map(|(_, v)| v.into_owned()));
    Ok(query.unwrap_or_else(|| location.to_owned()))
}

async fn sharer(http: &Client, url: &str) -> Result<String, String> {
    let page = http.get(url).await.map_err(net_error)?;
    let url = page.url().clone();
    let mut request = Request::new(Method::GET, url.clone());
    request.headers_mut().insert("useragent", header::HeaderValue::from_static(AGENT));
    let res = http.execute(request).await.map_err(net_error)?;
    let cookies = cookies(&res);
    let html = res.text().await.map_err(net_error)?;
    let key = key(&html).ok_or("ERROR: Key not found!")?.to_owned();
    if !has_direct_button(&html) {
        return Err("ERROR: This link don't have direct download button".into());
    }
    let boundary = boundary();
    let field = |name: &str, value: &str| {
        format!(
            "------WebKitFormBoundary{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        )
    };
    let body = format!(
        "{}{}{}------WebKitFormBoundary{boundary}--\r\n",
        field("action", "direct"),
        field("key", &key),
        field("action_token", "")
    );
    let mut request = Request::new(Method::POST, url.clone());
    let headers = request.headers_mut();
    let kind =
        header::HeaderValue::from_str(&format!("multipart/form-data; boundary=----WebKitFormBoundary{boundary}"));
    headers.insert(CONTENT_TYPE, kind.map_err(|_| "ERROR: InvalidURL".to_owned())?);
    headers.insert(
        "x-token",
        header::HeaderValue::from_str(url.host_str().unwrap_or_default())
            .map_err(|_| "ERROR: InvalidURL".to_owned())?,
    );
    headers.insert("useragent", header::HeaderValue::from_static(AGENT));
    if !cookies.is_empty() {
        headers.insert(
            header::COOKIE,
            header::HeaderValue::from_str(&cookies).map_err(|_| "ERROR: InvalidURL".to_owned())?,
        );
    }
    *request.body_mut() = Some(body.into());
    let answer = http.execute(request).await.map_err(net_error)?;
    let text = answer.text().await.map_err(net_error)?;
    let answer: Value = serde_json::from_str(&text).map_err(|_| "ERROR: JSONDecodeError".to_owned())?;
    let Some(link) = answer.get("url").and_then(Value::as_str) else {
        return Err("ERROR: Drive Link not found, Try in your browser".into());
    };
    if is_gdrive_link(link) {
        return Ok(link.to_owned());
    }
    let page = http.get(link).await.map_err(net_error)?;
    let html = page.text().await.map_err(net_error)?;
    a_href(&html, "btn")
        .filter(|href| is_gdrive_link(href))
        .ok_or_else(|| "ERROR: Drive Link not found, Try in your browser".into())
}

fn key(html: &str) -> Option<&str> {
    let at = html.find("\"key\",")?;
    let rest = html[at + 6..].trim_start().strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn has_direct_button(html: &str) -> bool {
    let mut at = 0;
    while let Some(found) = html[at..].find("<button") {
        let start = at + found;
        let Some(end) = html[start..].find('>') else { return false };
        at = start + end;
        if !html[start + 7..at].starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            continue;
        }
        let tag = &html[start..at];
        if tag.contains("id=\"drc\"") || tag.contains("id='drc'") {
            return true;
        }
    }
    false
}

fn a_href(html: &str, needle: &str) -> Option<String> {
    let mut at = 0;
    while let Some(found) = html[at..].find("<a") {
        let start = at + found;
        let end = html[start..].find('>')?;
        at = start + end;
        let tag = &html[start + 2..at];
        if !tag.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            continue;
        }
        let Some(href) = attr(tag, "href") else { continue };
        let held =
            if needle == "btn" { attr(tag, "class").is_some_and(|c| c.contains("btn")) } else { href.contains(needle) };
        if held {
            return Some(href.to_owned());
        }
    }
    None
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=");
    let mut from = 0;
    loop {
        let at = from + tag[from..].find(&needle)?;
        if at == 0 || tag[..at].ends_with(char::is_whitespace) {
            let rest = tag[at + needle.len()..].trim_start();
            let quoted = |c: char| rest.strip_prefix(c).and_then(|v| v.find(c).map(|end| &v[..end]));
            return Some(
                quoted('"')
                    .or_else(|| quoted('\''))
                    .unwrap_or_else(|| rest.split([' ', '\t', '\n', '\r', '>']).next().unwrap_or_default()),
            );
        }
        from = at + needle.len();
    }
}

fn cookies(response: &Response) -> String {
    response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok()?.split(';').next().map(|pair| pair.trim().to_owned()))
        .collect::<Vec<_>>()
        .join("; ")
}

fn boundary() -> String {
    use std::fmt::Write as _;
    let mut bytes = [0u8; 16];
    let _ = aws_lc_rs::rand::fill(&mut bytes);
    let mut hex = String::with_capacity(32);
    let _ = bytes.iter().try_for_each(|b| write!(hex, "{b:02x}"));
    hex
}

fn web_drive(link: &str) -> bool {
    Url::parse(link)
        .ok()
        .filter(|u| matches!(u.scheme(), "https" | "http"))
        .is_some_and(|u| matches!(u.host_str(), Some("drive.google.com" | "drive.usercontent.google.com")))
}

fn is_gdrive_link(link: &str) -> bool {
    link.contains("drive.google.com") || link.contains("drive.usercontent.google.com")
}

fn net_error(error: impl Into<NetError>) -> String {
    let kind = match error.into() {
        NetError::Url(_) => "InvalidURL",
        NetError::Refused(_) => "ConnectionError",
        NetError::Http(e) if e.is_redirect() => "TooManyRedirects",
        NetError::Http(e) if e.is_timeout() => "ReadTimeout",
        NetError::Http(_) => "ConnectionError",
    };
    format!("ERROR: {kind}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_links_and_the_rest() {
        for link in [
            "https://new.gdtot.dad/file/123",
            "http://new.gdtot.dad/1",
            "https://a.gdtot.dad",
            "https://appdrive.link/file/x",
            "https://gdflix.xyz/file/1",
            "https://filepress.me/x",
            "https://filebee.xyz/file/1abc",
        ] {
            assert!(is_share_link(link), "{link}");
        }
        for link in [
            "https://gdtot.dad/file/123",
            "https://example.com/x",
            "https://x.gdtot.",
            "https://xfilepress.me/x",
            "new.gdtot.dad/file/123",
        ] {
            assert!(!is_share_link(link), "{link}");
        }
    }

    #[test]
    fn sharer_reads_the_page_it_scrapes() {
        let page = r#"<button id="drc">Direct</button>
<script>formData = ["key",  "9f8e7d"];</script>
<a class="btn btn-dl" href="https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz012345/view">Drive</a>"#;
        assert_eq!(key(page), Some("9f8e7d"));
        assert!(has_direct_button(page));
        assert_eq!(
            a_href(page, "btn").as_deref(),
            Some("https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz012345/view")
        );

        let bare = "<a href='/instant/1'>instant</a>";
        assert_eq!(a_href(bare, "instant").as_deref(), Some("/instant/1"));
        assert_eq!(key("<script>no key here</script>"), None);
        assert!(!has_direct_button(r#"<button class="btn">no</button>"#));
        assert_eq!(a_href(r#"<a href="https://example.com/x">x</a>"#, "btn"), None);
    }

    #[test]
    fn only_a_web_drive_link_is_cloned() {
        assert!(web_drive("https://drive.google.com/uc?id=1&export=download"));
        for link in
            ["sa:https://drive.google.com/x", "https://drive.google.com.evil.io/x", "https://evil.io/?drive.google.com"]
        {
            assert!(!web_drive(link), "{link}");
        }
    }
}
