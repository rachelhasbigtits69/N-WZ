Three versions matter, and each says something else.

| | Where | |
|---|---|---|
| The interface | `api` in `plugin.toml`, such as `"0.3"` | Which functions the bot and the plugin share. It is the `major.minor` of `rmlx-plugin-api` |
| The plugin | `version` in `plugin.toml` | Yours to choose |
| The bot | `min_bot` in `plugin.toml` | The oldest bot that has what the plugin counts on. Leave it out if you know of nothing |

# Which plugin runs in which bot

- **While the interface is `0.x`, every minor version stands alone.** A bot with interface 0.3 runs plugins with
  `api = "0.3"` and refuses 0.2 and 0.4.
- **From 1.0 on**, a bot runs plugins of its own major version up to its own minor, and all of the major version before.

`api` must match the `rmlx-plugin-api` that the plugin was built with: `api = "0.3"` goes with
`rmlx-plugin-api = "0.3"`. The test kit has the same version.

# Moving to a new interface

1. Set the new version of `rmlx-plugin-api` and `rmlx-plugin-template` in `Cargo.toml`, and the new `api` in
   `plugin.toml`.
2. Build and run the tests. A changed function or record shows as a compile error.
3. Raise the plugin's `version` and release it.

An older release stays there for older bots: the owner installs it as `owner/repo@<tag>`.

# Patch versions

0.3.1 and 0.3.2 have the same interface, and the WIT package inside 0.3.2 is still `rmlx:plugin@0.3.1`. A plugin built
with either runs in the same bots.

# Without Rust

The interface is WebAssembly's, not Rust's: the files are in this package's `wit` folder. A plugin in another language
can be made from them with a component toolchain for that language. Nobody has tried that with RMLX yet, and this crate
and the test kit help only with Rust.
