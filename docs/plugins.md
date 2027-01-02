# Writing a plugin

A plugin is a WebAssembly component (`wasm32-wasip2`) that the bot loads into its plugin host. It reaches only what
its `plugin.toml` asks for and the owner approved. It never sees the bot token, the database, other plugins or
Telegram. A plugin works in both frontends, Telegram and the web, with no extra code.

This guide covers the package, the permissions, the interfaces, the guest SDK, testing, building and releasing. The
design behind it is in [architecture.md](architecture.md) section 10.

## The package

One folder, one plugin:

```
plugin.toml
Cargo.toml        a cdylib that depends on rmlx-plugin-api
src/lib.rs        implements one world's Guest trait and exports it
tests/plugin.rs   loads the built plugin on the mock host
```

`plugin.toml`:

```toml
name = "siteping"            # [a-z][a-z0-9_]{1,31}; the folder, the crate and the index id are the same word
version = "0.1.0"
kind = "command"             # command | resolver | uploader | search | extractor | compressor | downloader
api = "0.3"                  # major.minor of rmlx-plugin-api; the host takes only its own minor while the major is 0
description = "Checks that a site answers"
author = "you"
min_bot = "1.0.0"            # optional
platforms = ["*"]            # optional; or "linux-arm64" and so on
requires = []                # tools that must exist on this machine
permissions = ["net:example.com"]

[[commands]]                 # a command plugin needs at least one; only a command plugin has them
name = "siteping"            # 1 to 32 of a-z, 0-9, _; also each alias
aliases = []
access = "authorized"        # authorized | sudo | owner
description = "Check that example.com answers"
usage = "/siteping"
pending = "Checking..."      # optional: sent first, then edited into the reply
# attachment = { whole_up_to = 52428800, head = 5242880 }   # the replied media it reads; see below

[config_schema.timeout_secs] # the plugin's own settings; types integer, float, string, boolean, list
type = "integer"
default = 10
min = 1
max = 60
description = "Seconds to wait for the site"
# secret = true              # write-only: shown as *** and the last four characters
# choices = ["a", "b"]
```

A resolver may also set `domains = ["example.com", "*.example.com"]`: links to other hosts never reach it, and without
`domains` no link does. Only a resolver has `domains`. Unknown fields are refused.

### Which world

Each kind implements one world of the WIT package `rmlx:plugin@0.3.1` (`crates/plugin-api/wit/worlds.wit`) and
exports it with a macro:

| Kind | Trait and macro | You implement |
|---|---|---|
| `command` | `command::Guest`, `export_command!` | `invoke(Invocation) -> Reply`, `press(ButtonPress) -> Response` |
| `resolver` | `resolver::Guest`, `export_resolver!` | `accepts(Source) -> Option<u8>`, `resolve(Source) -> Resolution`, `release(handle)` |
| `uploader` | `uploader::Guest`, `export_uploader!` | `upload(UploadJob) -> Uploaded` |
| `search` | `search::Guest`, `export_search!` | `kinds() -> Vec<SearchKind>`, `search(Query) -> Vec<Hit>` |
| `extractor` | `extractor::Guest`, `export_extractor!` | `handles(TaskFile) -> Option<u8>`, `extract(ExtractJob)` |
| `compressor` | `compressor::Guest`, `export_compressor!` | `formats()`, `compress(CompressJob)` |
| `downloader` | `downloader::Guest`, `export_downloader!` | `accepts(Source) -> Option<u8>`, `download(Source)` |

`accepts` and `handles` return the priority the plugin claims; `None` declines. Every world imports `http`, `run`,
`fs`, `kv`, `config` and `log`. The worlds that work for a task (everything except `command` and `search`) also
import `task`: `task::progress(done, total)`, `task::ask(key, options)` and `task::cancelled()`. Check
`task::cancelled()` between steps: a cancelled resolver has 15 seconds to undo what it began, such as a torrent it added
to an account, and is then ended; the other plugins are ended at once. Only a command plugin imports `ai`.

## Permissions

`permissions` lists everything the plugin may reach. When it is installed, the owner is shown the list and approves it.
A new plugin starts disabled, except `direct_links`: every bot installs it once, at its first start, and approves it
without asking as long as it asks only for named sites and its own folder. Remove it in `/plugins` and it stays away.
For every other plugin, an update that asks for something the owner has not granted stays disabled until they
approve it. Anything not listed ends the call with a refusal; the user sees that the plugin could not answer, the log
names the plugin and the rule, and the bot goes on.

| Permission | Allows | Notes |
|---|---|---|
| `net:<host-glob>` | `http.send` to that host: `example.com`, `*.example.com` (subdomains, not the bare host), or `*` for any public host | Lowercase hosts only. Private, loopback, link-local and metadata addresses are refused after DNS and on every redirect, even when the glob matches, so the local daemons are out of reach. Ask for the narrowest host you can; `*` is a heavy ask |
| `run:<tool>` | `run.spawn` of that one tool | The tool must exist on the machine (list it in `requires`). Arguments are text or files the host opened for you |
| `fs:task` | `fs` in the task folder | A resolver, uploader, extractor, compressor or downloader works there |
| `fs:plugin-data` | `fs` in the plugin's own data folder | Paths are relative; a link is never followed; a path outside the folder is refused |
| `ai` | `ai.complete`, a command plugin only | One-shot completions from the bot's AI, charged to the user who ran the command. See below |

