Every field of `plugin.toml`. The bot reads this file before anything else, and shows the owner what it says. An unknown
field, a missing field or a bad value refuses the plugin, with a message that names the field.

```toml
name = "weather"
version = "1.2.0"
kind = "command"
api = "0.3"
description = "The weather in a city"
author = "you"
min_bot = "1.0.0"
platforms = ["linux-x86_64", "linux-arm64"]
requires = ["ffprobe"]
permissions = ["net:api.example.com", "run:ffprobe", "fs:plugin-data"]

[[commands]]
name = "weather"
aliases = ["wtr"]
access = "sudo"
description = "The weather in a city"
usage = "/weather <city>"
pending = "Looking it up..."
attachment = { whole_up_to = 52428800, head = 5242880 }

[config_schema.api_key]
type = "string"
secret = true
description = "Your API key, from example.com/account"

[config_schema.days]
type = "integer"
default = 3
min = 1
max = 14
description = "How many days to show"

[config_schema.units]
default = "metric"
choices = ["metric", "imperial"]
description = "Celsius or Fahrenheit"
```

# The plugin

| Field | | Value |
|---|---|---|
| `name` | required | 2 to 32 of `a-z`, `0-9` and `_`, starting with a letter. It names the plugin's folder and settings, and its release files |
| `version` | required | `major.minor.patch` |
| `kind` | required | `command`, `resolver`, `uploader`, `search`, `extractor`, `compressor` or `downloader` |
| `api` | required | `major.minor` of `rmlx-plugin-api`, as text: `"0.3"`. See [versions](crate::guide::versions) |
| `description` | empty | One line. The owner reads it before approving |
| `author` | empty | Who made it |
| `min_bot` | none | The oldest bot version that can run it |
| `platforms` | `["*"]` | Where it runs, as `<os>-<arch>`. Needed only with programs that aren't everywhere: the plugin itself runs on all |
| `requires` | `[]` | Programs that must be installed, such as `ffprobe`. Without one of them the bot refuses to install the plugin |
| `permissions` | `[]` | What it may reach. See [permissions](crate::guide::permissions) |
| `domains` | `[]` | Only for a resolver: the hosts of the links it takes, written as in `net:`. **Empty means no links** |
| `[[commands]]` | none | Only for a command plugin, which needs at least one |
| `[config_schema.<key>]` | none | One setting each |

- For `<os>-<arch>` the bot knows its own machine by two names, such as `linux-x86_64` and `linux-amd64`, or
  `linux-aarch64` and `linux-arm64`.
- `requires` checks for a program and `run:` allows using it. A plugin that runs one needs both.
- Fields of the first table go above the first `[[commands]]` or `[config_schema...]`: below it, TOML counts them as
  part of that table.

# Each `[[commands]]`

| Field | | Value |
|---|---|---|
| `name` | required | The command without `/`: 1 to 32 of `a-z`, `0-9` and `_` |
| `aliases` | `[]` | More words for it, by the same rule |
| `access` | `"authorized"` | Who may run it: `authorized` for everyone who may use the bot, `sudo` for sudo users and the owner, or `owner` |
| `description` | empty | One line, shown in `/help` and in Telegram's command menu |
| `usage` | empty | Such as `/weather <city>`. `/help` shows what comes after the command. A second word tells it that the command needs input, so it leaves out `pending` when there is none |
| `pending` | none | A text to show until the reply is there. It may have the tags of a reply |
| `attachment` | none | `{ whole_up_to, head }` in bytes, with `head` from 1 to `whole_up_to`: asks for the file the user replied to. See [command](crate::guide::command) |

A word can be used once. The bot refuses a plugin whose command the bot itself or another installed plugin has.

# Each `[config_schema.<key>]`

The owner changes these in `/plugins`, and the plugin reads them with [`config::get`](crate::config::get). A change
counts from the next call on.

| Field | | Value |
|---|---|---|
| `type` | `"string"` | `string`, `integer`, `float`, `boolean` or `list`, a list of texts |
| `default` | none | A value of that type, within the bounds and choices |
| `min`, `max` | none | Bounds for numbers |
| `choices` | `[]` | The only values allowed, for text and numbers |
| `description` | empty | What the owner reads |
| `secret` | `false` | `true` for a key, token, password or cookie: the bot shows it only masked |
