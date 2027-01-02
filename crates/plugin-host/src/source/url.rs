//! Capped downloads of archives, release assets and indexes. `get`: sends the token only when `same_origin` with the
//! API host.

use rmlx_net::header::{ACCEPT, AUTHORIZATION, HeaderValue, USER_AGENT};
use rmlx_net::{Method, Request, Url};

use super::Sources;
use super::archive::MAX_ARCHIVE;
use crate::lifecycle::Error;

impl Sources {
    pub(super) async fn get(&self, url: &str, accept: &'static str) -> Result<Vec<u8>, Error> {
        let parsed = Url::parse(url).map_err(|e| Error::Refused(format!("{url} is not a URL: {e}")))?;
        let mut request = Request::new(Method::GET, parsed);
        let on_api = same_origin(request.url(), &self.api);
        let headers = request.headers_mut();
        headers.insert(ACCEPT, HeaderValue::from_static(accept));
        headers.insert(USER_AGENT, HeaderValue::from_static("rmlx"));
        if let Some(token) = self.token.as_ref().filter(|_| on_api) {
            let mut value = HeaderValue::try_from(format!("Bearer {}", token.expose()))
                .map_err(|_| Error::Refused("PLUGIN_GITHUB_TOKEN is not a valid header value".into()))?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        let mut response = self.client.execute(request).await?;
        if !response.status().is_success() {
            return Err(Error::Http(response.status().as_u16()));
        }
        let limit = MAX_ARCHIVE;
        if let Some(size) = response.content_length().filter(|&size| size > limit as u64) {
            return Err(Error::Refused(format!("the file is {size} bytes, the limit is {limit}")));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            body.extend_from_slice(&chunk);
            if body.len() > limit {
                return Err(Error::Refused(format!("the file is over the limit of {limit} bytes")));
            }
        }
        if body.is_empty() {
            return Err(Error::Refused("the download was empty".into()));
        }
        Ok(body)
    }
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme() && a.host_str() == b.host_str() && a.port_or_known_default() == b.port_or_known_default()
}
