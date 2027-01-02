Each kind of plugin has a check. It runs the plugin and returns the first broken rule as text that starts with the
rule's name:

```text
buttons_carry_its_name: "other:again" must be `echo:<action>[:<args>]` within 64 bytes
```

So `mock.check_command(&call).await.unwrap()` fails the test with the reason. A check uses your
[fakes](crate::guide::fakes): record everything the plugin asks for, for every call the check makes.

| Check | What it does | Rules, in order |
|---|---|---|
| [`check_command`](crate::Mock::check_command) | `invoke`, then `press` for each button that isn't a link | `runs`, `buttons_carry_its_name`, `press` |
| [`check_resolver`](crate::Mock::check_resolver) | `accepts`, `resolve`, `resolve` cancelled | `accepts_its_source`, then the task rules |
| [`check_downloader`](crate::Mock::check_downloader) | `accepts`, `download`, `download` cancelled | `accepts_its_source`, then the task rules |
| [`check_uploader`](crate::Mock::check_uploader) | `upload`, `upload` cancelled | The task rules |
| [`check_extractor`](crate::Mock::check_extractor) | `handles`, `extract`, `extract` cancelled | `handles_its_archive`, then the task rules |
| [`check_compressor`](crate::Mock::check_compressor) | `formats`, `compress`, `compress` cancelled | `lists_its_format`, then the task rules |
| [`check_search`](crate::Mock::check_search) | `kinds`, `search` | `lists_its_kind`, `runs`, `at_most_the_hits_asked` |

The task rules are `runs`, `progress_never_goes_backwards` and `stops_on_cancel`, in this order.

A check says that the plugin follows the bot's rules, not that its answer is right. Test the answer yourself.

# `runs`

The call must end in success.

| Message | Meaning |
|---|---|
| `runs: the plugin failed: <key> (<detail>)` | The plugin returned an `Error`. `detail` says why, often `no answer recorded for ...` |
| `runs: the call trapped: ...` | The plugin crashed, or the call couldn't be made, such as for a file that isn't there |

**Fix:** record the missing answer, or make the same call outside the check and look at the error.
[Troubleshooting](crate::guide::troubleshooting) lists the messages.

# `press`

Every button of the reply that isn't a link is pressed, by the user who sent the command, and each press must end in
success. The messages are those of `runs`, with `press:` in front.

**Breaks it:** a `press` that doesn't know the action of a button the plugin itself made, or one that asks for something
you didn't record.

**Fix:** handle every action in `press`, and record the answers the presses need.

# `buttons_carry_its_name`

The data of a button that isn't a link must be `<plugin>:<action>` or `<plugin>:<action>:<args>`:

- `<plugin>` is `name` in `plugin.toml`, not the command;
- `<action>` is one or more of `a-z`, `0-9` and `_`;
- the whole is at most 64 bytes. Letters outside ASCII take more than one byte.

It checks the buttons of the reply and of the `Edit` and `Send` answers to the presses.

**Why:** the bot finds the plugin by this name when a user presses the button, and Telegram allows 64 bytes.

**Breaks it:** `again`, `other:again`, `joke:Again`, `joke:`, or a long search text in `<args>`.

**Fix:** put the name in front. For anything longer, store the state in `kv` and put its key in the button.

# `accepts_its_source`

`accepts` must return a priority for the source you gave the check.

| Message | Meaning |
|---|---|
| `accepts_its_source: it refuses the source its check runs on` | `accepts` returned `None` |
| `accepts_its_source: ...` with another text | `accepts` crashed, or the plugin isn't of this kind |

**Fix:** give the check a link the plugin is made for, or correct `accepts`. Try the forms users send: with `www.`, a
query, a last `/`.

# `handles_its_archive`

The same for an extractor: `handles` must return a priority for the archive. The message for `None` is
`handles_its_archive: it refuses the archive its check runs on`. With another text, `handles` crashed or the file isn't in
the task folder.

# `lists_its_kind`

`kinds` must hold the kind of the query: `lists_its_kind: it doesn't list SearchKind::Nzb, the kind its check runs on`.

**Fix:** use a kind the plugin has, or add it to `kinds`.

# `lists_its_format`

`formats` must hold the format you gave: `lists_its_format: it doesn't list ArchiveFormat::Tar, the format its check runs
on`.

**Fix:** use a format the plugin has, or add it to `formats`.

# `at_most_the_hits_asked`

`search` must return at most `query.limit` hits: `at_most_the_hits_asked: asked for 2, got 3`.

**Fix:** end with `.take(query.limit as usize)`. Give the check a limit below the number of recorded results, or it can't
notice.

# `progress_never_goes_backwards`

The first number of `task::progress(done, total)` may stay or grow, never fall:
`progress_never_goes_backwards: from 10 to 5`. It looks at the run that isn't cancelled.

**Breaks it:** reporting the bytes of the current file instead of the whole task, or starting again at 0 after a retry.

**Fix:** add up over all files, as the [uploader](crate::guide::uploader) does. After a retry, report nothing until you are past
the old number.

# `stops_on_cancel`

The check runs the plugin again with a cancelled task. It must end in an `Error` with the kind `Cancelled`.

| Message | Meaning |
|---|---|
| `stops_on_cancel: a cancelled task ended in success` | The plugin never noticed |
| `stops_on_cancel: a cancelled task ended in <key>, not cancelled` | It stopped with an error of another kind |
| `stops_on_cancel: the call trapped: ...` | It crashed |

HTTP requests, program runs and questions already return the right error in a cancelled task.

**Breaks it:** ignoring that error, turning it into `Error::failed(...)`, or work that makes no such call, such as a loop
over files.

**Fix:** pass the error on with `?`. To change its text, keep its kind:
`.map_err(|e| Error { detail: format!("ERROR: {}", e.detail), ..e })`. In a loop of your own, look at the task:

```no_run
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{Error, ErrorKind};

fn check_cancelled() -> Result<(), Error> {
    if task::cancelled() {
        return Err(Error { kind: ErrorKind::Cancelled, ..Error::failed("cancelled", "the task was cancelled") });
    }
    Ok(())
}
# fn main() {}
```

# What a check leaves behind

- [`progress`](crate::Fakes::progress) is cleared when the task rules start. All other records keep growing.
- [`cancelled`](crate::Fakes::cancelled) is `false` after the cancelled run.
- What the plugin wrote to `kv` and the two folders stays.

So look at the records of your own call first, and run the check at the end of the test.
