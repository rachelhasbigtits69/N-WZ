A search plugin answers `/search` with torrents, NZB files or Drive files.

| Call | Runs in the plugin |
|---|---|
| [`kinds`](crate::Mock::kinds) | `kinds`. One result only |
| [`search`](crate::Mock::search) | `search` |
| [`check_search`](crate::Mock::check_search) | Both, against the bot's rules |

# A complete example

Asks a site that answers with one `name|magnet|seeders` line per torrent. `Cargo.toml` is the one of
[the first test](crate::guide::first_test) with `name = "library"`.

`plugin.toml`

```toml
name = "library"
version = "0.1.0"
kind = "search"
api = "0.3"
description = "Searches example.com for torrents"
permissions = ["net:api.example.com"]
```

`src/lib.rs`

```rust,no_run
use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::search::{Guest, export_search};
use rmlx_plugin_api::types::{Error, Hit, Query, SearchKind};

struct Plugin;

fn encode(text: &str) -> String {
    let keep = |b: &u8| b.is_ascii_alphanumeric() || b"-._~".contains(b);
    text.bytes().map(|b| if keep(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn hit(line: &str) -> Option<Hit> {
    let mut parts = line.split('|');
    let (name, link) = (parts.next()?.into(), parts.next()?.into());
    Some(Hit { name, link, size: None, seeders: parts.next().and_then(|n| n.parse().ok()) })
}

impl Guest for Plugin {
    fn kinds() -> Vec<SearchKind> {
        vec![SearchKind::Torrent]
    }

    fn search(query: Query) -> Result<Vec<Hit>, Error> {
        let answer = Request::get(&format!("https://api.example.com/search?q={}", encode(&query.text))).send()?;
        if answer.status != 200 {
            return Err(Error::failed("plugin_failed", format!("the site answered {}", answer.status)));
        }
        Ok(answer.text().lines().filter_map(hit).take(query.limit as usize).collect())
    }
}

export_search!(Plugin);
# fn main() {}
```

`tests/plugin.rs`

```rust,no_run
use std::path::Path;

use rmlx_plugin_template::types::{Query, SearchKind};
use rmlx_plugin_template::{Mock, build};

fn load() -> Mock {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "library").unwrap();
    Mock::load(&wasm, &std::fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap()
}

fn query(limit: u32) -> Query {
    Query { text: "ubuntu 24".into(), kind: SearchKind::Torrent, site: None, limit }
}

#[tokio::test]
async fn finds_torrents_up_to_the_limit() {
    let mut mock = load();
    let lines = "One|magnet:?xt=urn:btih:1|9\nno link\nTwo|magnet:?xt=urn:btih:2|x";
    mock.fakes.answer("https://api.example.com/search?q=ubuntu%2024", lines);

    let hits = mock.search(&query(u32::MAX)).await.unwrap().unwrap();
    let found: Vec<_> = hits.iter().map(|hit| (hit.name.as_str(), hit.seeders)).collect();
    assert_eq!(found, [("One", Some(9)), ("Two", None)]);

    mock.check_search(&query(1)).await.unwrap();
}
# fn main() {}
```

# What to test

- **A limit below the number of results**, as above, or `at_most_the_hits_asked` proves nothing.
- **A limit of `u32::MAX`.** That is what the bot sends when its owner set no limit, so don't reserve memory for it or
  pass it on to the site.
- **Spaces and `&` in the text.** The recorded URL must match exactly, so the test shows whether you encode them.
- **No results.** That is an empty list, not an error.
