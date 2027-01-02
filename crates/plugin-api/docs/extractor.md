An extractor unpacks an archive when a user asked the bot to extract. It implements
[`extractor::Guest`](crate::extractor::Guest) and exports it with `export_extractor!`.

# A whole plugin

It unpacks plain `.tar` files without another crate. A real plugin uses a crate for its format, or a program with
[`run`](crate::run).

`plugin.toml`

```toml
name = "plain_tar"
version = "0.1.0"
kind = "extractor"
api = "0.3"
description = "Unpacks .tar files"
permissions = ["fs:task"]
```

`src/lib.rs`

```rust,no_run
use rmlx_plugin_api::extractor::{Guest, export_extractor};
use rmlx_plugin_api::fs::{self, FileHandle, Folder, Mode};
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{Error, ErrorKind, ExtractJob, TaskFile};

const PRIORITY: u8 = 10;
const BLOCK: u64 = 512;
const PIECE: u64 = 1 << 20;

struct Plugin;

fn fail(what: impl std::fmt::Display) -> Error {
    Error::failed("plugin_failed", what)
}

fn check_cancelled() -> Result<(), Error> {
    if task::cancelled() {
        return Err(Error { kind: ErrorKind::Cancelled, ..fail("the task was cancelled") });
    }
    Ok(())
}

fn read(file: FileHandle, len: u64) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    while (bytes.len() as u64) < len {
        let piece = fs::read(file, u32::try_from(len - bytes.len() as u64).unwrap_or(u32::MAX))?;
        if piece.is_empty() {
            return Err(fail("the archive ends too early"));
        }
        bytes.extend(piece);
    }
    Ok(bytes)
}

fn text(field: &[u8]) -> Result<&str, Error> {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    std::str::from_utf8(&field[..end]).map_err(fail)
}

fn safe(name: &str) -> bool {
    !name.is_empty() && !name.contains('\\') && name.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

impl Guest for Plugin {
    fn handles(file: TaskFile) -> Option<u8> {
        file.path.ends_with(".tar").then_some(PRIORITY)
    }

    fn extract(job: ExtractJob) -> Result<Vec<TaskFile>, Error> {
        let archive = job.archive.file;
        let (mut files, mut total) = (Vec::new(), 0);
        loop {
            check_cancelled()?;
            let header = read(archive, BLOCK)?;
            if header.iter().all(|b| *b == 0) {
                return Ok(files);
            }
            let name = match text(&header[345..500])? {
                "" => text(&header[..100])?.to_owned(),
                folder => format!("{folder}/{}", text(&header[..100])?),
            };
            let size = u64::from_str_radix(text(&header[124..136])?.trim(), 8).map_err(fail)?;
            match header[156] {
                b'5' => continue,
                b'0' | 0 if safe(&name) => {}
                _ => return Err(fail(format!("{name:?} is not a plain file with a safe name"))),
            }
            total += size;
            if job.limit.is_some_and(|limit| total > limit) {
                return Err(fail("the unpacked files are over the limit"));
            }
            let path = format!("{}/{name}", job.into);
            let out = fs::open(Folder::Task, &path, Mode::Write)?;
            let mut left = size;
            while left > 0 {
                check_cancelled()?;
                let piece = read(archive, left.min(PIECE))?;
                fs::write(out, &piece)?;
                left -= piece.len() as u64;
            }
            fs::close(out);
            read(archive, size.next_multiple_of(BLOCK) - size)?;
            task::progress(total, None);
            files.push(TaskFile { file: out, path, size });
        }
    }
}

export_extractor!(Plugin);
```

# What the bot does

- **It asks `handles` only about names it knows as archives**, such as `.zip`, `.rar`, `.7z`, `.tar`, `.gz` and `.zst`.
  A format with another ending can't be added by a plugin today.
- **`handles` sees the name and size only.** The handle isn't open there. It has 5 seconds.
- **The highest priority goes first.** The bot's own reader has 2 and 7-Zip has 1. After an error the bot tries the next
  one, and if all fail it keeps the archive as it is.
- **It needs `fs:task`** to hand the archive over. The test kit doesn't check this.
- **It opens every file you return by its [`path`](crate::types::TaskFile::path)** and measures it. A path outside the
  task folder, or through a link, fails the call. The handle and size you return are not used.
- **It deletes the archive after a success.**

# Rules for an extractor

- Unpack into [`into`](crate::types::ExtractJob::into) only. In the bot, opening a file for writing makes the folders on
  the way; the test kit doesn't, so make them in the test.
- Refuse names from the archive that are absolute or hold `..`. The bot refuses them too.
- Stop at [`limit`](crate::types::ExtractJob::limit). A small archive can hold far more than fits on the disk.
- **A plugin has 10 seconds of computing time for the whole call.** Copying is cheap, but decompressing many gigabytes
  isn't: for that, run a program. See [limits](crate::guide::limits).
