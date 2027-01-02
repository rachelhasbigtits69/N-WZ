A compressor plugin packs a file or folder of the task into an archive.

| Call | Runs in the plugin |
|---|---|
| [`formats`](crate::Mock::formats) | `formats`. One result only |
| [`compress`](crate::Mock::compress) | `compress` |
| [`check_compressor`](crate::Mock::check_compressor) | `formats`, then `compress` twice, against the bot's rules |

# A complete example

Packs with the `7z` program. `Cargo.toml` is the one of [the first test](crate::guide::first_test) with `name = "zipper"`.

`plugin.toml`

```toml
name = "zipper"
version = "0.1.0"
kind = "compressor"
api = "0.3"
description = "Packs with 7z"
requires = ["7z"]
permissions = ["fs:task", "run:7z"]
```

`src/lib.rs`

```rust,no_run
use rmlx_plugin_api::compressor::{Guest, export_compressor};
use rmlx_plugin_api::fs::{self, Folder, Mode};
use rmlx_plugin_api::run::{self, Arg};
use rmlx_plugin_api::types::{ArchiveFormat, CompressJob, Error, ProgressSpec, TaskFile};

struct Plugin;

fn made(output: &str) -> Result<Vec<TaskFile>, Error> {
    let (folder, name) = output.rsplit_once('/').unwrap_or(("", output));
    let mut files = Vec::new();
    for entry in fs::list(Folder::Task, folder)?.into_iter().filter(|entry| entry.name.starts_with(name)) {
        let path = if folder.is_empty() { entry.name } else { format!("{folder}/{}", entry.name) };
        let file = fs::open(Folder::Task, &path, Mode::Read)?;
        files.push(TaskFile { file, path, size: entry.size });
    }
    Ok(files)
}

impl Guest for Plugin {
    fn formats() -> Vec<ArchiveFormat> {
        vec![ArchiveFormat::Zip]
    }

    fn compress(job: CompressJob) -> Result<Vec<TaskFile>, Error> {
        if job.password.is_some() {
            return Err(Error::failed("plugin_failed", "this plugin can't set a password"));
        }
        let mut args = vec!["a".to_owned(), "-tzip".into(), "-bsp1".into()];
        args.extend(job.volume_size.map(|size| format!("-v{size}b")));
        args.extend(["--".to_owned(), job.output.clone(), job.source]);
        let args: Vec<Arg> = args.into_iter().map(Arg::Text).collect();
        let ran = run::spawn("7z", &args, &ProgressSpec::Percent, None)?;
        if ran.code != 0 {
            return Err(Error::failed("plugin_failed", format!("7z: {}", String::from_utf8_lossy(&ran.stderr))));
        }
        made(&job.output)
    }
}

export_compressor!(Plugin);
# fn main() {}
```

`tests/plugin.rs`

```rust,no_run
use std::path::Path;

use rmlx_plugin_template::types::ArchiveFormat;
use rmlx_plugin_template::{Mock, ToolRun, build};

fn load() -> Mock {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "zipper").unwrap();
    let mock = Mock::load(&wasm, &std::fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap();
    std::fs::write(mock.fakes.task_folder.join("a.txt"), "hello").unwrap();
    mock
}

#[tokio::test]
async fn packs_a_file() {
    let mut mock = load();
    mock.fakes.tool("7z", "");
    std::fs::write(mock.fakes.task_folder.join("a.zip"), "archive").unwrap();
    std::fs::write(mock.fakes.task_folder.join("packed"), "archive").unwrap();

    let files = mock.compress(&[], "a.txt", "a.zip", ArchiveFormat::Zip, None).await.unwrap().unwrap();
    assert_eq!((files[0].path.as_str(), files[0].size), ("a.zip", 7));
    let args = ["a", "-tzip", "-bsp1", "--", "a.zip", "a.txt"].map(String::from).to_vec();
    assert_eq!(mock.fakes.runs, [("7z".to_owned(), args)]);

    mock.check_compressor(&[], "a.txt", ArchiveFormat::Zip).await.unwrap();
}

#[tokio::test]
async fn reports_a_failed_run_and_refuses_a_password() {
    let mut mock = load();
    mock.fakes.tools.insert("7z".into(), ToolRun { code: 2, stderr: b"disk full".to_vec(), ..ToolRun::default() });
    let failed = mock.compress(&[], "a.txt", "a.zip", ArchiveFormat::Zip, None).await.unwrap().unwrap_err();
    assert_eq!(failed.detail, "7z: disk full");
    assert!(mock.compress(&[], "a.txt", "a.zip", ArchiveFormat::Zip, Some("pw")).await.unwrap().is_err());
}
# fn main() {}
```

# What to test

- **A program run by the mock makes no files.** Write its output file in the test first: `a.zip` for the call above, and
  `packed` for `check_compressor`, which always uses that name.
- **Give no files** (`&[]`), as the bot does. Work from `source`.
- **A password** the plugin can't use must be an error, never an archive without one.
- **Volumes** can't be tested here: the mock always gives `volume_size: None`.
