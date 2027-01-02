A command plugin adds commands to the bot. A user sends `/word something`; the plugin answers with text, buttons, a
picture or a file. It implements [`command::Guest`](crate::command::Guest) and exports it with `export_command!`.

# A whole plugin

`/define <word>` looks a word up and offers a button to look again.

`plugin.toml`

```toml
name = "define"
version = "0.1.0"
kind = "command"
api = "0.3"
description = "Looks a word up"
permissions = ["net:api.example.com"]

[[commands]]
name = "define"
aliases = ["def"]
description = "What a word means"
usage = "/define <word>"
pending = "Looking it up..."
```

`src/lib.rs`

```rust,no_run
use std::time::Duration;

use rmlx_plugin_api::command::{Guest, export_command};
use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::markup::Text;
use rmlx_plugin_api::types::{Action, Button, ButtonPress, Error, Invocation, Reply, Response};

const AGAIN: &str = "define:again:";

struct Plugin;

fn message(text: Text) -> Reply {
    Reply { text: text.into(), buttons: Vec::new(), file: None, photo: None }
}

fn define(word: &str) -> Result<Reply, Error> {
    if word.is_empty() || word.len() > 40 || !word.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Ok(message(Text::plain("Send one word after the command: ").code("/define tree")));
    }
    let url = format!("https://api.example.com/define/{word}");
    let answer = Request::get(&url).timeout(Duration::from_secs(20)).send()?;
    match answer.status {
        200 => {}
        404 => return Ok(message(Text::plain("No such word: ").bold(word))),
        status => return Err(Error::failed("plugin_failed", format!("the site answered {status}"))),
    }
    let text = Text::default().bold(word).line().push(answer.text().trim());
    let again = Button::data("Again", &format!("{AGAIN}{word}"));
    Ok(Reply { buttons: vec![vec![again]], ..message(text) })
}

impl Guest for Plugin {
    fn invoke(invocation: Invocation) -> Result<Reply, Error> {
        define(invocation.args.trim())
    }

    fn press(press: ButtonPress) -> Result<Response, Error> {
        let word = press.data.strip_prefix(AGAIN).unwrap_or_default();
        Ok(Response { toast: None, alert: false, actions: vec![Action::Edit(define(word)?)] })
    }
}

export_command!(Plugin);
```

# What the bot does

- **It checks who may run the command** by its `access`, before the plugin hears of it.
- **It calls `invoke` for the name and for every alias.** [`Invocation::command`](crate::types::Invocation::command) is
  always the `name`, so it tells the commands of one plugin apart.
- **It calls `invoke` without arguments too.** `args` is then empty: answer with how to use the command. If `usage` has
  a second word, the bot leaves out the `pending` text in that case.
- **It shows `pending` first**, if there is one, and then changes that message into the reply. For a reply with a
  picture or file it deletes the message and sends a new one.
- **It gives each call 120 seconds.**

# Text

Build it with [`markup::Text`](crate::markup::Text), which escapes what it adds. The bot knows the tags `b`, `i`, `u`,
`s`, `code`, `pre`, `a`, `blockquote` and `tg-spoiler`, and shows any other as text.

# Buttons

`buttons` is a list of rows. [`Button::url`](crate::types::Button::url) opens a link: `http`, `https` or `tg`. The bot
leaves out a button with another link. [`Button::data`](crate::types::Button::data) comes back to `press`:

- Its data is `<plugin>:<action>` or `<plugin>:<action>:<args>`, starting with the **plugin's** name. `<action>` is made
  of `a-z`, `0-9` and `_`.
- It may take 64 bytes. If the command's name is longer than the plugin's, the limit counts the command's name.
- One button that breaks this rule makes the bot refuse the whole reply.
- Only the user who ran the command can press it, for one hour.
- For anything longer, save the state with [`kv`](crate::kv) and put its key in the button.

`press` answers with [`Action`](crate::types::Action)s: change the message, send another one or delete it.
[`toast`](crate::types::Response::toast) is a short notice, and `alert` makes a window of it.

# Pictures and files

- [`photo`](crate::types::Reply::photo) is the address of a picture. Telegram fetches it.
- [`file`](crate::types::Reply::file) is a handle to a file in the plugin's data folder, at most 50 MiB. It needs
  `fs:plugin-data`. **Don't close the handle**: the bot takes the file after `invoke` returns. With a file, `photo`
  isn't used.

# The file a user replied to

Ask for it under `[[commands]]`:

```toml
attachment = { whole_up_to = 52428800, head = 5242880 }
```

A file of up to `whole_up_to` bytes comes whole. Of a larger one only the first `head` bytes come.
[`Attachment::size`](crate::types::Attachment::size) is always the full size. Read the handle with
[`fs::read`](crate::fs::read); that needs no permission.

# Errors

An `Err` shows the user only "The define plugin couldn't answer." Its `detail` goes to the bot's log. When the user can
do something about it, such as send a word or ask the owner for a key, return `Ok` with a reply that says so.
