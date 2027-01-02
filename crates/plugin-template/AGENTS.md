# rmlx-plugin-template: notes for coding agents

This crate is the **test kit** for plugins of the RMLX Telegram bot: a mock of the bot's plugin host. The GitHub
repository of the same name is something else, a **project template** whose plugins use this crate in their tests. The
plugin itself is written with the crate `rmlx-plugin-api`.

## Where things are

| Path | Holds |
|---|---|
| `docs/first_test.md` | All files of a plugin with a test, from an empty folder |
| `docs/<kind>.md` | A complete plugin and test for `command`, `resolver`, `downloader`, `uploader`, `search`, `extractor`, `compressor` |
| `docs/fakes.md` | How to fake HTTP, programs, AI, settings, choices, files, a cancelled task |
| `docs/checks.md` | Every rule of the `check_*` methods, with the fix |
| `docs/differences.md` | What the real bot does and this mock doesn't |
| `docs/troubleshooting.md` | Messages and their causes |
| `src/mock.rs` | `Mock`: `load` and one method for each function of a plugin |
| `src/fakes.rs` | `Fakes`, `Answer`, `ToolRun` |
| `src/checks.rs` | The `check_*` methods |
| `src/imports.rs`, `src/ai.rs` | What the mock answers to the plugin |
| `src/guest.rs` | `build` |

## Testing a plugin

1. `rustup target add wasm32-wasip2`.
2. In the plugin's `Cargo.toml`: `crate-type = ["cdylib"]`, and this crate and `tokio` (`rt`, `macros`) under
   `[dev-dependencies]`, never under `[dependencies]`.
3. Copy `tests/plugin.rs` from `docs/<kind>.md` and change the package name in `build`.
4. Record the answers in `mock.fakes`, call the plugin, compare the result.
5. Test an error answer too, then finish with `check_<kind>`.
6. Run `cargo test`. The first run takes minutes.

## Rules the bot enforces and the checks test

- Button data is `<plugin name>:<action>[:<args>]`, at most 64 bytes, `<action>` from `a-z0-9_`.
- A cancelled task ends in an `Error` with the kind `Cancelled`. Pass such an error on with `?`.
- Progress never goes down.
- A search returns at most `query.limit` hits.
- `accepts`, `handles`, `kinds` and `formats` say yes to what the plugin is made for.
- A host, a program, a folder or the AI needs its permission in `plugin.toml`.

## Common mistakes

- One `unwrap()` after `.await` leaves the plugin's own `Result`. `accepts`, `release`, `kinds`, `handles` and `formats`
  have only one result; all other calls have two.
- `fakes.answer` is for `GET` with status 200. Push an `Answer` for anything else.
- The URL must match exactly, with the query in the same order.
- `fakes.requests` is in capitals: `METHOD::GET HTTPS://EXAMPLE.COM/`.
- Settings take `rmlx_plugin_template::manifest::Value`, not `config::Value`.
- The mock makes no folders and its programs write no files. Make them in the test.
- `check_extractor` unpacks into `extracted`, which must exist. `check_compressor` packs into `packed`.
- Don't put a timeout around a call: a dropped call loses `mock.fakes`.
- Don't weaken a check or use a real site to make a test pass.

## Working on this crate

It lives in the workspace of the RMLX repository and has the same version as `rmlx-plugin-api`.

```sh
cargo nextest run -p rmlx-plugin-template
cargo test -p rmlx-plugin-template --doc
RUSTDOCFLAGS='-D warnings' cargo doc -p rmlx-plugin-template --no-deps
cargo clippy -p rmlx-plugin-template --all-targets -- -D warnings
```

- Each source file starts with one paragraph that names its functions. Besides that, only rustdoc on public items.
- A change in `src/imports.rs` or `src/checks.rs` changes `docs/differences.md`, `docs/checks.md` or
  `docs/troubleshooting.md` too: they quote its messages.
- `guide` is compiled only for the documentation. Its pages are the files in `docs/`.
- `#[tokio::test]` functions in the docs aren't type-checked by the doctests. Copy an example into a project to try it.
