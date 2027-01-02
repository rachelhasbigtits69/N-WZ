How to test an RMLX plugin with this crate, one topic a page.

| Page | What it answers |
|---|---|
| [First test](first_test) | From an empty folder to a passing test |
| [Fakes](fakes) | Faking HTTP, programs, the AI, settings, choices, files and a cancelled task |
| [Command](command) | A complete command plugin with its test |
| [Resolver](resolver) | A complete resolver plugin with its test |
| [Downloader](downloader) | A complete downloader plugin with its test |
| [Uploader](uploader) | A complete uploader plugin with its test |
| [Search](search) | A complete search plugin with its test |
| [Extractor](extractor) | A complete extractor plugin with its test |
| [Compressor](compressor) | A complete compressor plugin with its test |
| [Checks](checks) | Every rule of the `check_*` methods: what breaks it, how to fix it |
| [Differences](differences) | What the real bot does and the mock doesn't |
| [Troubleshooting](troubleshooting) | The messages you can get and what they mean |

# Which kind is it?

The kind is in `plugin.toml`. It decides which calls work.

| Kind | Calls | Check |
|---|---|---|
| `command` | [`invoke`](crate::Mock::invoke), [`press`](crate::Mock::press) | [`check_command`](crate::Mock::check_command) |
| `resolver` | [`accepts`](crate::Mock::accepts), [`resolve`](crate::Mock::resolve), [`release`](crate::Mock::release) | [`check_resolver`](crate::Mock::check_resolver) |
| `downloader` | [`accepts`](crate::Mock::accepts), [`download`](crate::Mock::download) | [`check_downloader`](crate::Mock::check_downloader) |
| `uploader` | [`upload`](crate::Mock::upload) | [`check_uploader`](crate::Mock::check_uploader) |
| `search` | [`kinds`](crate::Mock::kinds), [`search`](crate::Mock::search) | [`check_search`](crate::Mock::check_search) |
| `extractor` | [`handles`](crate::Mock::handles), [`extract`](crate::Mock::extract) | [`check_extractor`](crate::Mock::check_extractor) |
| `compressor` | [`formats`](crate::Mock::formats), [`compress`](crate::Mock::compress) | [`check_compressor`](crate::Mock::check_compressor) |

# The shape of every test

1. [`build`](crate::build) the plugin and [`load`](crate::Mock::load) it.
2. Say in [`mock.fakes`](crate::Fakes) what the outside answers.
3. Call the plugin and look at the result.
4. Look in `mock.fakes` at what it asked for.
5. Run the check for its kind.

How to write the plugin itself is in the docs of [`rmlx-plugin-api`](https://docs.rs/rmlx-plugin-api).
