A resolver plugin turns the link a user sent into something the bot can download.

| Call | Runs in the plugin |
|---|---|
| [`accepts`](crate::Mock::accepts) | `accepts`. One result only |
| [`resolve`](crate::Mock::resolve) | `resolve` |
| [`release`](crate::Mock::release) | `release`. One result only |
| [`check_resolver`](crate::Mock::check_resolver) | `accepts`, then `resolve` twice, against the bot's rules |

# A complete example

Takes `https://example.com/file/<id>` and asks the site for the direct link. `Cargo.toml` is the one of
[the first test](crate::guide::first_test) with `name = "share"`.

`plugin.toml`

```toml
name = "share"
version = "0.1.0"
kind = "resolver"
api = "0.3"
description = "Direct links from example.com"
permissions = ["net:api.example.com"]
domains = ["example.com"]
```

`src/lib.rs`

```rust,no_run
use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::resolver::{Guest, export_resolver};
use rmlx_plugin_api::types::{DirectFile, Error, Resolution, Resolved, Source};

struct Plugin;

fn file_id(url: &str) -> Option<&str> {
    let id = url.split_once("://example.com/file/")?.1.split(['/', '?', '#']).next()?;
    (!id.is_empty()).then_some(id)
}

fn fail(what: impl std::fmt::Display) -> Error {
    Error::failed("plugin_failed", format!("ERROR: {what}"))
}

impl Guest for Plugin {
    fn accepts(source: Source) -> Option<u8> {
        matches!(source, Source::Url(url) if file_id(&url).is_some()).then_some(10)
    }

    fn resolve(source: Source) -> Result<Resolution, Error> {
        let Source::Url(link) = source else { return Err(fail("not a link")) };
        let id = file_id(&link).ok_or_else(|| fail("not a file link"))?;
        let answer = Request::get(&format!("https://api.example.com/files/{id}")).send()?;
        match answer.status {
            200 => {}
            404 => return Err(fail("File not found")),
            status => return Err(fail(format!("the site answered {status}"))),
        }
        let headers = vec![("Referer".into(), link.clone())];
        let file = DirectFile { url: answer.text(), headers, name: None, size: None, path: None };
        Ok(Resolution { resolved: Resolved::Direct(vec![file]), release: None })
    }

    fn release(_: String) {}
}

export_resolver!(Plugin);
# fn main() {}
```

`tests/plugin.rs`

```rust,no_run
use std::path::Path;

use rmlx_plugin_template::http::Method;
use rmlx_plugin_template::types::{Resolved, Source};
use rmlx_plugin_template::{Answer, Mock, build};

const API: &str = "https://api.example.com/files/abc";

fn load() -> Mock {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "share").unwrap();
    Mock::load(&wasm, &std::fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap()
}

fn link(url: &str) -> Source {
    Source::Url(url.into())
}

#[tokio::test]
async fn resolves_a_file() {
    let mut mock = load();
    mock.fakes.answer(API, "https://cdn.example.net/a.zip");
    let source = link("https://example.com/file/abc?from=chat");

    let resolution = mock.resolve(&source).await.unwrap().unwrap();
    let Resolved::Direct(files) = resolution.resolved else { panic!("not a direct link") };
    assert_eq!(files[0].url, "https://cdn.example.net/a.zip");

    mock.check_resolver(&source).await.unwrap();
}

#[tokio::test]
async fn says_that_a_file_is_gone() {
    let mut mock = load();
    let gone = Answer { method: Method::Get, url: API.into(), status: 404, headers: vec![], body: vec![] };
    mock.fakes.answers.push(gone);
    let error = mock.resolve(&link("https://example.com/file/abc")).await.unwrap().unwrap_err();
    assert_eq!(error.detail, "ERROR: File not found");
}

#[tokio::test]
async fn leaves_other_links() {
    let mut mock = load();
    assert_eq!(mock.accepts(&link("https://example.com/about")).await.unwrap(), None);
    assert_eq!(mock.accepts(&Source::Magnet("magnet:?xt=urn:btih:a".into())).await.unwrap(), None);
}
# fn main() {}
```

# What to test

- **Links it must not take.** The mock asks `accepts` whatever `domains` says, so a wrong `domains` shows up only in the
  bot. Look at it by hand: `example.com` doesn't cover `www.example.com`.
- **The text of errors.** The bot shows `detail` to the user when it starts with `ERROR:`. On another error it downloads
  the page itself.
- **Every form of a link** your site uses: `www.`, a query, a last `/`.
- **`release`**, if your resolution sets it. Call it with that text and look at [`requests`](crate::Fakes::requests).
  It has to work from the text alone: it runs in a new instance.
- **The host of the direct link** needs no permission. The bot fetches it, not the plugin.
