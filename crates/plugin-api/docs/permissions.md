A plugin starts with nothing. It lists what it wants to reach in `permissions` in `plugin.toml`; the owner reads the
list and approves it as a whole. A call without its permission fails with
[`ErrorKind::Refused`](crate::types::ErrorKind::Refused), and the log says which rule it broke.

| Permission | Allows | The owner reads |
|---|---|---|
| `net:example.com` | [`http`](crate::http) to that host | reach example.com |
| `net:*.example.com` | [`http`](crate::http) to its subdomains, not to `example.com` itself | reach any site under example.com |
| `net:*` | [`http`](crate::http) to any public host | reach any public site |
| `run:<tool>` | [`run`](crate::run) of that program | run the tool, which can reach any address |
| `fs:task` | [`fs`](crate::fs) in the task's folder. Useless for a command or search, which has no task | read and write the task's files |
| `fs:plugin-data` | [`fs`](crate::fs) in the plugin's own folder | keep files in its own data folder |
| `ai` | [`ai`](crate::ai). Only a command plugin has it | use the AI provider |

[`kv`](crate::kv), [`config`](crate::config), [`log`](crate::log) and [`task`](crate::task) need none.

# Rules

- **A host is lowercase, with no scheme, port or path.** `net:https://example.com` and `net:Example.com` are errors in
  `plugin.toml`. The permission covers every port.
- **`net:*` never covers private addresses.** Loopback, link-local and private ranges are refused after the name is
  looked up and at every redirect, so the bot's own services are out of reach.
- **A redirect needs a permission for its target too.**
- **A tool's name** is made of letters, digits, `-`, `_` and `.`: no path.
- **An uploader, extractor or compressor needs `fs:task`**, or the bot can't give it the files.

# Ask for as little as you can

- List hosts, not `net:*`, unless the user gives the address.
- Don't ask for what a later version may need.
- An update that asks for more stays off until the owner approves the new list. Dropping a permission needs nobody.
- `run:` is the heaviest. On Linux a program is confined to the plugin's folders and the files it was given; on other
  systems it can read and change the bot's files.
