<p align="center">
  <img src="https://raw.githubusercontent.com/SilentDemonSD/rmlx-plugin-template/main/assets/rmlx-plugin-template.png" alt="rmlx-plugin-template: test RMLX plugins without a bot" width="100%">
</p>

# rmlx-plugin-template

**The test kit for [RMLX](https://github.com/SilentDemonSD/RMLX) plugins.** It builds your plugin, runs the real `.wasm`
file in a sandbox like the bot's, answers its requests with what you recorded, and checks the rules the bot holds plugins
to. No bot, no Telegram account, no internet.

> **Two things have this name.** The GitHub repository
> [`rmlx-plugin-template`](https://github.com/SilentDemonSD/rmlx-plugin-template) is the **project template**: it gives
> you a ready plugin project. This crate is the **test kit** that project uses in its tests. A plugin itself is written
> with [`rmlx-plugin-api`](https://docs.rs/rmlx-plugin-api).

```rust,no_run
use std::path::Path;

use rmlx_plugin_template::types::Invocation;
use rmlx_plugin_template::{Mock, build};

#[tokio::test]
async fn it_says_hello() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "hello").unwrap();
    let manifest = std::fs::read_to_string(dir.join("plugin.toml")).unwrap();
    let mut mock = Mock::load(&wasm, &manifest).unwrap();

    mock.fakes.answer("https://api.example.com/greeting", "Hello");
    let call = Invocation { command: "hello".into(), args: "you".into(), user: 1, attachment: None };
    let reply = mock.invoke(&call, None).await.unwrap().unwrap();
    assert_eq!(reply.text, "Hello <b>you</b>");

    mock.check_command(&call).await.unwrap();
}
```

The first `unwrap` after `await` is for a crash, the second for an error your plugin returned.

**New here? Start with [the first test](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/first_test/index.html)**:
from an empty folder to a passing test, with every file to copy.

## Setup

A new plugin, with this crate already in place:

```sh
rustup target add wasm32-wasip2
cargo install cargo-generate just
cargo generate SilentDemonSD/rmlx-plugin-template
```

Or add it to a plugin you have:

```toml
[dev-dependencies]
rmlx-plugin-template = "0.3.2"
tokio = { version = "1", features = ["rt", "macros"] }
```

Keep its version the same as that of `rmlx-plugin-api`.

## What it does

| | |
|---|---|
| **Builds** | `build` compiles the plugin for `wasm32-wasip2`, as for a release |
| **Loads** | `Mock::load` reads `plugin.toml` and applies its permissions |
| **Answers** | `mock.fakes` holds the HTTP answers, program output, AI answers, settings, choices and files |
| **Calls** | One method for each function of each kind of plugin |
| **Records** | Requests, program runs, prompts, logs, progress and stored values |
| **Checks** | `check_*` runs the plugin and names the rule it broke, such as `stops_on_cancel` |

| Kind | Calls | Check |
|---|---|---|
| command | `invoke`, `press` | `check_command` |
| resolver | `accepts`, `resolve`, `release` | `check_resolver` |
| downloader | `accepts`, `download` | `check_downloader` |
| uploader | `upload` | `check_uploader` |
| search | `kinds`, `search` | `check_search` |
| extractor | `handles`, `extract` | `check_extractor` |
| compressor | `formats`, `compress` | `check_compressor` |

## Guide

| | |
|---|---|
| [First test](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/first_test/index.html) | From an empty folder to a passing test |
| [Fakes](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/fakes/index.html) | HTTP, programs, AI, settings, choices, files, a cancelled task |
| [Command](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/command/index.html), [resolver](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/resolver/index.html), [downloader](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/downloader/index.html), [uploader](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/uploader/index.html), [search](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/search/index.html), [extractor](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/extractor/index.html), [compressor](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/compressor/index.html) | A complete plugin of each kind with its test |
| [Checks](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/checks/index.html) | Every rule: what breaks it, how to fix it |
| [Differences](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/differences/index.html) | What the real bot does and the mock doesn't |
| [Troubleshooting](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/troubleshooting/index.html) | The messages and what they mean |

The same pages are in `docs/` of this package, and `AGENTS.md` is a short version for coding agents.

## Good to know

- **It isn't the bot.** The bot's limits on time and memory and its ban on private addresses aren't copied.
  [Differences](https://docs.rs/rmlx-plugin-template/latest/rmlx_plugin_template/guide/differences/index.html) has the
  whole list.
- **An answer matches the method and the exact URL.** A request without one is an error in the plugin, not a real
  request.
- **The first `cargo test` takes minutes.** It compiles the WebAssembly runtime and then your plugin.
- **Await each call to its end.** A dropped call takes `mock.fakes` with it.
- **The bot isn't released yet.** You can build and test plugins today, but not run them in a bot.

## Licence

MIT or Apache-2.0, at your option.
