# rmlx-engine

The core of the RMLX Telegram bot: queue, task pipeline, providers, access, settings and i18n. Not related to the `rmlx` machine learning crates.

`Core` is the one door a frontend goes through: it checks the caller's role, runs the queue and the task pipeline, and
sends events. Downloaders and uploaders are the provider traits of
[`rmlx-types`](https://crates.io/crates/rmlx-types), registered in a `Registry`.

The API is unstable: it changes with the bot, and the `rmlx-*` crates must all have the same version.

Licensed under AGPL-3.0-only.
