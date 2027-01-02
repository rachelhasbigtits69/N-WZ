The guide: a page for each topic, with examples to copy. New here? Start with [your first plugin](first_plugin).

**How it works.** RMLX is a Telegram bot that downloads a source into a task folder, processes the files and uploads
them. A plugin adds one thing to it. It is a WebAssembly component, built for `wasm32-wasip2`, that comes with a
`plugin.toml`. The bot calls the functions the plugin exports; the plugin calls the functions the bot offers. It can
reach nothing else: no Telegram, no bot token, no database, no other plugin, no network or files of its own.

| Make | |
|---|---|
| [`first_plugin`] | From an empty folder to a plugin the bot installs |
| [`command`] | A bot command, with replies and buttons |
| [`resolver`] | A site's links turned into downloads |
| [`uploader`] | A host for the task's files |
| [`search`] | A source for `/search` |
| [`extractor`] | An archive format to unpack |
| [`compressor`] | An archive to make |
| [`downloader`] | A source the plugin downloads itself |

| Describe | |
|---|---|
| [`manifest`] | Every field of `plugin.toml` |
| [`permissions`] | What a plugin may reach, and what the owner sees |

| Use | |
|---|---|
| [`http`] | Web requests |
| [`files`] | The task's files and the plugin's own |
| [`programs`] | Programs on the bot's machine |
| [`ai`] | The bot's AI |
| [`settings`] | The owner's settings and saved values |

| Get right | |
|---|---|
| [`errors`] | Errors, and what the user sees of them |
| [`tasks`] | Progress, questions and cancelling |
| [`limits`] | Memory, time and sizes |
| [`testing`] | Tests without a bot |
| [`release`] | Packaging, publishing and the marketplace |
| [`versions`] | Which plugin runs in which bot |

**Which kind do I need?** A link that already points at a file needs no plugin: the bot downloads it. A site whose page
leads to a file needs a [`resolver`]. A lookup or a tool is a [`command`].
