An extractor plugin unpacks an archive in the task's folder.

| Call | Runs in the plugin |
|---|---|
| [`handles`](crate::Mock::handles) | `handles`. One result only |
| [`extract`](crate::Mock::extract) | `extract` |
| [`check_extractor`](crate::Mock::check_extractor) | `handles`, then `extract` twice, against the bot's rules |

# A complete example

Unpacks `.gz` files piece by piece. `Cargo.toml` is the one of [the first test](crate::guide::first_test) with
`name = "gunzip"`. Then run `cargo add flate2` for the plugin and `cargo add --dev flate2` for the test.

`plugin.toml`

```toml
name = "gunzip"
version = "0.1.0"
kind = "extractor"
api = "0.3"
description = "Unpacks .gz files"
permissions = ["fs:task"]
```

`src/lib.rs`

```rust,ignore
use std::io::Read;

use flate2::read::GzDecoder;
use rmlx_plugin_api::extractor::{Guest, export_extractor};
use rmlx_plugin_api::fs::{self, FileHandle, Folder, Mode};
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{Error, ErrorKind, ExtractJob, TaskFile};

struct Plugin;
struct Input(FileHandle);

impl Read for Input {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let max = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let piece = fs::read(self.0, max).map_err(|e| std::io::Error::other(e.detail))?;
        buf[..piece.len()].copy_from_slice(&piece);
        Ok(piece.len())
    }
}

fn fail(what: impl std::fmt::Display) -> Error {
    Error::failed("plugin_failed", what)
}

impl Guest for Plugin {
    fn handles(file: TaskFile) -> Option<u8> {
        (file.path.ends_with(".gz") && !file.path.ends_with(".tar.gz")).then_some(10)
    }

    fn extract(job: ExtractJob) -> Result<Vec<TaskFile>, Error> {
        let name = job.archive.path.rsplit('/').next().unwrap_or_default().trim_end_matches(".gz");
        let path = format!("{}/{name}", job.into);
        let file = fs::open(Folder::Task, &path, Mode::Write)?;
        let mut input = GzDecoder::new(Input(job.archive.file));
        let (mut piece, mut size) = (vec![0; 256 << 10], 0);
        loop {
            if task::cancelled() {
                return Err(Error { kind: ErrorKind::Cancelled, ..fail("the task was cancelled") });
            }
            let n = input.read(&mut piece).map_err(fail)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if job.limit.is_some_and(|limit| size > limit) {
                return Err(fail("the unpacked file is over the limit"));
            }
            fs::write(file, &piece[..n])?;
            task::progress(size, None);
        }
        fs::close(file);
        Ok(vec![TaskFile { file, path, size }])
    }
}

export_extractor!(Plugin);
```

`tests/plugin.rs`

```rust,ignore
use std::io::Write;
use std::path::Path;

use flate2::Compression;
use flate2::write::GzEncoder;
use rmlx_plugin_template::{Mock, build};

fn load() -> Mock {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "gunzip").unwrap();
    let mock = Mock::load(&wasm, &std::fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap();
    std::fs::create_dir(mock.fakes.task_folder.join("extracted")).unwrap();
    mock
}

#[tokio::test]
async fn unpacks_a_file() {
    let mut mock = load();
    let mut packed = GzEncoder::new(Vec::new(), Compression::default());
    packed.write_all(b"hello").unwrap();
    std::fs::write(mock.fakes.task_folder.join("a.txt.gz"), packed.finish().unwrap()).unwrap();

    let files = mock.extract("a.txt.gz", "extracted", None).await.unwrap().unwrap();
    assert_eq!((files[0].path.as_str(), files[0].size), ("extracted/a.txt", 5));
    assert_eq!(std::fs::read(mock.fakes.task_folder.join("extracted/a.txt")).unwrap(), b"hello");

    mock.check_extractor("a.txt.gz", None).await.unwrap();
}

#[tokio::test]
async fn refuses_a_damaged_archive() {
    let mut mock = load();
    std::fs::write(mock.fakes.task_folder.join("a.gz"), "not a gzip file").unwrap();
    assert!(mock.extract("a.gz", "extracted", None).await.unwrap().is_err());
}

#[tokio::test]
async fn leaves_other_files() {
    let mut mock = load();
    std::fs::write(mock.fakes.task_folder.join("a.zip"), "").unwrap();
    assert_eq!(mock.handles("a.zip").await.unwrap(), None);
}
```

# What to test

- **A real archive**, made in the test or kept as a small file beside it.
- **A damaged archive** and, if the format has them, a wrong password.
- **Names with `..` or a leading `/`** inside the archive. Refuse them in the plugin.
- **`handles` without reading the file.** In the bot, the file handle it gets can't be used.
- **The size limit** can't be tested here: the mock always gives `limit: None`. Test the counting in a function of its
  own.

Make the folder first, as `load` does above. The bot makes missing folders when a plugin opens a file for writing; the
mock doesn't.
