Test a plugin without a bot, with the test kit: the crate
[`rmlx-plugin-template`](https://docs.rs/rmlx-plugin-template). It builds the plugin, runs it in the same kind of
sandbox, answers its requests with what you recorded and checks the bot's rules. No request leaves the machine.

Don't confuse it with the
[repository of the same name](https://github.com/SilentDemonSD/rmlx-plugin-template), which is a template for a whole
project and has the test kit set up.

```toml
[dev-dependencies]
rmlx-plugin-template = "0.3.2"
tokio = { version = "1", features = ["rt", "macros"] }
```

`tests/plugin.rs`, for the plugin on the page about [your first plugin](crate::guide::first_plugin):

```rust,ignore
use std::path::Path;

use rmlx_plugin_template::types::Invocation;
use rmlx_plugin_template::{Mock, build};

fn load() -> Mock {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "hello").unwrap();
    Mock::load(&wasm, &std::fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap()
}

#[tokio::test]
async fn it_says_hello() {
    let mut mock = load();
    let call = Invocation { command: "hello".into(), args: "R&D".into(), user: 1, attachment: None };

    let reply = mock.invoke(&call, None).await.unwrap().unwrap();
    assert_eq!(reply.text, "Hello <b>R&amp;D</b>");

    mock.check_command(&call).await.unwrap();
}
```

`cargo test` builds the plugin for `wasm32-wasip2` first, which takes a while once. The kit's own guide has the rest.

# Test at least

- A good answer, an answer that says "not found", and an error from the site.
- A missing setting.
- The check for your kind: `check_command`, `check_resolver`, `check_uploader`, `check_search`, `check_extractor`,
  `check_compressor` or `check_downloader`.

# What the test kit doesn't check

It takes some things that the bot refuses. Look at these yourself:

- `domains`: it calls `accepts` for any link.
- `fs:task` of an uploader, extractor or compressor: it hands the files over without it.
- The [limits](crate::guide::limits) on memory, time and sizes.
- Private addresses.
- Folders on the way to a new file: the bot makes them, the kit doesn't.
- A missing file: the bot's error is `NotFound`, the kit's is `Failed`.

The kit's page `differences` has the whole list.
