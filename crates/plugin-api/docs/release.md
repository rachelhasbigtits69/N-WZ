A plugin is two files: its `.wasm` and its `plugin.toml`. There is nothing to compile for each system.

# Before you release

- `version` in `plugin.toml` is what the bot shows. Raise it, and keep the one in `Cargo.toml` the same.
- `permissions` has nothing that the plugin doesn't use.
- The README says what the plugin does and what the owner has to set up.

# To GitHub

The bot installs from the releases of a repository. A release needs three files, named after the plugin:

```sh
name=hello
cargo build --release --target wasm32-wasip2
mkdir -p dist
cp target/wasm32-wasip2/release/$name.wasm dist/
cp plugin.toml dist/$name.plugin.toml
cd dist
sha256sum $name.wasm $name.plugin.toml > SHA256SUMS
gh release create v0.1.0 $name.wasm $name.plugin.toml SHA256SUMS
```

- **The owner then installs `owner/repo`**: `/plugins`, **Install**, **From GitHub**. `owner/repo@v0.1.0` stays at one
  release.
- **Without a tag the bot takes the newest release that has the plugin**, among the last 50. It leaves out drafts and
  pre-releases.
- **The bot checks both files against `SHA256SUMS`** and refuses the plugin if a sum is missing or wrong. That finds a
  damaged download. It isn't a signature, and the bot has none for plugins: whoever can change the release can change
  the sums. The sandbox and the permissions are what protects the owner.
- **`name` in `plugin.toml` must be the name of the files.**
- **A repository with several plugins** tags each release `<plugin>-v<version>`, by custom. The bot goes by the files.
- For a private repository the owner sets `PLUGIN_GITHUB_TOKEN`.

The [project template](https://github.com/SilentDemonSD/rmlx-plugin-template) has a workflow that does all this for
every `v<version>` tag.

# As an archive

An upload or a link must be a `.zip`, `.tar` or `.tar.gz` that holds `plugin.toml` and, beside it, `plugin.wasm` or
`<name>.wasm`. They may be up to three folders deep.

| Limit | |
|---|---|
| Archive, or each file of a release | 16 MiB |
| Unpacked | 48 MiB |
| Entries | 512 |

A link inside the archive, a path with `..` or an absolute path refuses it.

# In the marketplace

`/plugins` lists the plugins of an index, a JSON file on the web. The bot always reads the
[official one](https://github.com/SilentDemonSD/rmlx-plugins); its owner adds others with `PLUGIN_INDEXES`. To list a
plugin in the official index, send a pull request to that repository.

```json
{
  "plugins": [
    {
      "id": "hello",
      "name": "Hello",
      "version": "0.1.0",
      "author": "you",
      "description": "Says hello",
      "tags": ["command"],
      "repo": "you/hello"
    }
  ]
}
```

- `id` is the `name` in `plugin.toml`.
- Instead of `repo`, an entry can have `url`, the address of an **archive** as above, and `sha256`, the sum of that
  archive. An address of a bare `.wasm` doesn't work.
- If two indexes list one `id`, the first counts.

# What the owner goes through

1. **Install.** The bot fetches the files, reads `plugin.toml`, checks `api`, `min_bot`, `platforms`, `requires` and
   the names of the commands, and compiles the plugin once.
2. **Approve.** The owner reads the permissions and approves them all.
3. **`/restart`.** Approving, enabling and disabling count from the next start.

An update keeps settings, [saved values](crate::kv) and the plugin's data folder. If it asks for
something new, the plugin stays off until the owner approves. Uninstalling removes everything.
