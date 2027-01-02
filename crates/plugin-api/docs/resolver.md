A resolver turns a link to a site into something the bot can download. The bot does the download itself, with its own
speed, retries and progress. It implements [`resolver::Guest`](crate::resolver::Guest) and exports it with
`export_resolver!`.

# A whole plugin

It takes `https://example.com/file/<id>` and asks the site's API for the real address.

`plugin.toml`

```toml
name = "example_files"
version = "0.1.0"
kind = "resolver"
api = "0.3"
description = "Downloads from example.com"
domains = ["example.com", "*.example.com"]
permissions = ["net:api.example.com"]
```

`src/lib.rs`, with `serde_json` as a second dependency:

```rust,no_run
use std::time::Duration;

use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::resolver::{Guest, export_resolver};
use rmlx_plugin_api::types::{DirectFile, Error, Resolution, Resolved, Source};
use serde_json::Value;

const PRIORITY: u8 = 10;

struct Plugin;

fn file_id(url: &str) -> Option<&str> {
    let id = url.split_once("/file/")?.1.split(['/', '?', '#']).next()?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(id)
}

fn fail(what: impl std::fmt::Display) -> Error {
    Error::failed("plugin_failed", format!("ERROR: {what}"))
}

impl Guest for Plugin {
    fn accepts(source: Source) -> Option<u8> {
        matches!(source, Source::Url(url) if file_id(&url).is_some()).then_some(PRIORITY)
    }

    fn resolve(source: Source) -> Result<Resolution, Error> {
        let Source::Url(link) = source else { return Err(fail("not a link")) };
        let id = file_id(&link).ok_or_else(|| fail("not a file link"))?;
        let request = Request::get(&format!("https://api.example.com/files/{id}")).timeout(Duration::from_secs(30));
        let answer = request.send().map_err(|e| Error { detail: format!("ERROR: {}", e.detail), ..e })?;
        match answer.status {
            200 => {}
            404 => return Err(fail("File not found")),
            status => return Err(fail(format!("the site answered {status}"))),
        }
        let file: Value = serde_json::from_slice(&answer.body).map_err(fail)?;
        let file = DirectFile {
            url: file["url"].as_str().ok_or_else(|| fail("the answer has no link"))?.into(),
            headers: vec![("Referer".into(), link)],
            name: file["name"].as_str().map(Into::into),
            size: file["size"].as_u64(),
            path: None,
        };
        Ok(Resolution { resolved: Resolved::Direct(vec![file]), release: None })
    }

    fn release(_: String) {}
}

export_resolver!(Plugin);
```

# When the bot asks

- **For a link in a download command, when it leads to a page.** The bot asks the server first. A link that answers with
  a file is downloaded as it is.
- **Only for links whose host is in `domains`.** `*.example.com` is the subdomains without `example.com` itself, so list
  both. **Without `domains` a resolver gets no links at all**; `["*"]` is every link.
- **Not for magnets, `.torrent` and `.nzb` files.** Today the bot gives torrents only to its own debrid services. Take
  [`Source::Url`](crate::types::Source::Url) and return `None` for the rest.
- **`accepts` has 5 seconds** and should look only at the link. The highest number wins. 10 is a good one; use more for
  a plugin that knows one site and less for one that takes many.
- **`resolve` has as long as the task lives**, so give each request a timeout.

The link is what the user sent: `http` or `https`, with or without `www.`, a query, a fragment or a last `/`.

# What to return

[`Resolved`](crate::types::Resolved) is one of:

| | |
|---|---|
| `Direct` | One or more files. `path` puts a file into a folder inside the task, for sites with folders |
| `Folder` | More links, each resolved again, up to three folders deep. The bot downloads one that no resolver takes |
| `Magnet`, `Torrent`, `Nzb` | A torrent or NZB for the bot to download. Not from a link inside a `Folder` |

**The bot fetches the address you return, not the plugin**, so its host needs no permission. If the site wants a cookie,
`User-Agent` or `Referer` for the file, put it in `headers`.

# Clean up on the site

If `resolve` leaves something on the site, such as a torrent in an account, name it in
[`release`](crate::types::Resolution::release). When the task fails or is cancelled before its download ends, the bot
calls `release` with that text, and gives it 30 seconds. A cancel in the middle of `resolve` is different: see
[tasks](crate::guide::tasks).

# Errors

**Start `detail` with `ERROR:`.** Then the task fails and the user reads it, such as `ERROR: File not found`. After any
other error the bot keeps the link and downloads the page itself, which is seldom wanted.
