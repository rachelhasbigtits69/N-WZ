A search plugin adds a source to `/search`. It implements [`search::Guest`](crate::search::Guest) and exports it with
`export_search!`.

# A whole plugin

`plugin.toml`

```toml
name = "example_search"
version = "0.1.0"
kind = "search"
api = "0.3"
description = "Searches example.com for torrents"
permissions = ["net:api.example.com"]
```

`src/lib.rs`, with `serde_json` as a second dependency:

```rust,no_run
use std::time::Duration;

use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::search::{Guest, export_search};
use rmlx_plugin_api::types::{Error, Hit, Query, SearchKind};
use serde_json::Value;

struct Plugin;

fn encode(text: &str) -> String {
    let keep = |b: &u8| b.is_ascii_alphanumeric() || b"-._~".contains(b);
    text.bytes().map(|b| if keep(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn hit(item: &Value) -> Option<Hit> {
    Some(Hit {
        name: item["name"].as_str()?.into(),
        link: item["torrent"].as_str()?.into(),
        size: item["size"].as_u64(),
        seeders: item["seeders"].as_u64().and_then(|n| u32::try_from(n).ok()),
    })
}

impl Guest for Plugin {
    fn kinds() -> Vec<SearchKind> {
        vec![SearchKind::Torrent]
    }

    fn search(query: Query) -> Result<Vec<Hit>, Error> {
        let url = format!("https://api.example.com/search?q={}", encode(&query.text));
        let answer = Request::get(&url).timeout(Duration::from_secs(30)).send()?;
        if answer.status != 200 {
            return Err(Error::failed("plugin_failed", format!("the site answered {}", answer.status)));
        }
        let json: Value = serde_json::from_slice(&answer.body).map_err(|e| Error::failed("plugin_failed", e))?;
        Ok(json["results"].as_array().into_iter().flatten().filter_map(hit).take(query.limit as usize).collect())
    }
}

export_search!(Plugin);
```

# What the bot does

- **It asks `kinds` once, when it starts**, and waits at most 5 seconds. A plugin that lists nothing is never searched.
- **`/search` asks for [`SearchKind::Torrent`](crate::types::SearchKind::Torrent) only.** The other kinds are there for
  later.
- **It calls `search` when a user picks the plugin**, and gives it 120 seconds.
  [`site`](crate::types::Query::site) is the site they picked, or `None` for all. A plugin has one site, itself.
- **It keeps the first [`limit`](crate::types::Query::limit) hits**, so put the best first. The limit is the bot's
  `SEARCH_LIMIT`. At its default there is none and `limit` is the largest `u32`: don't reserve memory for that many, and
  don't send it to the site.
- **A [`link`](crate::types::Hit::link) is `http`, `https` or a magnet.** The results page shows the first two as a link and
  a magnet as "Share Magnet to Telegram". It shows no link for anything else.

# Errors

`detail` goes to the log only. The user reads "The plugin couldn't answer." When there are simply no results, return an empty list: the bot has a message for that.
