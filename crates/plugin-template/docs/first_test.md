From an empty folder to a plugin with a passing test. No bot, no Telegram account and no network calls by the plugin.

If you want the files made for you, use the project template instead: `cargo generate SilentDemonSD/rmlx-plugin-template`
asks for the kind of plugin and gives you a project with this crate already set up.

# 1. The target

A plugin is a WebAssembly component. Rust builds it with one more target:

```sh
rustup target add wasm32-wasip2
```

# 2. Four files

```text
hello/
  Cargo.toml
  plugin.toml
  src/lib.rs
  tests/plugin.rs
```

`Cargo.toml`

```toml
[package]
name = "hello"
version = "0.1.0"
edition = "2024"
publish = false

[workspace]

[lib]
crate-type = ["cdylib"]

[dependencies]
rmlx-plugin-api = "0.3.2"

[dev-dependencies]
rmlx-plugin-template = "0.3.2"
tokio = { version = "1", features = ["rt", "macros"] }

[profile.release]
opt-level = "s"
strip = true
```

- `cdylib` is what makes cargo write a `.wasm` file.
- This crate belongs under `[dev-dependencies]`. It runs on your machine and can't be part of a plugin.
- The empty `[workspace]` keeps the project on its own when it lies inside another one.

`plugin.toml`

```toml
name = "hello"
version = "0.1.0"
kind = "command"
api = "0.3"
description = "Says hello"

[[commands]]
name = "hello"
usage = "/hello <name>"
```

`src/lib.rs`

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
# fn main() {}
```

`tests/plugin.rs`

```rust,no_run
use std::path::Path;

use rmlx_plugin_template::types::Invocation;
use rmlx_plugin_template::{Mock, build};

fn load() -> Mock {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "hello").unwrap();
    Mock::load(&wasm, &std::fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap()
}

#[tokio::test]
async fn it_says_hello() {
    let mut mock = load();
    let call = Invocation { command: "hello".into(), args: "<you>".into(), user: 1, attachment: None };

    let reply = mock.invoke(&call, None).await.unwrap().unwrap();
    assert_eq!(reply.text, "Hello <b>&lt;you&gt;</b>");

    mock.check_command(&call).await.unwrap();
}
# fn main() {}
```

# 3. Run it

```sh
cargo test
```

The first run takes minutes: it compiles the WebAssembly runtime for the test and then the plugin. After that, only what
you changed is built.

# What the test does

1. [`build`](crate::build) compiles the plugin the way it is released and returns the `.wasm` file.
2. [`Mock::load`](crate::Mock::load) reads the manifest and loads the file into a sandbox.
3. [`invoke`](crate::Mock::invoke) sends the command. The first `unwrap` is for a crash, the second for an `Error` the
   plugin returned.
4. [`check_command`](crate::Mock::check_command) runs the command once more and checks the bot's rules.

# Good to know

- **Load a new `Mock` in every test.** It has its own folders and records, so tests can run side by side. They do build
  the plugin one after another, so cargo's `Blocking waiting for file lock` is normal.
- **In a workspace**, give `build` the workspace's `Cargo.toml` or the plugin's own; both work.
- **A plugin that prints** prints nowhere here. Use `log::log` in the plugin and read
  [`fakes.logs`](crate::Fakes::logs).

Next: [fake what the plugin asks for](crate::guide::fakes), or go to the page of your kind of plugin:
[command](crate::guide::command), [resolver](crate::guide::resolver), [downloader](crate::guide::downloader), [uploader](crate::guide::uploader),
[search](crate::guide::search), [extractor](crate::guide::extractor), [compressor](crate::guide::compressor).
