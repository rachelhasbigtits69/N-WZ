What the bot allows a plugin. The numbers are the same for every plugin and no setting changes them.

# A call

| | |
|---|---|
| Computing time | 10 seconds for each call. Waiting for a request, a program or a file doesn't count |
| Time for a command or search | 120 seconds, waiting included |
| Time for `accepts`, `handles`, `kinds` and `formats` | 5 seconds |
| Time for a resolver's `release` | 30 seconds |
| Time for work on a task | As long as the task lives |
| Cleaning up after a cancel | 15 seconds for a resolver, none for the others |
| Memory | 256 MiB |
| Calls at once | 4 for each plugin, and 2 more for those that aren't work on a task. The next ones wait |

Passing a limit ends the call as an error. See [errors](crate::guide::errors).

# Data

| | |
|---|---|
| An answer in memory | 16 MiB. [`save_to`](crate::http::Request::save_to) has no limit |
| One [`fs::read`](crate::fs::read) | 1 MiB |
| Output of a program | 16 MiB, and the last 64 KiB of its errors |
| Time for a program | 48 hours, or less if you say so |
| All saved values, with their keys | 1 MiB |
| Log | 20 lines in 10 seconds, 4096 bytes each |
| AI | Prompt 32 KiB, schema 8 KiB, answer 16 KiB, 60 seconds |

# Replies

| | |
|---|---|
| File | 50 MiB |
| Data of a button | 64 bytes, with the plugin's name |
| Life of a button | 1 hour |
| Answer to [`task::ask`](crate::task::ask) | 2 minutes |

# Living with them

- Stream large files with [`file`](crate::http::Request::file) and [`save_to`](crate::http::Request::save_to), or in
  pieces of 1 MiB. Never read one into memory.
- Leave heavy work, such as unpacking gigabytes, to a program: its computing time isn't the plugin's.
- A search or command that asks several sites should give each a timeout that adds up to less than 120 seconds.
