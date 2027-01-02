# 0002: the guarded HTTP client lives in its own crate, `net`

**Status:** accepted, 2026-12-05 (Phase 1 plan).

## Context

Architecture §16 says every request made for a user is "built by one constructor in `types`". That client needs
`reqwest`, `rustls`, `hickory`-style resolution and a tokio runtime, which would make `types` (and everything that
depends on it) carry the whole network stack, against ADR 0001's "no I/O in `types`". Providers are only allowed to
depend on `types` and `tools`, yet the http provider, the resolvers, RSS, thumbnails and the
plugin host all need this client.

## Decision

- A new crate, `crates/net` (`rmlx-net`), holds the one guarded HTTP client: the scheme allowlist, the
  private-address refusal checked after DNS resolution, connecting to the checked address, and the re-check on every
  redirect (§16, §10.3).
- `net` depends on `types` only. Providers may depend on `types`, `tools` and `net`; nothing else.
- No other crate builds an HTTP client. A fixed, trusted endpoint (a local daemon's RPC port) gets its client from
  `net` too, through a separate constructor that allows exactly that one address and nothing else.

## Consequences

- `types` stays free of the network stack.
- The provider dependency rule gains `net`. The check that enforces it is a test in
  `rmlx-testkit` that reads `cargo metadata`, added in Phase 1 (task A0), so it runs on every OS with the other tests.
- `net` is the place for the negative tests in §21.12 that involve the network (DNS rebinding, redirects to private
  addresses).
