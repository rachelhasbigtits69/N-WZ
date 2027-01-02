An uploader plugin sends the task's files somewhere and returns links to them.

| Call | Runs in the plugin |
|---|---|
| [`upload`](crate::Mock::upload) | `upload` |
| [`check_uploader`](crate::Mock::check_uploader) | `upload` twice, against the bot's rules |

# A complete example

Sends each file with `PUT`; the site answers with the link. `Cargo.toml` is the one of
[the first test](crate::guide::first_test) with `name = "bin"`.

`plugin.toml`

```toml
name = "bin"
version = "0.1.0"
kind = "uploader"
api = "0.3"
description = "Uploads to example.com"
permissions = ["fs:task", "net:upload.example.com"]

[config_schema.api_key]
type = "string"
secret = true
description = "Your API key, from example.com/account"
```

`src/lib.rs`

```rust,no_run
use rmlx_plugin_api::config::{self, Value};
use rmlx_plugin_api::http::{Method, Request};
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{Error, Link, LinkKind, UploadJob, Uploaded};
use rmlx_plugin_api::uploader::{Guest, export_uploader};

struct Plugin;

impl Guest for Plugin {
    fn upload(job: UploadJob) -> Result<Uploaded, Error> {
        let Some(Value::Text(key)) = config::get("api_key") else {
            return Err(Error::failed("plugin_failed", "set api_key in the plugin's settings"));
        };
        let total = job.files.iter().map(|file| file.size).sum();
        let (mut links, mut done) = (Vec::new(), 0);
        task::progress(done, Some(total));
        for (number, file) in job.files.iter().enumerate() {
            let answer = Request::new(Method::Put, &format!("https://upload.example.com/{number}"))
                .header("Authorization", &format!("Bearer {key}"))
                .file(file.file)
                .send()?;
            if answer.status != 201 {
                let detail = format!("{}: the site answered {}", file.path, answer.status);
                return Err(Error::failed("plugin_failed", detail));
            }
            let (name, url) = (file.path.clone(), answer.text());
            links.push(Link { name, url, kind: LinkKind::Cloud, size: Some(file.size) });
            done += file.size;
            task::progress(done, Some(total));
        }
        Ok(Uploaded { links, path: None })
    }
}

export_uploader!(Plugin);
# fn main() {}
```

`tests/plugin.rs`

```rust,no_run
use std::path::Path;

use rmlx_plugin_template::http::Method;
use rmlx_plugin_template::manifest::Value;
use rmlx_plugin_template::{Answer, Mock, build};

fn load() -> Mock {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "bin").unwrap();
    let mut mock = Mock::load(&wasm, &std::fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap();
    mock.fakes.settings.insert("api_key".into(), Value::Text("SECRET".into()));
    std::fs::create_dir(mock.fakes.task_folder.join("Album")).unwrap();
    std::fs::write(mock.fakes.task_folder.join("Album/a.txt"), "hello").unwrap();
    std::fs::write(mock.fakes.task_folder.join("Album/b.txt"), "hi").unwrap();
    mock
}

fn put(mock: &mut Mock, number: u8, status: u16, body: &str) {
    let url = format!("https://upload.example.com/{number}");
    mock.fakes.answers.push(Answer { method: Method::Put, url, status, headers: vec![], body: body.into() });
}

#[tokio::test]
async fn uploads_every_file() {
    let mut mock = load();
    put(&mut mock, 0, 201, "https://example.com/f/1");
    put(&mut mock, 1, 201, "https://example.com/f/2");
    let files = ["Album/a.txt", "Album/b.txt"];

    let uploaded = mock.upload(&files, "Album", None).await.unwrap().unwrap();
    let links: Vec<_> = uploaded.links.iter().map(|link| link.url.as_str()).collect();
    assert_eq!(links, ["https://example.com/f/1", "https://example.com/f/2"]);
    assert_eq!(mock.fakes.progress, [(0, Some(7)), (5, Some(7)), (7, Some(7))]);

    mock.check_uploader(&files, None).await.unwrap();
}

#[tokio::test]
async fn an_error_names_the_file_and_not_the_key() {
    let mut mock = load();
    put(&mut mock, 0, 507, "full");
    let error = mock.upload(&["Album/a.txt"], "Album", None).await.unwrap().unwrap_err();
    assert_eq!(error.detail, "Album/a.txt: the site answered 507");
}
# fn main() {}
```

# What to test

- **A folder of files**, not only a single one. Paths use `/` and are relative to the task folder.
- **What goes into the request.** The mock doesn't record headers or bodies. Put the code that builds a form in a
  function of its own and test that in `src/lib.rs`.
- **`fs:task` in the manifest.** The bot can't hand over the files without it. The mock can, and doesn't warn you.
- **Errors without secrets.** Look at `detail` in the test: a key, or a URL that holds one, must not be in it.
