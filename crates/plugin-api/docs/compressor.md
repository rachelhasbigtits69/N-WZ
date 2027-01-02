A compressor packs a task's files into an archive. It implements [`compressor::Guest`](crate::compressor::Guest) and
exports it with `export_compressor!`.

**The bot asks a compressor plugin first, for the first format in its [`formats`](crate::compressor::Guest::formats).**
With one installed, `-z` makes that format. If the plugin fails, the bot makes a `.zip` itself.

# A whole plugin

It packs with the `7z` program.

`plugin.toml`

```toml
name = "zip_7z"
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
```

# What the bot does

- **It asks `formats` once, when it starts**, and waits at most 5 seconds.
- **It gives [`source`](crate::types::CompressJob::source), a file or a folder, and every file in it** as
  [`files`](crate::types::CompressJob::files), open for reading. Pack either.
- **No file, or the source itself, isn't an archive.** The bot takes that as a failure.
- **It opens every file you return by its [`path`](crate::types::TaskFile::path)** and measures it. A path outside the
  task folder, or through a link, fails the call.
- **It deletes the source after a success.** Return an error when anything was left out.

# Rules for a compressor

- With [`volume_size`](crate::types::CompressJob::volume_size), split the archive into `<output>.001`, `<output>.002`
  and so on, and return every part.
- **Never make an open archive when a password was asked for.** Return an error if you can't set it or can't split.
