//! Telegraph pages through the guarded client, built as nodes from plain text; no HTML is parsed. `text`, `tag`, `br`,
//! `link`: build the page nodes; `Telegraph::publish`: creates linked pages and returns the first path; `call`: form
//! POST that waits out flood limits; `nav`: links to the page before and after.

use std::time::Duration;

use rmlx_net::{Client, Method, Request, Url, header};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::OnceCell;
use tracing::warn;

pub type Node = Value;

const FLOOD_RETRIES: usize = 5;
const MAX_FLOOD_WAIT: u64 = 30;
const TIMEOUT: Duration = Duration::from_secs(20);

#[must_use]
pub fn text(text: impl Into<String>) -> Node {
    Value::String(text.into())
}

#[must_use]
pub fn tag(name: &str, children: Vec<Node>) -> Node {
    json!({ "tag": name, "children": children })
}

#[must_use]
pub fn br() -> Node {
    json!({ "tag": "br" })
}

#[must_use]
pub fn link(href: &str, children: Vec<Node>) -> Node {
    json!({ "tag": "a", "attrs": { "href": href }, "children": children })
}

#[derive(Debug, Error)]
pub enum TelegraphError {
    #[error(transparent)]
    Http(#[from] rmlx_net::Error),
    #[error("telegraph: {0}")]
    Api(String),
}

#[derive(Debug)]
pub struct Telegraph {
    http: Client,
    api: String,
    author_name: String,
    author_url: String,
    token: OnceCell<String>,
}

impl Telegraph {
    #[must_use]
    pub fn new(http: Client, api: impl Into<String>, author_name: String, author_url: String) -> Self {
        Self { http, api: api.into(), author_name, author_url, token: OnceCell::new() }
    }

    pub async fn publish(&self, title: &str, pages: &[Vec<Node>]) -> Result<String, TelegraphError> {
        let mut paths = Vec::with_capacity(pages.len());
        for page in pages {
            paths.push(self.page("createPage", title, page).await?);
        }
        if paths.len() > 1 {
            for (n, (page, path)) in pages.iter().zip(&paths).enumerate() {
                let mut page = page.clone();
                page.extend(nav(&paths, n));
                self.page(&format!("editPage/{path}"), title, &page).await?;
            }
        }
        paths.into_iter().next().ok_or_else(|| TelegraphError::Api("no page".into()))
    }

    async fn page(&self, method: &str, title: &str, content: &[Node]) -> Result<String, TelegraphError> {
        let token = self.token().await?;
        let content = Value::from(content.to_vec()).to_string();
        let params = [
            ("access_token", token),
            ("title", title),
            ("author_name", &self.author_name),
            ("author_url", &self.author_url),
            ("content", &content),
        ];
        let result = self.call(method, &params).await?;
        result["path"].as_str().map(str::to_owned).ok_or_else(|| TelegraphError::Api("no page path".into()))
    }

    async fn token(&self) -> Result<&str, TelegraphError> {
        let token = self
            .token
            .get_or_try_init(|| async {
                let short_name = format!("{:010x}", getrandom::u64().unwrap_or_default() & 0xff_ffff_ffff);
                let params = [
                    ("short_name", short_name.as_str()),
                    ("author_name", &self.author_name),
                    ("author_url", &self.author_url),
                ];
                let result = self.call("createAccount", &params).await?;
                result["access_token"]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| TelegraphError::Api("no access token".into()))
            })
            .await?;
        Ok(token)
    }

    async fn call(&self, method: &str, params: &[(&str, &str)]) -> Result<Value, TelegraphError> {
        let url = Url::parse(&format!("{}/{method}", self.api)).map_err(rmlx_net::Error::from)?;
        let mut form = url.clone();
        form.query_pairs_mut().extend_pairs(params);
        let body = form.query().unwrap_or_default().to_owned();
        for _ in 0..FLOOD_RETRIES {
            let mut request = Request::new(Method::POST, url.clone());
            request
                .headers_mut()
                .insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/x-www-form-urlencoded"));
            *request.body_mut() = Some(body.clone().into());
            *request.timeout_mut() = Some(TIMEOUT);
            let response = self.http.execute(request).await?;
            let bytes = response.bytes().await.map_err(rmlx_net::Error::from)?;
            let answer: Value = serde_json::from_slice(&bytes).map_err(|e| TelegraphError::Api(e.to_string()))?;
            if answer["ok"] == true {
                return Ok(answer["result"].clone());
            }
            let error = answer["error"].as_str().unwrap_or_default();
            let wait = error.strip_prefix("FLOOD_WAIT_").and_then(|s| s.parse::<u64>().ok());
            let Some(wait) = wait.filter(|w| *w <= MAX_FLOOD_WAIT) else {
                return Err(TelegraphError::Api(error.into()));
            };
            warn!(wait, "Telegraph flood control: waiting");
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
        Err(TelegraphError::Api("flood control".into()))
    }
}

fn nav(paths: &[String], n: usize) -> Vec<Node> {
    let page = |n: usize, label: String| link(&format!("https://telegra.ph/{}", paths[n]), vec![text(label)]);
    let mut out = Vec::new();
    if n > 0 {
        out.push(tag("b", vec![page(n - 1, format!("‹ {n}"))]));
    }
    if n + 1 < paths.len() {
        out.push(text(format!("  {}/{}  ", n + 1, paths.len())));
        out.push(tag("b", vec![page(n + 1, format!("{} ›", n + 2))]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::nav;

    #[test]
    fn pages_link_both_ways() {
        let paths: Vec<String> = ["a", "b", "c"].map(String::from).into();
        let hrefs = |n| {
            let nodes = serde_json::to_string(&nav(&paths, n)).unwrap();
            ["a", "b", "c"].iter().filter(|p| nodes.contains(&format!("telegra.ph/{p}\""))).copied().collect::<Vec<_>>()
        };
        assert_eq!(hrefs(0), ["b"]);
        assert_eq!(hrefs(1), ["a", "c"]);
        assert_eq!(hrefs(2), ["b"]);
    }
}