`kv`, `config` and `log` need no permission.

## The interfaces

- `http.send(request) -> response`: methods get, head, post, put, patch, delete; a body that is empty, bytes, a file
  the host streams from disk, or generated zeros; the response in `body`, discarded (`Sink::Discard`, counted only) or
  saved to a file you opened. `follow_redirects = false` returns the redirect itself, its target never reached. The
  SDK builds requests: `Request::get(url).header(..).timeout(..).send()`.
- `run.spawn(tool, args, progress, timeout_ms) -> output`: runs an approved tool and gives back its code, stdout and
  stderr. The host parses progress from the `progress` spec.
- `fs`: `open` (read, write, append), `read`, `write`, `close`, `list`, `remove`, in the task folder or the plugin's
  data folder.
- `kv`: `get`, `set`, `delete` on text by key. It survives restarts and is removed on uninstall. The SDK adds
  `kv::get_json` and `kv::set_json`.
- `config.get(key)` reads one of your `config_schema` settings (integer, float, text, boolean or list); an unset one
  reads as its default.
- `log.log(level, message)`: tagged with the plugin's name and rate-limited.
- `task` and `ai`, as above.

Limits per plugin (concurrent calls, response size, `kv` size, log rate, CPU time and memory per call) turn into an
error for you and never affect the bot. A reply's file must be inside your data folder and at most 50 MiB.

Errors are `types::Error { kind, key, args, detail }`: `key` is an i18n key and `detail` goes to the log.
Users also see the `detail` of an uploader, and that of a resolver when it starts with `ERROR:`. `kind` is one of refused,
not-found, timeout, too-large, cancelled, failed. `Error::failed(key, detail)` builds the common one. Never put a secret in `detail`.

### Replies and buttons

A command returns a `Reply`: text, rows of buttons, and optionally a file or a photo URL. Build text with
`markup::Text`, which escapes what you add (`bold`, `italic`, `underline`, `strike`, `code`, `pre`, `spoiler`, `quote`,
`link`, `push`, `line`). The markup is `b i u s code pre a blockquote tg-spoiler`; any other tag shows as text. A
callback button is `Button::data(text, "<plugin>:<action>[:<args>]")`, at most 64 bytes, and a press comes back to
`press`; `Button::url(text, url)` is a link button (`http://`, `https://` or `tg://`). `press` returns a `Response`
with an optional toast and `Action`s: `Edit(reply)`, `Send(reply)` or `Delete`. Keep multi-step state in `kv`.

With `attachment` in the command's manifest, a replied file up to `whole_up_to` bytes is fetched whole and a larger one
only its first `head` bytes, and it reaches you as a file handle in `Invocation`.

### AI

A command plugin with the `ai` permission can call `ai::complete(prompt, schema)`. It returns the model's text, or, with
a JSON Schema as `schema`, JSON text fitting it. There are no tools; prompt and answer sizes are capped; the plugin
never sees the key or the endpoint; and the answer is untrusted text: escape it into your reply and never run it. The
call fails when the bot has no AI set up. A reply of an `ai` plugin is shown to the user as the AI's.

## An example plugin

The `siteping` plugin below checks that a site answers, keeps a count in `kv`, and offers a button that checks again.
Its `plugin.toml` is the one at the top of this page, with `[config_schema.timeout_secs]`.

`Cargo.toml`:

```toml
[package]
name = "siteping"
version = "0.1.0"
edition = "2024"
publish = false

[workspace]                  # its own workspace, so it builds alone

[lib]
crate-type = ["cdylib"]

[dependencies]
rmlx-plugin-api = "0.3.2"

[dev-dependencies]
rmlx-plugin-template = "0.3.2"
tokio = { version = "1.54.1", features = ["rt", "macros"] }

[profile.release]
opt-level = "s"
lto = true
codegen-units = 1
strip = true
```

`src/lib.rs`:

