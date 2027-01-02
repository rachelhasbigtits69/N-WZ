A plugin reaches the outside only through the host. In a test you are the host: everything it gets comes from
[`mock.fakes`](crate::Fakes), and everything it does is recorded there. Nothing is ever fetched or run for real.

Answers stay until you remove them, and records grow with each call. Use `clear()` on a record between two calls when you
compare all of it.

# HTTP

```
use rmlx_plugin_template::http::Method;
use rmlx_plugin_template::{Answer, Fakes};

# let mut fakes = Fakes::default();
fakes.answer("https://api.example.com/files?id=1", r#"{"name":"a.zip"}"#);

fakes.answers.push(Answer {
    method: Method::Post,
    url: "https://api.example.com/login".into(),
    status: 401,
    headers: vec![("content-type".into(), "application/json".into())],
    body: br#"{"error":"bad key"}"#.to_vec(),
});
```

- **The method and the whole URL must match**, as text. `?a=1&b=2` isn't `?b=2&a=1`.
- **The first match wins, every time.** To answer the same URL differently, call `fakes.answers.clear()` between two
  calls. Within one call that isn't possible.
- **The host needs a `net:` permission** in the manifest, as in the bot. Otherwise the plugin gets an error with the kind
  `Refused`.
- **A request without an answer** gives the plugin an error with the kind `NotFound`.
- The request's headers, body and timeout aren't recorded or checked.

A redirect is an answer with a 3xx status and a `location` header. The mock follows it, up to 10 times, to the next
recorded answer, and each host on the way needs the permission. After a 307 or 308 the method stays; after another one
it becomes `GET`.

```
use rmlx_plugin_template::http::Method;
use rmlx_plugin_template::{Answer, Fakes};

# let mut fakes = Fakes::default();
fakes.answers.push(Answer {
    method: Method::Get,
    url: "https://example.com/d/1".into(),
    status: 302,
    headers: vec![("location".into(), "/files/a.zip".into())],
    body: Vec::new(),
});
fakes.answer("https://example.com/files/a.zip", "the file");
```

[`requests`](crate::Fakes::requests) then holds each step, in capitals:

```no_run
# let mock: rmlx_plugin_template::Mock = unimplemented!();
let expected = ["METHOD::GET HTTPS://EXAMPLE.COM/D/1", "METHOD::GET HTTPS://EXAMPLE.COM/FILES/A.ZIP"];
assert_eq!(mock.fakes.requests, expected);
```

# Programs

```
use rmlx_plugin_template::{Fakes, ToolRun};

# let mut fakes = Fakes::default();
fakes.tool("ffprobe", r#"{"format":{"duration":"12.5"}}"#);
fakes.tools.insert("7z".into(), ToolRun { code: 2, stderr: b"disk full".to_vec(), ..ToolRun::default() });
```

- **One answer for each program**, whatever its arguments. A program that isn't there is "not installed".
- **The program needs a `run:` permission** in the manifest.
- **It writes no files.** If the plugin reads what the program should have written, write that file in the test.
- [`runs`](crate::Fakes::runs) holds the name and the arguments. A file argument is there as its full path, which starts
  with the task or data folder, so compare it with `mock.fakes.task_folder.join(...)`.

# The AI

Only a command plugin has it, with the `ai` permission.

```
# let mut fakes = rmlx_plugin_template::Fakes::default();
fakes.complete("Translate to German: cat", "Katze");
```

The prompt must match exactly. [`prompts`](crate::Fakes::prompts) shows what the plugin really sent, also when there was
no answer. The JSON schema isn't recorded, and the answer isn't checked against it: give one that fits, and once one
that doesn't.

# Settings

```
use rmlx_plugin_template::Fakes;
use rmlx_plugin_template::manifest::Value;

# let mut fakes = Fakes::default();
fakes.settings.insert("api_key".into(), Value::Text("KEY".into()));
fakes.settings.insert("retries".into(), Value::Integer(3));
fakes.settings.insert("nsfw".into(), Value::Boolean(false));
```

A setting you don't give has the `default` of the manifest's `config_schema`, or is unset. The mock doesn't compare your
value with the schema, so a wrong type here is a mistake in the test. Take `Value` from `manifest`;
`rmlx_plugin_template::config::Value` is the type the plugin sees.

# Choices

When a plugin asks with `task::ask`, the user picks the next number from `choices`, counted from 0.

```
# let mut fakes = rmlx_plugin_template::Fakes::default();
fakes.choices.push_back(0);
fakes.choices.push_back(2);
```

- With no choice left, the plugin gets an error with the kind `Timeout`: that is a user who doesn't answer.
- A number that isn't an option gives an error with the kind `Failed`.
- A `check_*` method runs the plugin once for real and once cancelled. A cancelled question takes no choice, so give the
  choices for one run.

# Files

[`task_folder`](crate::Fakes::task_folder) and [`data_folder`](crate::Fakes::data_folder) are real folders. Write into
them before a call and read from them after it.

```no_run
# let mock: rmlx_plugin_template::Mock = unimplemented!();
let album = mock.fakes.task_folder.join("Album");
std::fs::create_dir(&album).unwrap();
std::fs::write(album.join("a.txt"), "hello").unwrap();
std::fs::write(mock.fakes.data_folder.join("cookies.txt"), "session=1").unwrap();
```

The plugin needs `fs:task` or `fs:plugin-data` to open files in them. The files you name in `upload`, `extract`,
`handles`, `compress` and `invoke` it gets open, without a permission. Make every folder the plugin writes into:
the mock doesn't.

# Stored values

```
# let mut fakes = rmlx_plugin_template::Fakes::default();
fakes.kv.insert("count".into(), "41".into());
```

`kv` keeps what the plugin stored, so a second call sees it. As in the bot, all keys and values together may be 1 MiB.

# A cancelled task

```no_run
# use rmlx_plugin_template::{Mock, types::Source};
use rmlx_plugin_template::types::ErrorKind;

# async fn test(mut mock: Mock, source: Source) {
mock.fakes.cancelled = true;
let error = mock.resolve(&source).await.unwrap().unwrap_err();
assert_eq!(error.kind, ErrorKind::Cancelled);
mock.fakes.cancelled = false;
# }
```

The task is cancelled from the start of the call; you can't cancel it halfway. HTTP requests, program runs and questions
then give the plugin an error with the kind `Cancelled`, and `task::cancelled()` is `true`. Files, `kv`, settings and
the log go on working. The `check_*` methods of the kinds that work on a task do this for you.

# Logs and progress

[`logs`](crate::Fakes::logs) holds each line with its [`Level`](crate::log::Level), and
[`progress`](crate::Fakes::progress) each report. A good test for a plugin with a secret:

```no_run
# let mock: rmlx_plugin_template::Mock = unimplemented!();
assert!(mock.fakes.logs.iter().all(|(_, line)| !line.contains("SECRET")));
```

# A missing permission

Load the plugin with a manifest that lacks it:

```no_run
# use std::path::Path;
use rmlx_plugin_template::Mock;

# fn test(wasm: &Path, manifest: &str) {
let less = manifest.replace(r#", "net:cdn.example.com""#, "");
let mut mock = Mock::load(wasm, &less).unwrap();
# }
```
