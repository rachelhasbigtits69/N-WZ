Everything that can fail returns a [`types::Error`](crate::types::Error), and so do the calls into a plugin.

```rust
use rmlx_plugin_api::types::{Error, ErrorKind};

fn seconds(text: &str) -> Result<u64, Error> {
    text.parse().map_err(|e| Error::failed("plugin_failed", format!("{text:?} is no number: {e}")))
}

let error = seconds("ten").unwrap_err();
assert!(matches!(error.kind, ErrorKind::Failed));
assert_eq!(error.detail, "\"ten\" is no number: invalid digit found in string");
```

- [`Error::failed`](crate::types::Error::failed) makes the usual one. Other errors have no `From`, so use `map_err`.
- [`key`](crate::types::Error::key) names one of the bot's own texts. A plugin can't bring texts, so use
  `"plugin_failed"`.
- [`detail`](crate::types::Error::detail) says what went wrong. Write it as if the user reads it, and never put a key,
  token or password in it.
- [`kind`](crate::types::Error::kind) matters only as [`Cancelled`](crate::types::ErrorKind::Cancelled): keep it when
  you change an error's `detail`. See [tasks](crate::guide::tasks).

# What the user sees

| Plugin | On an error |
|---|---|
| command | "The hello plugin couldn't answer." `detail` goes to the log |
| resolver | `detail`, if it starts with `ERROR:`, and the task fails. After any other error the bot downloads the link itself |
| uploader | `detail`, next to the name of the host |
| search | "The plugin couldn't answer." `detail` goes to the log |
| extractor, compressor | Nothing. The bot tries the next one, and keeps the files as they are if all fail |

**So a command plugin should answer, not fail**, when the user can do something about it: nothing was found, an argument
is missing, the owner has to set a key. Return `Ok` with a reply that says so.

# When the plugin itself breaks

A panic ends the call, not the bot. So does passing a [limit](crate::guide::limits). The user sees what the table says,
and the log names the plugin and the reason. The next call starts afresh. Still, return errors: a panic says less.
