Progress, questions and cancelling, with [`task`](crate::task). For every kind of plugin but a command and a search.

# Progress

```rust,no_run
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::TaskFile;

fn work(files: &[TaskFile]) {
    let total = files.iter().map(|file| file.size).sum();
    let mut done = 0;
    task::progress(done, Some(total));
    for file in files {
        done += file.size;
        task::progress(done, Some(total));
    }
}
```

Both numbers are bytes. `done` should never go down: the bot shows the highest it got, and the test kit fails a plugin
that goes back.

# Questions

```rust,no_run
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::Error;

fn quality() -> Result<&'static str, Error> {
    let options = ["1080p", "720p"];
    let picked = task::ask("Which quality?", &options.map(String::from))?;
    Ok(options[picked as usize])
}
```

The user who started the task gets one button for each option. The question is a text of the bot or, as here, one that
the bot doesn't know and shows as it is. After two minutes without an answer, `ask` fails with
[`Timeout`](crate::types::ErrorKind::Timeout).

# Cancelling

When the user cancels, the bot ends the plugin's work. How depends on the kind:

- **An uploader, extractor, compressor or downloader ends at once**, in the middle of whatever it does. The task's
  folder goes with the task, so there is nothing to clean up there.
- **A resolver has 15 seconds to clean up**, since it may have left something on the site. It has to look: call
  [`task::cancelled`](crate::task::cancelled) between steps. Its requests still work in that time.

```rust,no_run
use std::time::Duration;

use rmlx_plugin_api::http::{Method, Request};
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{Error, ErrorKind};

fn cancelled() -> Error {
    Error { kind: ErrorKind::Cancelled, ..Error::failed("cancelled", "the task was cancelled") }
}

fn wait_for(torrent: &str) -> Result<(), Error> {
    let url = format!("https://api.example.com/torrents/{torrent}");
    loop {
        if task::cancelled() {
            let _ = Request::new(Method::Delete, &url).timeout(Duration::from_secs(10)).send();
            return Err(cancelled());
        }
        if Request::get(&url).timeout(Duration::from_secs(10)).send()?.text() == "ready" {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}
```

**End a cancelled task with [`ErrorKind::Cancelled`](crate::types::ErrorKind::Cancelled)**, not with a success and not
with another error. The test kit runs every plugin that works on a task a second time as a cancelled one, and fails it
if it ends in any other way. There `http`, `run` and `task::ask` return that error themselves, so passing it on with `?`
is enough; a long loop without them has to ask.
