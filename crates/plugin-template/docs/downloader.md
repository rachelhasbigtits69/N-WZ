A downloader plugin moves the bytes itself and leaves files in the task's folder.

To support a site's links you most likely want a [resolver](crate::guide::resolver): it returns the file's URL and the bot
downloads it.

| Call | Runs in the plugin |
|---|---|
| [`accepts`](crate::Mock::accepts) | `accepts`. One result only |
| [`download`](crate::Mock::download) | `download` |
| [`check_downloader`](crate::Mock::check_downloader) | `accepts`, then `download` twice, against the bot's rules |

# A complete example

Saves one file from `example.com`. `Cargo.toml` is the one of [the first test](crate::guide::first_test) with
`name = "fetch"`.

`plugin.toml`

```toml
name = "fetch"
version = "0.1.0"
kind = "downloader"
api = "0.3"
description = "Downloads files from example.com"
permissions = ["fs:task", "net:example.com"]
```

`src/lib.rs`

```rust,no_run
use rmlx_plugin_api::downloader::{Guest, export_downloader};
use rmlx_plugin_api::fs::{self, Folder, Mode};
use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{Error, Source, TaskFile};

struct Plugin;

fn file_name(url: &str) -> Option<&str> {
    let name = url.strip_prefix("https://example.com/")?.split(['?', '#']).next()?.rsplit('/').next()?;
    (!name.is_empty() && !name.starts_with('.')).then_some(name)
}

impl Guest for Plugin {
    fn accepts(source: Source) -> Option<u8> {
        matches!(source, Source::Url(url) if file_name(&url).is_some()).then_some(10)
    }

    fn download(source: Source) -> Result<Vec<TaskFile>, Error> {
        let Source::Url(url) = source else { return Err(Error::failed("plugin_failed", "not a link")) };
        let name = file_name(&url).ok_or_else(|| Error::failed("plugin_failed", "no file name"))?;
        task::progress(0, None);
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
# fn main() {}
```

`tests/plugin.rs`

```rust,no_run
use std::path::Path;

use rmlx_plugin_template::types::Source;
use rmlx_plugin_template::{Mock, build};

const URL: &str = "https://example.com/files/a.bin?key=1";

fn load() -> Mock {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "fetch").unwrap();
    Mock::load(&wasm, &std::fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap()
}

#[tokio::test]
async fn saves_the_file() {
    let mut mock = load();
    mock.fakes.answer(URL, "hello");
    let source = Source::Url(URL.into());

    let files = mock.download(&source).await.unwrap().unwrap();
    assert_eq!((files[0].path.as_str(), files[0].size), ("a.bin", 5));
    assert_eq!(std::fs::read(mock.fakes.task_folder.join("a.bin")).unwrap(), b"hello");
    assert_eq!(mock.fakes.progress, [(0, None), (5, Some(5))]);

    mock.check_downloader(&source).await.unwrap();
}

#[tokio::test]
async fn leaves_a_link_without_a_file() {
    let mut mock = load();
    assert_eq!(mock.accepts(&Source::Url("https://example.com/".into())).await.unwrap(), None);
}
# fn main() {}
```

# What to test

- **That each returned file is on disk.** The mock passes on whatever the plugin says. The bot opens each file and
  fails the task when one isn't in the task folder.
- **A bad status.** With `save_to`, the body of an error page is written to the file too.
- **Hostile names.** A name from a site may hold `..` or `/`. The mock and the bot refuse a path that leaves the folder.
