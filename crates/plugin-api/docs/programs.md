Programs that are installed on the bot's machine, with [`run::spawn`](crate::run::spawn). Each needs a `run:<tool>`
permission and should be listed in `requires`.

```rust,no_run
use rmlx_plugin_api::run::{self, Arg};
use rmlx_plugin_api::types::{Error, FileHandle, ProgressSpec};

fn probe(file: FileHandle) -> Result<Vec<u8>, Error> {
    let mut args: Vec<Arg> = ["-v", "error", "-show_format", "-of", "json"].map(|arg| Arg::Text(arg.into())).into();
    args.push(Arg::File(file));
    let ran = run::spawn("ffprobe", &args, &ProgressSpec::None, Some(60_000))?;
    if ran.code != 0 {
        return Err(Error::failed("plugin_failed", String::from_utf8_lossy(&ran.stderr)));
    }
    Ok(ran.stdout)
}
```

# What to know

- **There is no shell.** `*`, `|`, `>` and `$HOME` mean nothing. Each argument is one entry of the list.
- **A program that fails is an `Ok`.** Look at [`code`](crate::run::Output::code). An `Err` means it didn't run to its
  end.
- **Give a file as [`Arg::File`](crate::run::Arg::File)**, which becomes its path. To let the program write a file, open
  that for writing first.
- **Text that names a path** must be relative or inside the plugin's folders. `/etc/passwd`, `../x` and `out=/tmp/x` are
  refused.
- **Text from a user or a site can start with `-`** and be taken for an option. Put `--` before it if the program knows
  that, or refuse it.
- **It starts in the task folder** if the plugin has `fs:task` and works on a task, else in the plugin's data folder.
- **Its environment is empty** but for `PATH`, `HOME`, `TMPDIR`, `LANG` and what Windows needs.
- **It may print 16 MiB.** Of its error output you get the last 64 KiB.
- Without a time limit it may run for 48 hours. A cancelled task ends it.

# Progress

With a [`ProgressSpec`](crate::types::ProgressSpec) the bot reads the progress of the program and shows it for the task:

| | |
|---|---|
| `None` | Not at all |
| `Percent` | From what stands before the last `%` in each line, as `7z -bsp1` prints it |
| `Pattern(regex)` | From the first group of the expression, a percentage |
| `Bytes(total)` | From the size of the files that the program got open for writing |

`Percent` and `Pattern` are shares of the task's total, so call [`task::progress`](crate::task::progress) with a total
first if the bot didn't set one.
