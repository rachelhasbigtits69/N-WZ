A command plugin answers `/something` and the buttons under its answer.

| Call | Runs in the plugin |
|---|---|
| [`invoke`](crate::Mock::invoke) | `invoke`, with an optional file |
| [`press`](crate::Mock::press) | `press` |
| [`check_command`](crate::Mock::check_command) | Both, against the bot's rules |

# A complete example

`/joke` asks a site for a joke and offers a button for another one. `Cargo.toml` is the one of
[the first test](crate::guide::first_test) with `name = "joke"`.

`plugin.toml`

```toml
name = "joke"
version = "0.1.0"
kind = "command"
api = "0.3"
description = "Tells a joke"
permissions = ["net:api.example.com"]

[[commands]]
name = "joke"

[config_schema.language]
type = "string"
default = "en"
description = "The language of the jokes"
```

`src/lib.rs`

```rust,no_run
use rmlx_plugin_api::command::{Guest, export_command};
use rmlx_plugin_api::config::{self, Value};
use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::markup::Text;
use rmlx_plugin_api::types::{Action, Button, ButtonPress, Error, Invocation, Reply, Response};

struct Plugin;

fn joke() -> Result<Reply, Error> {
    let Some(Value::Text(language)) = config::get("language") else {
        return Err(Error::failed("plugin_failed", "the setting language isn't text"));
    };
    let answer = Request::get(&format!("https://api.example.com/joke?language={language}")).send()?;
    let text = match answer.status {
        200 => Text::plain(&answer.text()),
        404 => Text::plain("No jokes in this language."),
        status => return Err(Error::failed("plugin_failed", format!("the site answered {status}"))),
    };
    let another = vec![vec![Button::data("Another", "joke:another")]];
    Ok(Reply { text: text.into(), buttons: another, file: None, photo: None })
}

impl Guest for Plugin {
    fn invoke(_: Invocation) -> Result<Reply, Error> {
        joke()
    }

    fn press(_: ButtonPress) -> Result<Response, Error> {
        Ok(Response { toast: None, alert: false, actions: vec![Action::Edit(joke()?)] })
    }
}

export_command!(Plugin);
# fn main() {}
```

`tests/plugin.rs`

```rust,no_run
use std::path::Path;

use rmlx_plugin_template::http::Method;
use rmlx_plugin_template::manifest::Value;
use rmlx_plugin_template::types::{Action, ButtonPress, Invocation};
use rmlx_plugin_template::{Answer, Mock, build};

const ENGLISH: &str = "https://api.example.com/joke?language=en";

fn load() -> Mock {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wasm = build(&dir.join("Cargo.toml"), "joke").unwrap();
    Mock::load(&wasm, &std::fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap()
}

fn call() -> Invocation {
    Invocation { command: "joke".into(), args: String::new(), user: 1, attachment: None }
}

#[tokio::test]
async fn tells_a_joke_and_another() {
    let mut mock = load();
    mock.fakes.answer(ENGLISH, "1 < 2");

    let reply = mock.invoke(&call(), None).await.unwrap().unwrap();
    assert_eq!(reply.text, "1 &lt; 2");
    assert_eq!(reply.buttons[0][0].data, "joke:another");

    let press = ButtonPress { data: "joke:another".into(), user: 1 };
    let response = mock.press(&press).await.unwrap().unwrap();
    assert!(matches!(&response.actions[..], [Action::Edit(edited)] if edited.text == reply.text));

    mock.check_command(&call()).await.unwrap();
}

#[tokio::test]
async fn uses_the_owners_language() {
    let mut mock = load();
    mock.fakes.settings.insert("language".into(), Value::Text("de".into()));
    mock.fakes.answer("https://api.example.com/joke?language=de", "Ein Witz");
    assert_eq!(mock.invoke(&call(), None).await.unwrap().unwrap().text, "Ein Witz");
}

#[tokio::test]
async fn reports_a_site_that_is_down() {
    let mut mock = load();
    let down = Answer { method: Method::Get, url: ENGLISH.into(), status: 503, headers: vec![], body: vec![] };
    mock.fakes.answers.push(down);
    let error = mock.invoke(&call(), None).await.unwrap().unwrap_err();
    assert_eq!(error.detail, "the site answered 503");
}
# fn main() {}
```

# A file the user replied to

Pass any file on your machine as the second argument of `invoke`. The plugin reads it from `invocation.attachment`.

```rust,no_run
# use rmlx_plugin_template::{Mock, types::Invocation};
# async fn test(mut mock: Mock, call: Invocation) {
let sample = mock.fakes.data_folder.join("sample.mkv");
std::fs::write(&sample, [0x1A, 0x45, 0xDF, 0xA3]).unwrap();
let reply = mock.invoke(&call, Some(&sample)).await.unwrap().unwrap();
# }
```

The mock always gives the whole file, and `size` is its real length. In the bot, a file over the manifest's
`whole_up_to` is cut to its first `head` bytes while `size` stays the full size. So read until `fs::read` returns
nothing, and don't count on getting `size` bytes.

# What to test

- An answer with `<`, `>` or `&` in what the site sends. It must come out escaped.
- Empty `args`, if the command needs some.
- Every kind of button. `check_command` presses only the buttons of the first reply; press the others yourself.
- What the user reads when something is wrong. An `Err` tells them only that the plugin couldn't answer, so return a
  reply for what they can fix, as the 404 above does.
