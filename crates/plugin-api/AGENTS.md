# AGENTS.md: writing an RMLX plugin with a coding agent

`rmlx-plugin-api` is the SDK for plugins of the RMLX Telegram bot. A plugin is a WebAssembly component for
`wasm32-wasip2` and a `plugin.toml`. This package has all you need to write one; you don't need the bot's source.

Two things share the name `rmlx-plugin-template`. The **crate** is the test kit, which runs a built plugin without a
bot. The **GitHub repository** is a template for a new project.

## Where things are

| Question | File |
|---|---|
| Which kind of plugin, and a whole example of it | `docs/command.md`, `resolver.md`, `uploader.md`, `search.md`, `extractor.md`, `compressor.md`, `downloader.md` |
| Set up, build, package and install by hand | `docs/first_plugin.md` |
| Every field of `plugin.toml` | `docs/manifest.md`, `docs/permissions.md` |
| Requests, files, programs, AI, settings and saved values | `docs/http.md`, `files.md`, `programs.md`, `ai.md`, `settings.md` |
| What the user sees of an error; progress and cancelling | `docs/errors.md`, `docs/tasks.md` |
| Memory, time and sizes | `docs/limits.md` |
| Tests | `docs/testing.md`, then the test kit's own docs |
| Releases, archives and the marketplace | `docs/release.md` |
| Exact types and functions | `wit/*.wit`: `wit/worlds.wit` has each kind's functions, `wit/types.wit` the records |
| The Rust helpers over them | `src/http.rs`, `src/kv.rs`, `src/markup.rs`, `src/lib.rs` |

Names in WIT have dashes; in Rust `plugin-data` is `PluginData` and `whole-up-to` is `whole_up_to`.

## Steps

1. Choose the kind. A page that leads to a file is a resolver, not a downloader. A lookup or tool is a command.
2. Copy the example of that kind: `Cargo.toml` from `docs/first_plugin.md`, `plugin.toml` and `src/lib.rs` from its
   page.
3. Look at the real answers of the site before you parse them. Don't guess fields.
4. List the exact hosts in `permissions`, those of redirects too.
5. Write tests with recorded answers: one that works, one "not found", one error, and the test kit's check for the kind.
6. Run the commands below.

```sh
cargo fmt
cargo clippy --target wasm32-wasip2 -- -D warnings
cargo build --release --target wasm32-wasip2
cargo test
```

## Rules the bot enforces

- Only what `permissions` lists works. Private addresses never do.
- `plugin.toml` with an unknown field or a bad value isn't installed.
- `name` is `[a-z][a-z0-9_]{1,31}`. `api` is `"0.3"` for this version of the crate.
- A button's data starts with `<plugin's name>:<action>` and has at most 64 bytes, or the whole reply is refused.
- 10 seconds of computing time for each call, 256 MiB of memory, 16 MiB for an answer in memory.
- 120 seconds for a command or search.

## Common mistakes

- **A `static` to remember something.** Every call is a new instance. Use `kv`.
- **A resolver without `domains`.** It gets no links. List `example.com` and `*.example.com`.
- **A resolver's error without `ERROR:` at the start of `detail`.** The user doesn't see it, and the bot downloads the
  page.
- **A command that returns `Err` for "not found" or a missing key.** The user sees only that the plugin couldn't answer.
  Return `Ok` with a text.
- **No check of `status`.** A 404 is an `Ok`. With `save_to`, the error page is in your file.
- **No `timeout` on a request.** There is no default.
- **No `fs:task` for an uploader, extractor or compressor.** The test kit lets it pass, the bot doesn't.
- **A file handle treated as a path**, saved for later, or closed before the bot has taken a reply's file.
- **`raw` with text from a user, a site or the AI.** Use `push`, `bold`, `code` and `link`, which escape it.
- **`reqwest`, `tokio`, threads, `std::fs` or environment variables.** They don't work in a plugin.
- **A key or password in the code, an error or a log.** Make it a setting with `secret = true`.

## When you finish

Say what you built, which checks you ran with their result, which permissions it asks for and why, and what only a test
on a real bot can show. Don't publish a release or a crate unless you were asked to.
