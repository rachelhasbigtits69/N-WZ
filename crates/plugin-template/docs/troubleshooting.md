Look for the message you got. The text in `code` is what this crate prints; other text around it comes from cargo, the
system or the WebAssembly runtime and can change.

# Which `unwrap` failed?

```text
mock.invoke(&call, None).await.unwrap().unwrap()
                               1        2
```

| | You see | It means |
|---|---|---|
| 1 | A long text with a `wasm backtrace`, or a text from the system | The plugin **crashed** (a trap), or the call **couldn't be made** |
| 2 | `Error { kind: ..., key: "plugin_failed", ..., detail: "..." }` | The plugin ran and **returned an error**. `detail` says why |

`accepts`, `release`, `kinds`, `handles` and `formats` have only the first.

# Building

`build` returns `building the hello plugin failed: ...` with cargo's exit code. The reason is above it, in cargo's own
output. Run `cargo test -- --nocapture` if you don't see it.

| Cargo says | Do this |
|---|---|
| ``can't find crate for `std` `` or ``for `core` ``, and ``the `wasm32-wasip2` target may not be installed`` | `rustup target add wasm32-wasip2`. With a `rust-toolchain.toml`, run it in that folder: each toolchain has its own targets |
| ``package ID specification `...` did not match any packages`` | The second argument of `build` is `name` in the plugin's `[package]` |
| Errors in a crate such as `mio`, `ring` or `openssl-sys` | That crate can't be built for a plugin. Use the plugin's own `http`, `fs` and `run` |
| Errors in `wasmtime` | This crate is under `[dependencies]`. Move it to `[dev-dependencies]` |
| `Blocking waiting for file lock` | Normal: the tests build the plugin one after another |

If the build works but `Mock::load` says `failed to read input file: ...`, `Cargo.toml` lacks `crate-type = ["cdylib"]` under
`[lib]`, or `[lib]` sets another `name`.

# Loading

`Mock::load` fails with one of these:

| Message | Do this |
|---|---|
| `plugin.toml: ...` | The file isn't valid TOML, a key is unknown or missing, or a permission is wrong. `net:` takes a lowercase host without scheme or path |
| `name: ...`, `commands: ...`, `domains: ...` and other fields | The manifest breaks the rule in the message |
| `api 0.2 is not this host's 0.3` | Set `api = "0.3"`, and use the same version of `rmlx-plugin-api` and this crate |
| ``component imports instance `rmlx:plugin/ai@0.3.1`, but a matching implementation was not found in the linker`` | The plugin uses a function its kind doesn't have: `ai` is for command plugins only, and `task` isn't for command and search plugins. Often `kind` in `plugin.toml` is wrong. Or the two crates have different versions |

# The call couldn't be made

| Message | Do this |
|---|---|
| The system's text for a missing file | A path given to `upload`, `extract`, `handles`, `compress` or as an attachment doesn't exist. Paths are in `mock.fakes.task_folder`; an attachment's path isn't |
| ``no export `accepts` found``, or another function | The plugin has another kind than the call or the manifest. The name is the first function that is missing, not always the one you called. A wrong `kind` in `plugin.toml` shows up here when the plugin uses nothing that kind lacks; else `load` fails |

# The plugin crashed

The outer error, or a check that says `the call trapped`. The runtime gives a `wasm backtrace` and a reason, most often
``wasm trap: wasm `unreachable` instruction executed``: the plugin panicked, by `unwrap()`, `expect()`, an index out of
range or `panic!`.

The panic's own message is lost, because what a plugin prints goes nowhere. To find the place, log before it and read the
lines after the crash; they are kept:

```no_run
# use rmlx_plugin_template::{Mock, types::Invocation};
# async fn test(mut mock: Mock, call: Invocation) {
if mock.invoke(&call, None).await.is_err() {
    panic!("the plugin crashed after {:?}", mock.fakes.logs);
}
# }
```

In the plugin, return an `Error` instead: `?`, `unwrap_or_default()` or `let ... else`.

# A request without an answer

```text
no answer recorded for https://api.example.com/files?id=1
```

The error's kind is `NotFound`. The host is allowed, but no answer has this method **and** this exact URL. Compare it with
your answer: the method (`fakes.answer` is only for `GET`), the order of the query, `%20` or `+` for a space, a last
`/`, `www.`. `mock.fakes.requests` shows what was asked, in capitals. After a redirect, the message has the new address.

For the AI the text is `no recorded answer for the prompt "..."`, and the prompt must match exactly.

# A permission is refused

The error's kind is `Refused` and its key `plugin_refused`.

| `detail` | Do this |
|---|---|
| `https://cdn.example.com/a is not a declared host` | Add `net:cdn.example.com`. `net:*.example.com` covers subdomains, not `example.com` itself. The host of a redirect counts too |
| `run:ffprobe is not in the manifest` | Add `run:ffprobe` |
| `fs:task is not in the manifest`, `fs:plugin-data is not in the manifest` | Add that permission |
| `ai is not in the manifest` | Add `ai` |
| `"../a" leaves the folder` | A path must be relative and without `..` |
| `file handle 3 is not open` | The plugin used a handle after closing it, or one from an earlier call |

Ask only for what the plugin needs. The owner of the bot reads the list before approving it.

# Other errors from the host

| `detail` | Kind | Do this |
|---|---|---|
| `ffprobe is not installed` | `NotFound` | Record it with `fakes.tool("ffprobe", "...")` |
| The system's text for a missing file or path | `Failed` | Write the input file in the test, or make the folder the plugin writes into |
| `<question>: no answer` | `Timeout` | Add a choice with `fakes.choices.push_back(0)` |
| `<question>: no option 5` | `Failed` | The choice is higher than the last option. The first one is 0 |
| `the task was cancelled` | `Cancelled` | `fakes.cancelled` is still `true` from before |
| `the plugin's storage is over 1 MiB` | `TooLarge` | Store less in `kv` |

# Something looks empty

| You see | Because |
|---|---|
| All of `mock.fakes` is empty, and files can't be found | A call was dropped before its end, such as by a timeout or `select!`. Load a new `Mock` |
| A setting is unset | The key is spelled differently, or `config_schema` has no `default` |
| `progress` has only the last run | A `check_*` method clears it first |
| The output of `println!` is nowhere | The plugin's output is lost. Use `log::log` |

# The test never ends

The plugin loops, and the mock has no time limit. Stop it, and look for a loop that waits for something the mock doesn't
change, such as a status that a site would update: a URL always gives the same answer, and `cancelled` doesn't change
during a call.

A rule's name in front of the message, such as `stops_on_cancel:`, comes from a [check](crate::guide::checks).
