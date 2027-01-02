# rmlx-net

The RMLX Telegram bot's guarded HTTP client: allowed schemes only, private addresses refused. Not related to the `rmlx` machine learning crates.

Every request a user can cause goes through `Client::guarded`: only allowed schemes, and never a loopback, private or
link-local address, checked again after each redirect.

The API is unstable: it changes with the bot, and the `rmlx-*` crates must all have the same version.

Licensed under AGPL-3.0-only.
