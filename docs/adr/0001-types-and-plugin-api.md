# 0001: `types` may use tokio's sync types; `plugin-api` doesn't depend on `types`

**Status:** accepted, 2026-12-05 (Phase 1 plan).

## Context

Architecture §7 described `types` as "plain data … No tokio. Shared with plugin-api". §9 gives every provider a
`TaskCtx` carrying a `tokio_util::sync::CancellationToken`, and the provider traits live in `types`. Checked with
`cargo tree`: `tokio-util` 0.7 with no default features still depends on `tokio` (no runtime, no I/O), so the two
statements can't both hold.

The "shared with plugin-api" half was the reason for "no tokio": plugin guests compile to WASM. But plugin authors
don't need the Rust types. Their contract is the WIT in `plugin-api`, from which guest bindings are generated, and
the plugin host maps WIT values to and from `types` (§9: "the plugin host wraps a WASM plugin so that it implements
the same Rust trait").

## Decision

- `plugin-api` does not depend on `types`. The WIT files are the plugin contract; `plugin-host` converts between WIT
  values and `types`.
- `types` may depend on `tokio-util` and `tokio` **without the runtime or I/O features** (in practice `sync` only),
  so `TaskCtx` carries a real `CancellationToken` and providers can `select!` on it.
- `types` still holds no runtime, no I/O, no network and no database code.

## Consequences

- Providers use the standard cancellation token with no wrapper.
- A WIT change and a `types` change are two edits, kept in step by the plugin contract tests (run
  through the mock host).
- `plugin-api` stays small and free of the bot's dependencies, which suits its semver policy (§10.5).
