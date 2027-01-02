One answer from the bot's AI, with [`ai::complete`](crate::ai::complete). Only a command plugin has it, and it needs the
`ai` permission.

```rust,no_run
use rmlx_plugin_api::ai;
use rmlx_plugin_api::markup::Text;
use rmlx_plugin_api::types::{Error, Reply};
use serde::Deserialize;

#[derive(Deserialize)]
struct Summary {
    title: String,
    points: Vec<String>,
}

const SCHEMA: &str = r#"{
    "type": "object",
    "properties": {"title": {"type": "string"}, "points": {"type": "array", "items": {"type": "string"}}},
    "required": ["title", "points"],
    "additionalProperties": false
}"#;

fn summarise(page: &str) -> Result<Reply, Error> {
    let prompt = format!("Summarise the page below in three points.\n\n{page}");
    let answer = ai::complete(&prompt, Some(SCHEMA))?;
    let summary: Summary = serde_json::from_str(&answer).map_err(|e| Error::failed("plugin_failed", e))?;
    let text = Text::default().bold(&summary.title);
    let text = summary.points.iter().fold(text, |text, point| text.line().push("- ").push(point));
    Ok(Reply { text: text.into(), buttons: Vec::new(), file: None, photo: None })
}
```

The example also needs `serde`, with its `derive` feature, and `serde_json`.

# What to know

- **Each call stands alone.** The model has no tools and knows nothing of an earlier prompt.
- **With a schema the answer is JSON that fits it.** Without one it is plain text.
- **The answer is untrusted.** The page above could tell the model what to say. Add it with
  [`Text::push`](crate::markup::Text::push), never with `raw`, and never run it, fetch an address from it or build a
  command line from it.
- **The user who ran the command pays**, from their own budget at the bot. A press on a button counts as that user's.
- **It fails when the bot has no AI set up.** If the plugin is useful without it, handle the error.
- The bot shows every reply of a plugin with this permission without a link preview, and breaks `@names` and `/commands`
  in it so that they do nothing.

| Limit | |
|---|---|
| Prompt | 32 KiB |
| Schema | 8 KiB |
| Answer | 16 KiB, and 4096 tokens |
| Time | 60 seconds |
