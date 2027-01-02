# rmlx-tools

Finding, confining and supervising the external programs the RMLX Telegram bot runs. Not related to the `rmlx` machine learning crates.

Finds tools beside the program, in `[tools]` or on `PATH`, and runs them with a clean environment, timeouts, CPU limits
and, on Linux, Landlock.

The API is unstable: it changes with the bot, and the `rmlx-*` crates must all have the same version.

Licensed under AGPL-3.0-only.
