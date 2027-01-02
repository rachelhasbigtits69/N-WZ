An uploader sends a task's files to a host and returns links. It implements
[`uploader::Guest`](crate::uploader::Guest) and exports it with `export_uploader!`.

An uploader is a host for `/uphoster`, under the plugin's name. A user picks it in `/usetting`, **Uphoster Settings**, **Change
Destination**, alone or with others.

# A whole plugin

It sends each file with a `PUT` and reads the link from the answer.

`plugin.toml`

```toml
name = "example_host"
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
use rmlx_plugin_api::types::{Error, Link, LinkKind, TaskFile, UploadJob, Uploaded};
use rmlx_plugin_api::uploader::{Guest, export_uploader};

struct Plugin;

fn encode(text: &str) -> String {
    let keep = |b: &u8| b.is_ascii_alphanumeric() || b"-._~".contains(b);
    text.bytes().map(|b| if keep(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn send(file: &TaskFile, key: &str) -> Result<Link, Error> {
    let name = file.path.rsplit('/').next().unwrap_or(&file.path);
    let answer = Request::new(Method::Put, &format!("https://upload.example.com/{}", encode(name)))
        .header("Authorization", &format!("Bearer {key}"))
        .header("Content-Type", "application/octet-stream")
        .file(file.file)
        .send()?;
    if answer.status != 200 && answer.status != 201 {
        return Err(Error::failed("plugin_failed", format!("{name}: the site answered {}", answer.status)));
    }
    let url = answer.text().trim().to_owned();
    Ok(Link { name: name.into(), url, kind: LinkKind::Cloud, size: Some(file.size) })
}

impl Guest for Plugin {
    fn upload(job: UploadJob) -> Result<Uploaded, Error> {
        let Some(Value::Text(key)) = config::get("api_key") else {
            return Err(Error::failed("plugin_failed", "set api_key in the plugin's settings"));
        };
        let total = job.files.iter().map(|file| file.size).sum();
        let (mut links, mut done) = (Vec::new(), 0);
        task::progress(done, Some(total));
        for file in &job.files {
            links.push(send(file, &key)?);
            done += file.size;
            task::progress(done, Some(total));
        }
        Ok(Uploaded { links, path: None })
    }
}

export_uploader!(Plugin);
```

# What the bot does

- **It calls `upload` once per task**, with all of its files, open for reading. `upload` has as long as the task lives.
- **It needs `fs:task`** to hand the files over. Without that permission every upload fails. The test kit doesn't check
  this.
- **[`path`](crate::types::TaskFile::path) is relative to the task folder**, with `/`. A single file is `movie.mkv`; a
  folder's files are `Name/a.mkv` and `Name/sub/b.mkv`.
- **It shows the first link**, so if the host has folders, make one and return its link. Otherwise return a link for
  each file.
- **The files are shared with other hosts.** Never change, move or delete them.

# Large files

[`Request::file`](crate::http::Request::file) streams a file from disk and sets its `Content-Length`; it is never read
into memory. It sends from the handle's position to the end. To send a file again, or after reading from it, open it
again with `fs::open(Folder::Task, &file.path, Mode::Read)`.

A host that wants a multipart form needs the form around the file. Write the form's head, the file and the form's end
into a temporary file in the task folder, stream that, and delete it afterwards, on an error too.

# Settings

[`destination`](crate::types::UploadJob::destination) holds the bot's own settings as a JSON object, for `gofile`,
`buzzheavier`, `pixeldrain`, `devuploads`, `vikingfile` and `streamtape`. For another host it is `None`: declare settings in `plugin.toml` as the example does.

# Errors

**The user reads `detail`**: `/uphoster` shows it next to the host's name. Write it for a person and keep keys out of
it. The task fails only if every host fails.
