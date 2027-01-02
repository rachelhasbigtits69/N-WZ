Files, with [`fs`](crate::fs). There are two folders, each with its own permission:

| [`Folder`](crate::fs::Folder) | Permission | |
|---|---|---|
| `Task` | `fs:task` | The task's files. Gone when the task is over. A command or search has no task |
| `PluginData` | `fs:plugin-data` | The plugin's own files |

**The data folder stays when the plugin is updated**, so a new version must read what an older one wrote. It is removed
when the plugin is uninstalled. For small values use [`kv`](crate::kv).

```rust,no_run
use rmlx_plugin_api::fs::{self, Folder, Mode};
use rmlx_plugin_api::types::{Error, ErrorKind};

fn load(name: &str) -> Result<Option<Vec<u8>>, Error> {
    let file = match fs::open(Folder::PluginData, name, Mode::Read) {
        Err(e) if matches!(e.kind, ErrorKind::NotFound) => return Ok(None),
        opened => opened?,
    };
    let mut bytes = Vec::new();
    loop {
        let piece = fs::read(file, 1 << 20)?;
        if piece.is_empty() {
            break;
        }
        bytes.extend(piece);
    }
    fs::close(file);
    Ok(Some(bytes))
}

fn save(name: &str, bytes: &[u8]) -> Result<(), Error> {
    let file = fs::open(Folder::PluginData, name, Mode::Write)?;
    fs::write(file, bytes)?;
    fs::close(file);
    Ok(())
}
```

# Paths

- A path is relative to its folder, with `/`: `cache/a.json`. An absolute path or one with `..` is refused, and so is
  one through a link.
- `""` is the folder itself, for [`list`](crate::fs::list) only.
- Opening a file for writing makes the folders on the way.
- A new file's name can't start with a dot, hold a control character or have `..` in it. On Windows some more names are
  refused, such as those with `:` or `?`.

# Handles

- A [`FileHandle`](crate::types::FileHandle) is a number that stands for an open file, not a path.
- It works only in the call that opened or got it. Never save one.
- [`read`](crate::fs::read) returns at most 1 MiB, and may return less. Only an empty answer is the end of the file.
- There is no seek. To read from the start again, open the file again.
- A handle opened for writing can't be read, and the other way round.
