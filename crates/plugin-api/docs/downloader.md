A downloader fetches a source into the task folder itself. It implements
[`downloader::Guest`](crate::downloader::Guest) and exports it with `export_downloader!`.

**Read this first: you most likely want a [resolver](crate::guide::resolver).** It returns the address of the file and the
bot downloads it, faster than a plugin could. Write a downloader only for what the bot can't download.

# A whole plugin

`plugin.toml`

```toml
name = "example_download"
version = "0.1.0"
kind = "downloader"
api = "0.3"
description = "Downloads from example.com"
permissions = ["fs:task", "net:example.com"]
```

`src/lib.rs`

```rust,no_run
use rmlx_plugin_api::downloader::{Guest, export_downloader};
use rmlx_plugin_api::fs::{self, Folder, Mode};
use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{Error, Source, TaskFile};

const PRIORITY: u8 = 10;

struct Plugin;

fn file_name(url: &str) -> Option<&str> {
    let path = url.strip_prefix("https://example.com/")?.split(['?', '#']).next()?;
    path.rsplit('/').next().filter(|name| !name.is_empty() && !name.starts_with('.'))
}

impl Guest for Plugin {
    fn accepts(source: Source) -> Option<u8> {
        matches!(source, Source::Url(url) if file_name(&url).is_some()).then_some(PRIORITY)
    }

    fn download(source: Source) -> Result<Vec<TaskFile>, Error> {
        let Source::Url(url) = source else { return Err(Error::failed("plugin_failed", "not a link")) };
        let name = file_name(&url).ok_or_else(|| Error::failed("plugin_failed", "the link has no file name"))?;
        let file = fs::open(Folder::Task, name, Mode::Write)?;
        let answer = Request::get(&url).save_to(file).send()?;
        fs::close(file);
        if answer.status != 200 {
            return Err(Error::failed("plugin_failed", format!("the site answered {}", answer.status)));
        }
        task::progress(answer.received, Some(answer.received));
        Ok(vec![TaskFile { file, path: name.into(), size: answer.received }])
    }
}

export_downloader!(Plugin);
```

# What the bot does

- **It asks a downloader plugin before its own downloaders and resolvers**, for a link, a magnet, a `.torrent` or an
  `.nzb`. Take only what is yours: everything you accept is kept from the bot's own downloaders.
- **It doesn't ask when the user named something else:** a command of one engine such as `/qbmirror`, `-ad`, `-rd` or
  `-stream`.
- **`accepts` has 5 seconds** and should look only at the source.
- **`download` has as long as the task lives.** It starts when the task gets its turn to download.
- **It opens every file you return by its [`path`](crate::types::TaskFile::path)** and measures it. A path outside the
  task folder, or through a link, fails the call.
- **A single request shows no progress while it runs.** For that, ask for the file in pieces with a `Range` header, open
  the file with [`Mode::Append`](crate::fs::Mode::Append) and call [`task::progress`](crate::task::progress) after each.
