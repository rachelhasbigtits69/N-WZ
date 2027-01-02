Web requests, with [`http::Request`](crate::http::Request). Each host needs a `net:` permission. The example
also uses `serde_json`.

```rust,no_run
use std::time::Duration;

use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::types::Error;

fn login(user: &str, password: &str) -> Result<String, Error> {
    let form = serde_json::json!({ "user": user, "password": password }).to_string();
    let answer = Request::post("https://api.example.com/login")
        .header("Content-Type", "application/json")
        .header("User-Agent", "my-plugin/1.0")
        .body(form)
        .timeout(Duration::from_secs(20))
        .send()?;
    match answer.status {
        200 => Ok(answer.text()),
        status => Err(Error::failed("plugin_failed", format!("the site answered {status}"))),
    }
}
```

# What to know

- **A 404 or 500 is an `Ok`.** Look at [`status`](crate::http::Response::status). An `Err` means that no answer came.
- **Set a [`timeout`](crate::http::Request::timeout) on every request.** There is no default. A command or search ends
  after 120 seconds, but a plugin that works on a task would wait for as long as the server keeps the line open.
- **The bot adds no `User-Agent` and no `Content-Type`.** Many sites want the first; a body needs the second.
- **Don't ask for a compressed answer.** The bot doesn't unpack one, so leave `Accept-Encoding` out.
- **There are no cookies between requests.** Read `set-cookie` from the answer and send `Cookie` yourself.
- **Header names in an answer are lowercase**, and a header that came twice is there twice.
- **There is no URL encoder and no JSON or HTML parser** in this crate. Use `serde_json` and small pure-Rust crates.

```rust
use rmlx_plugin_api::http::Response;

fn header<'a>(answer: &'a Response, name: &str) -> Option<&'a str> {
    answer.headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
}

# let headers = vec![("location".to_owned(), "/next".to_owned())];
# let answer = Response { status: 302, url: String::new(), headers, body: vec![], received: 0, elapsed_ms: 0 };
assert_eq!(header(&answer, "location"), Some("/next"));
```

# Redirects

Up to 10 are followed, and each host on the way needs a permission. [`url`](crate::http::Response::url) is the address
that answered in the end. With [`no_follow`](crate::http::Request::no_follow) you get the redirect itself, with an empty
body, and its target isn't contacted. That is how to read where a short link leads without a permission for the target.

# Large bodies

```rust,no_run
use rmlx_plugin_api::fs::{self, Folder, Mode};
use rmlx_plugin_api::http::{Method, Request};
use rmlx_plugin_api::types::Error;

fn copy(from: &str, to: &str) -> Result<u16, Error> {
    let file = fs::open(Folder::PluginData, "copy.bin", Mode::Write)?;
    let answer = Request::get(from).save_to(file).send()?;
    fs::close(file);
    if answer.status != 200 {
        return Ok(answer.status);
    }
    let file = fs::open(Folder::PluginData, "copy.bin", Mode::Read)?;
    let sent = Request::new(Method::Put, to).file(file).send()?;
    fs::close(file);
    Ok(sent.status)
}
```

- An answer in memory may have 16 MiB. [`save_to`](crate::http::Request::save_to) writes one of any size to a file.
- `save_to` saves an error page too. Check the status before you use the file.
- [`file`](crate::http::Request::file) streams an open file, from where it was read to until its end. Open it again to
  send it again.
- [`discard`](crate::http::Request::discard) counts the bytes and drops them, and
  [`zeros`](crate::http::Request::zeros) sends bytes from nowhere. Both are for speed tests.

# What `send` fails with

| [`kind`](crate::types::ErrorKind) | |
|---|---|
| `Refused` | The host, or one it redirects to, isn't in `permissions`, or the address is private |
| `Timeout` | `timeout` is over |
| `TooLarge` | More than 16 MiB, without `save_to` or `discard` |
| `Failed` | A bad address or header, a broken connection, too many redirects |
