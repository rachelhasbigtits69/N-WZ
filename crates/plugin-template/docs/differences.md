The mock runs the real plugin file in the same kind of sandbox, with the same functions and the permissions of the
manifest. What it doesn't copy is here, so that a green test doesn't surprise you in the bot.

# Limits

The mock has none of these. A plugin that loops for ever hangs the test.

| In the bot | Limit |
|---|---|
| Work without waiting for the host, in one call | 10 seconds |
| One call of a command or search plugin | 120 seconds |
| `accepts`, `handles`, `kinds`, `formats` | 5 seconds |
| Memory | 256 MiB |
| A response body, or what a program prints | 16 MiB. Save larger bodies to a file |
| One AI answer | 60 seconds |
| Calls of one plugin at the same time | 4 |
| Log | 4096 bytes a line, 20 lines in 10 seconds |

Two limits are the same: 1 MiB for each `fs::read`, and 1 MiB for everything in `kv`.

# HTTP

| | In the bot | In the mock |
|---|---|---|
| Private addresses | Always refused, even with `net:*` | Answered if you recorded them |
| Headers and URL | A header or URL that isn't valid is an error | Not checked |
| Response headers | Lowercase names | As you wrote them |
| Timeout | An error with the kind `Timeout` | Ignored |
| More than 10 redirects | An error | The 11th redirect is the answer |
| `elapsed_ms` | The real time | 0 |
| A file as the body | Sent from the handle's position; must be open for reading | Only checked to be open |
| What the plugin sent | Reaches the site | Only the method and the URL are recorded |

# Files

| | In the bot | In the mock |
|---|---|---|
| Files handed to `upload`, `extract` and `compress` | Need `fs:task` | Need nothing |
| The file in `handles` | Name and size only; its handle can't be used | Open for reading |
| Opening a file for writing | Makes missing folders | Fails when the folder is missing |
| Reading a file open for writing, or the reverse | Refused | Whatever the system does |
| Links in the folders | Never followed | Followed |
| `.` in a path | Refused | Allowed |
| Removing the folder itself, with `""` | Refused | Deletes it |
| File names that aren't safe on every system | Refused when writing | Whatever your system does |
| Order in `fs::list` | By name | Whatever your system gives |
| A missing file | An error with the kind `NotFound` | The kind `Failed` |

# Programs

| | In the bot | In the mock |
|---|---|---|
| The program | Runs, in the task or data folder | A recording, whatever the arguments |
| Arguments with a path outside the plugin's folders | Refused | Accepted |
| Progress | Read from the output as `ProgressSpec` says | Not reported |
| Timeout | An error with the kind `Timeout` | Ignored |

# What is called, and with what

| | In the bot | In the mock |
|---|---|---|
| `domains` of a resolver | Other links never reach `accepts` | `accepts` is always asked |
| `Invocation::command` | Always the command's `name`, also for an alias | What you pass |
| Attachments | Cut to `head` bytes over `whole_up_to` | Always whole |
| Button data | The bot puts the plugin's name back before `press` | Passed as you give it |
| `Reply::file` | Must be in the plugin's data folder, at most 50 MiB | Not checked |
| Files a plugin returns | Opened again by path; the size is read from disk | Passed on as they are |
| Hits over the limit | Cut | All returned |
| `ExtractJob::limit`, `CompressJob::volume_size` | May be set | Always `None` |
| A cancelled task | Ends the call. A resolver has 15 seconds to clean up | The call goes on; the host functions return `Cancelled` |

# Settings, AI and log

| | In the bot | In the mock |
|---|---|---|
| A setting that isn't in `config_schema` | Always unset | The value you gave |
| `min`, `max`, `choices` and the type | Checked when the owner sets it | Not checked |
| The AI's schema | Used | Ignored |
| What the plugin prints | Goes to the bot's log | Is lost |

# The manifest

`min_bot`, `platforms` and `requires` are read but not applied. A permission in the manifest counts as approved; in the
bot, the owner approves it first.

The refusals read differently, so look at the error's `kind`, never at its text:

| Refused | In the bot | In the mock |
|---|---|---|
| A host | `<host> is not a host the plugin declared` | `<url> is not a declared host` |
| A program | `run:<tool> is not granted` | `run:<tool> is not in the manifest` |
| A folder | `fs:task is not granted` | `fs:task is not in the manifest` |
| The AI | ``the owner did not grant `ai` `` | `ai is not in the manifest` |