```rust
use std::time::Duration;

use rmlx_plugin_api::command::{Guest, export_command};
use rmlx_plugin_api::config::{self, Value};
use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::markup::Text;
use rmlx_plugin_api::types::{Action, Button, ButtonPress, Error, Invocation, Reply, Response};
use rmlx_plugin_api::{kv, log};

struct Plugin;

fn reply(text: Text) -> Reply {
    let again = Button::data("Check again", "siteping:again");
    Reply { text: text.into(), buttons: vec![vec![again]], file: None, photo: None }
}

fn check() -> Result<Reply, Error> {
    let secs = match config::get("timeout_secs") {
        Some(Value::Integer(n)) => u64::try_from(n).unwrap_or(10),
        _ => 10,
    };
    let answer = Request::get("https://example.com/").timeout(Duration::from_secs(secs)).send()?;
    let checks = kv::get_json::<u64>("checks")?.unwrap_or(0) + 1;
    kv::set_json("checks", &checks)?;
    log::log(log::Level::Info, &format!("check {checks}: {}", answer.status));
    Ok(reply(Text::default().bold("example.com").push(&format!(": {} ({checks} checks)", answer.status))))
}

impl Guest for Plugin {
    fn invoke(_: Invocation) -> Result<Reply, Error> {
        check()
    }

    fn press(_: ButtonPress) -> Result<Response, Error> {
        Ok(Response { toast: None, alert: false, actions: vec![Action::Edit(check()?)] })
    }
}

export_command!(Plugin);
```

The crate is `rmlx_plugin_api` in code and `rmlx-plugin-api` in `Cargo.toml`. Take it from
[crates.io](https://crates.io/crates/rmlx-plugin-api) in a version whose `manifest::API` matches your `api`, and set
`rust-toolchain.toml` to the toolchain in RMLX's with the `wasm32-wasip2` target.

## Testing

The test kit crate [`rmlx-plugin-template`](https://crates.io/crates/rmlx-plugin-template) loads the built `.wasm` into a mock host that has the real host's permission rules and answers
from recordings, so a test never touches the network. `build(&manifest, package)` compiles it for `wasm32-wasip2`;
`Mock::load(&wasm, &plugin_toml)` loads it.

```rust
use std::path::Path;

use rmlx_plugin_template::types::Invocation;
use rmlx_plugin_template::{Mock, build};

#[tokio::test]
async fn answers_and_counts() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "siteping").unwrap();
    let mut mock = Mock::load(&wasm, &std::fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap();
    mock.fakes.answer("https://example.com/", "hello");
    let invocation = Invocation { command: "siteping".into(), args: String::new(), user: 1, attachment: None };
    let reply = mock.invoke(&invocation, None).await.unwrap().unwrap();
    assert_eq!(reply.text, "<b>example.com</b>: 200 (1 checks)");
    mock.check_command(&invocation).await.unwrap();
}
```

`mock.fakes` holds what the host would have answered: `answer(url, body)` for a request, `complete(prompt, answer)` for
`ai.complete`, `tool(name, stdout)` for `run.spawn`, and `task_folder`, a real temporary folder for task files. A
request to a host you did not declare fails with the same error kind as in the bot. The `check_*` methods (`check_command`,
`check_resolver`, `check_uploader`, `check_search`, `check_extractor`, `check_compressor`, `check_downloader`) run the
checks the bot's own adapters pass; run the one for your kind.

## Building

```sh
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2      # target/wasm32-wasip2/release/<name>.wasm
cargo test
```

The release files are the `.wasm`, a copy of `plugin.toml` as `<name>.plugin.toml`, and a `SHA256SUMS` over both:

```sh
cd dist && sha256sum <name>.wasm <name>.plugin.toml > SHA256SUMS
```

The bot checks the `.wasm`'s sha256 on install, reads `plugin.toml` before it downloads anything, and compiles the
plugin once into a cache it rebuilds when the bot or the machine changes.

## Releasing and the index

A plugin is installed from a GitHub repository, a `.zip` upload (16 MB compressed, 48 MB unpacked, 512 entries, no
links or path traversal), a URL, or the marketplace. The release tag is `v<version>` for a repository with one plugin
and `<plugin>-v<version>` in a repository with several, such as `rmlx-plugins`. While a repository is private, the bot
needs `PLUGIN_GITHUB_TOKEN` to read it, and releases are made by hand with `gh release create <tag> dist/*`.

The marketplace is an `index.json`. An entry names the plugin and where to get it, either by repository or by a direct
URL with its checksum:

```json
{
  "id": "siteping",
  "name": "SitePing",
  "version": "0.1.0",
  "author": "you",
  "description": "Checks that a site answers",
  "tags": ["command", "tools"],
  "repo": "<OWNER>/<REPO>"
}
```

```json
{ "id": "siteping", "name": "SitePing", "version": "0.1.0", "url": "<HTTPS_URL_OF_THE_WASM>", "sha256": "<SHA256_HEX>" }
```

`id` is the plugin's `name`. The bot's own marketplace lists the official index from the `rmlx-plugins` repository;
`PLUGIN_INDEXES` adds more. To get a plugin into the official index, add a folder under `plugins/` of `rmlx-plugins`
(the folder, the package, `name` and the `id` are the same word), a line in the workspace `members`, a test, an
`index.json` entry and a row in its README, and release it with `just release <plugin>`.

## Installing, as the owner

`/plugins` shows what is installed and the marketplace. Install is for sudo users and shows the permissions to approve;
enable, disable, update and uninstall are for the owner. A plugin is enabled at the next `/restart`. Uninstalling removes
its folder, its cache, its settings and its stored values. WZML-X plugins are not loaded: they have to be installed
again from the RMLX index.
