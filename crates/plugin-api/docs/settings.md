Two places for values: settings, which the owner sets, and saved values, which the plugin sets. Neither needs a
permission.

# Settings

Declare one in `plugin.toml`, as the [manifest](crate::guide::manifest) page lists:

```toml
[config_schema.api_key]
type = "string"
secret = true
description = "Your API key, from example.com/account"

[config_schema.timeout]
type = "integer"
default = 20
min = 1
max = 60
description = "Seconds to wait for the site"
```

Read it with [`config::get`](crate::config::get):

```rust,no_run
use rmlx_plugin_api::config::{self, Value};
use rmlx_plugin_api::types::Error;

fn timeout() -> i64 {
    match config::get("timeout") {
        Some(Value::Integer(seconds)) => seconds,
        _ => 20,
    }
}

fn api_key() -> Result<String, Error> {
    match config::get("api_key") {
        Some(Value::Text(key)) if !key.is_empty() => Ok(key),
        _ => Err(Error::failed("plugin_failed", "set api_key in the plugin's settings")),
    }
}
```

- You get the owner's value, or else the `default`, or else `None`. **A setting without a `default` is `None` until the
  owner sets it**, so say what is missing instead of failing later.
- A `float` setting whose `default` is written as `2` gives an `Integer` until the owner sets it. Write `2.0`.
- A plugin can't change its settings.
- **Mark every key, token, password and cookie `secret`.** Never write one into the code, a reply, a log line or an
  error. Send it in a header if the site allows that: an address can end up in an error or a log.

# Saved values

[`kv`](crate::kv) keeps text by key. [`get_json`](crate::kv::get_json) and [`set_json`](crate::kv::set_json) keep any
`serde` type, so add `serde` with its `derive` feature:

```rust,no_run
use rmlx_plugin_api::kv;
use rmlx_plugin_api::types::Error;
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
struct Watched {
    titles: Vec<String>,
}

fn watch(user: i64, title: &str) -> Result<usize, Error> {
    let key = format!("watched:{user}");
    let mut watched: Watched = kv::get_json(&key)?.unwrap_or_default();
    watched.titles.push(title.into());
    kv::set_json(&key, &watched)?;
    Ok(watched.titles.len())
}
```

- They outlive a restart and an update, and go when the plugin is uninstalled. An update has to read what the older
  version saved.
- All keys and values together may take 1 MiB. Beyond that `set` fails with
  [`TooLarge`](crate::types::ErrorKind::TooLarge). There is no list of keys: keep one yourself if you need to clean up.
- Calls of one plugin overlap, and nothing locks a value between `get` and `set`. Two users at the same moment can lose
  one change. A key for each user, as above, makes that unlikely.
