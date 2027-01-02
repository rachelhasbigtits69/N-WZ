From an empty folder to a plugin the bot installs: a `/hello` command.

The [project template](https://github.com/SilentDemonSD/rmlx-plugin-template) makes all of this for you, with a test,
lints and a release workflow: `cargo generate SilentDemonSD/rmlx-plugin-template`. This page does it by hand, to show
what each part is for.

# 1. Set up

You need Rust 1.100 or newer and its WebAssembly target:

```sh
rustup target add wasm32-wasip2
cargo new --lib hello
cd hello
```

The name is the plugin's name everywhere: 2 to 32 of `a-z`, `0-9` and `_`, starting with a letter.

# 2. `Cargo.toml`

```toml
[package]
name = "hello"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
rmlx-plugin-api = "0.3.2"

[profile.release]
opt-level = "s"
lto = true
strip = true
```

`cdylib` makes the `.wasm` file. The profile only makes it smaller.

# 3. `src/lib.rs`

```rust,no_run
use rmlx_plugin_api::command::{Guest, export_command};
use rmlx_plugin_api::markup::Text;
use rmlx_plugin_api::types::{ButtonPress, Error, Invocation, Reply, Response};

struct Plugin;

impl Guest for Plugin {
    fn invoke(invocation: Invocation) -> Result<Reply, Error> {
        let name = match invocation.args.trim() {
            "" => "you",
            name => name,
        };
        let text = Text::plain("Hello ").bold(name);
        Ok(Reply { text: text.into(), buttons: Vec::new(), file: None, photo: None })
    }

    fn press(_: ButtonPress) -> Result<Response, Error> {
        Ok(Response { toast: None, alert: false, actions: Vec::new() })
    }
}

export_command!(Plugin);
```

Every kind of plugin has this shape: a type, the kind's `Guest` trait and the kind's export macro.

# 4. `plugin.toml`

```toml
name = "hello"
version = "0.1.0"
kind = "command"
api = "0.3"
description = "Says hello"
permissions = []

[[commands]]
name = "hello"
description = "Says hello"
usage = "/hello <name>"
```

The [manifest](crate::guide::manifest) page has every field.

# 5. Build

```sh
cargo build --release --target wasm32-wasip2
```

The plugin is `target/wasm32-wasip2/release/hello.wasm`.

# 6. Test

[`rmlx-plugin-template`](https://crates.io/crates/rmlx-plugin-template), the test kit, runs the built plugin without a
bot. See [testing](crate::guide::testing).

# 7. Package

Zip the two files the bot needs, side by side:

```sh
mkdir dist
cp plugin.toml target/wasm32-wasip2/release/hello.wasm dist/
cd dist && zip hello.zip plugin.toml hello.wasm
```

# 8. Install

In the bot, send `/plugins`, choose **Install**, then **Upload a .zip**, and send the file. The owner chooses
**Approve** and sends `/restart`. To let others install it, see [release](crate::guide::release).

# What to know before you write more

- **Every call runs in a new instance.** A `static` is empty again at the next call, a button press too. Keep what must
  last in [`kv`](crate::kv) or in a file.
- **Calls overlap.** The bot runs several calls of one plugin at once.
- **Pure Rust crates work**, if they build for `wasm32-wasip2`. Crates that open sockets, start threads or link C
  libraries don't: no `reqwest`, `tokio` or `openssl`.
- **Time and random numbers work**, as `std::time`, `std::thread::sleep` and the `getrandom` crate. `std::fs`,
  `std::net`, `std::process`, `std::thread::spawn`, environment variables and standard input have nothing behind them.
- **`println!` goes to the bot's log**, line by line, like [`log`](crate::log).
