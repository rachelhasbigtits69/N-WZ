// A request builder over the plugin `http` import. `Request`: `get`, `post`, headers, body, file, `zeros`, `discard`,
// `save_to`, `no_follow`, `timeout`, `send`; `Response::text`.

//! Web requests, for hosts in the plugin's `net:` permissions.
//!
//! ```rust,no_run
//! use std::time::Duration;
//!
//! use rmlx_plugin_api::http::Request;
//! use rmlx_plugin_api::types::Error;
//!
//! fn version() -> Result<String, Error> {
//!     let answer = Request::get("https://api.example.com/version").timeout(Duration::from_secs(20)).send()?;
//!     if answer.status != 200 {
//!         return Err(Error::failed("plugin_failed", format!("the site answered {}", answer.status)));
//!     }
//!     Ok(answer.text())
//! }
//! ```
//!
//! See the [guide's page about HTTP](crate::guide::http).

use std::time::Duration;

#[doc(inline)]
pub use crate::resolver::rmlx::plugin::http::*;

impl Request {
    /// A request with nothing set but its method and address. It follows redirects and keeps the body in memory.
    #[must_use]
    pub fn new(method: Method, url: &str) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: Body::Empty,
            sink: Sink::Bytes,
            save_to: None,
            timeout_ms: None,
            follow_redirects: true,
        }
    }

    /// A `GET` request.
    #[must_use]
    pub fn get(url: &str) -> Self {
        Self::new(Method::Get, url)
    }

    /// A `POST` request. Add what to send with [`body`](Self::body) or [`file`](Self::file).
    #[must_use]
    pub fn post(url: &str) -> Self {
        Self::new(Method::Post, url)
    }

    /// Adds a header. Calling it twice with one name sends both.
    #[must_use]
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Sends these bytes or this text. It sets no `Content-Type`: add the header if the site needs one.
    #[must_use]
    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = Body::Bytes(body.into());
        self
    }

    /// Streams an open file from disk, from the handle's position to the end. Replaces [`body`](Self::body).
    #[must_use]
    pub fn file(mut self, file: FileHandle) -> Self {
        self.body = Body::File(file);
        self
    }

    /// Sends `len` zero bytes, for a speed test.
    #[must_use]
    pub fn zeros(mut self, len: u64) -> Self {
        self.body = Body::Zeros(len);
        self
    }

    /// Counts the response body in [`Response::received`] and drops it.
    #[must_use]
    pub fn discard(mut self) -> Self {
        self.sink = Sink::Discard;
        self
    }

    /// Writes the response's body to a file that is open for writing, whatever the status is. [`Response::body`] is
    /// then empty.
    #[must_use]
    pub fn save_to(mut self, file: FileHandle) -> Self {
        self.save_to = Some(file);
        self
    }

    /// Returns a redirect itself. Its target is in the `location` header.
    #[must_use]
    pub fn no_follow(mut self) -> Self {
        self.follow_redirects = false;
        self
    }

    /// Ends the request with [`ErrorKind::Timeout`](crate::types::ErrorKind::Timeout) after this long. Set one: a
    /// plugin that works on a task has no other limit.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout_ms = Some(u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX));
        self
    }

    /// Sends the request.
    ///
    /// # Errors
    ///
    /// Only when there is no answer: a host that isn't in `permissions`, a private address, a timeout, a broken
    /// connection, or a body over 16 MiB kept in memory. A 404 or 500 is an `Ok`: look at [`Response::status`].
    pub fn send(self) -> Result<Response, Error> {
        send(&self)
    }
}

impl Response {
    /// The body as text. Bytes that are not UTF-8 are replaced.
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}
