<p align="center">
  <img src="https://raw.githubusercontent.com/SilentDemonSD/rmlx-plugins/main/assets/rmlx-plugins.png" alt="RMLX plugins" width="100%">
</p>

# rmlx-plugin-api

**Write plugins for the [RMLX](https://github.com/SilentDemonSD/RMLX) Telegram bot, in Rust.** RMLX downloads from many
sources, processes the files and uploads them. A plugin adds a command, a site, a host or an archive format to it.

A plugin is one small WebAssembly file that runs on every system the bot runs on. It works in a sandbox and reaches only
what its `plugin.toml` asks for and the bot's owner approves. This crate is not related to the `rmlx` machine learning
crates.

## A whole plugin

`src/lib.rs`, a `/hello` command:

```rust,no_run
use rmlx_plugin_api::command::{Guest, export_command};
use rmlx_plugin_api::markup::Text;
use rmlx_plugin_api::types::{ButtonPress, Error, Invocation, Reply, Response};

struct Plugin;

impl Guest for Plugin {
    fn invoke(invocation: Invocation) -> Result<Reply, Error> {
        let text = Text::plain("Hello ").bold(&invocation.args);
        Ok(Reply { text: text.into(), buttons: Vec::new(), file: None, photo: None })
    }

    fn press(_: ButtonPress) -> Result<Response, Error> {
        Ok(Response { toast: None, alert: false, actions: Vec::new() })
    }
}

export_command!(Plugin);
```

`plugin.toml`, what the bot and its owner read about it:

```toml
name = "hello"
version = "0.1.0"
kind = "command"
api = "0.3"
description = "Says hello"

[[commands]]
name = "hello"
description = "Says hello"
```

`Cargo.toml` needs a `cdylib` and this crate:

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
rmlx-plugin-api = "0.3.2"
```

Build it:

```sh
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
```

[Your first plugin](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/first_plugin/) goes on from here to a
package the bot installs.

## Kinds of plugin

Each has a module with a `Guest` trait to implement and a macro that exports it. The links lead to a whole example and
the rules of the bot.

| Kind | What it does |
|---|---|
| [`command`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/command/) | Adds bot commands, with buttons, pictures and files |
| [`resolver`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/resolver/) | Turns a site's link into one the bot can download |
| [`uploader`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/uploader/) | Uploads a task's files to a host |
| [`search`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/search/) | Adds a source to `/search` |
| [`extractor`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/extractor/) | Unpacks an archive |
| [`compressor`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/compressor/) | Packs files |
| [`downloader`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/downloader/) | Downloads a source itself |

Each page says when the bot asks the plugin, and what goes first when several can do the job.

## What a plugin can use

| Module | For | Permission |
|---|---|---|
| [`http`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/http/) | Web requests | `net:<host>` |
| [`fs`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/files/) | The task's files and the plugin's own | `fs:task`, `fs:plugin-data` |
| [`run`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/programs/) | A program on the bot's machine | `run:<tool>` |
| [`ai`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/ai/) | One answer from the bot's AI, for commands | `ai` |
| [`config`, `kv`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/settings/) | The owner's settings, and saved values | none |
| [`task`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/tasks/) | Progress, questions, cancelling | none |
| [`markup`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/markup/) | Message text, with what it adds escaped | none |
| [`log`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/log/) | Lines in the bot's log | none |

## Where to go next

- **[The guide](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/)** has a page for each topic: every field
  of [`plugin.toml`](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/manifest/),
  [errors](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/errors/),
  [limits](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/limits/),
  [publishing](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/release/) and more. The same pages are in
  this package's `docs` folder.
- **[The project template](https://github.com/SilentDemonSD/rmlx-plugin-template)**, a GitHub repository, makes a
  project that builds, with a test and a release workflow.
- **[The test kit](https://crates.io/crates/rmlx-plugin-template)**, a crate of the same name, runs a built plugin
  without a bot.
- **[The official plugins](https://github.com/SilentDemonSD/rmlx-plugins)** are real examples.
- **Coding agents** start with `AGENTS.md` in this package.

## Versions

The version is the interface's, not the bot's. While it is `0.x`, a bot loads only plugins of its own minor version:
`api = "0.3"` goes with `rmlx-plugin-api` 0.3. The features `host` and `manifest` are for the bot and the test kit; a
plugin leaves them off.

## Licence

MIT or Apache-2.0, at your option. A plugin can carry any licence.
