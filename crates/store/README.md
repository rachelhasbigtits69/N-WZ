# rmlx-store

The RMLX Telegram bot's database: SQLite, or MongoDB with the `mongo` feature. Not related to the `rmlx` machine learning crates.

The `Store` trait over SQLite, with MongoDB behind the `mongo` feature. Secrets can be sealed with a master key.

The API is unstable: it changes with the bot, and the `rmlx-*` crates must all have the same version.

Licensed under AGPL-3.0-only.
