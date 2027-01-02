# RMLX: architecture

A Rust rewrite of [WZML-X](https://github.com/SilentDemonSD/WZML-X) (branch `wzv3`, v3.1.11, about 47,000 lines of Python).
The project is named RMLX; its crates, binary and environment variables use `rmlx` / `RMLX_`. The project starts from scratch in this repository: there is no
earlier code to keep or clean up.

§19 records the review of every decision in this document, §20 is the AI design, and §21 is the security model.

---

## 1. Why

WZML-X works, but every part of it knows about every other part, which causes three problems:

- **New features don't fit.** A web dashboard can't start a task, because a task *is* a Telegram message: the whole
  pipeline takes a Pyrogram `Message`, and RSS fakes one.
- **Contributors can't help.** To add a torrent client you have to edit `mirror_leech.py`, `common.py`, `task_manager.py`,
  `status_utils.py`, `file_selector.py` and the listener, and understand the global dicts that tie them together.
- **It runs in one place only.** It is Linux-only Docker (`taskset`, `cpulimit`, coreutils, libmagic,
  `/usr/src/app` paths), and its Python process and always-on daemons are heavy for small servers.

RMLX keeps every WZML-X feature and is built so that each part can be understood, replaced, removed or added on its own.

## 2. Goals

1. **Feature parity with WZML-X in the first release, and no new user-facing features.** The additions are seams for later work (AI, remote workers; §8.11), marked `TODO` in the code,
   and these accepted exceptions, each needed by the security model or the core API:
   - `/weblogin`, server-side web sessions and the "my sessions" list (§21.9)
   - `/api/v1` with per-user API tokens (§11.2), which the web pages themselves use
   - `/audit` and the audit log (§21.11)
   - `MASTER_KEY` encryption of stored secrets (§21.10)
   - `USER_SESSION_CHATS` and the upload-only rule for the owner's storage (§21.4)
   - the built-in torrent and http engines as the default for new installs (§9); `aria2` gives WZML-X's behaviour
   - `DAEMON_IDLE_STOP` (§8.9)
2. **Telegram is optional in the design.** The core has no Telegram code in it. Telegram and the web are both
   frontends over the same core. Release 1 still requires `BOT_TOKEN`, as WZML-X does (§8.6); running with the web
   alone comes after parity (§13).
3. **Plugins.** Plugins are separate code in any repository. You install one into a running bot by pointing at its repo,
   turn it on, and `/restart`. Uninstalling removes all of it, and pointing at the repo again reinstalls it. Anyone can
   publish plugins.
4. **Swappable providers.** Each capability (torrent, archive, upload, …) has one interface and several providers. A
   provider is used when the machine has what it needs.
5. **Fast and light.** File data never takes a needless trip. Nothing runs while idle. Small servers work.
6. **Runs on Linux (Docker), Windows and macOS** with the same code.
7. **Parallel development.** A contributor works in one crate and against one interface.
8. **Drop-in for WZML-X.** Same `BOT_TOKEN`, `OWNER_ID` and `DATABASE_URL`; users, settings and links carry over (§15).

## 3. Non-goals and anti-goals

- **Non-goals for the first release:**
  - features WZML-X doesn't have (uTorrent, WinRAR, Torlock-as-a-client, a full web dashboard beyond WZML-X's web pages; see §13)
  - MSI/DMG installers
  - pulling tool packs at runtime
- **Not ported** (they can't exist in Rust):
  - `/exec`, `/aexec`, `/clearlocals`: Python REPL commands.
  - `cron_boot.py`: a keep-alive pinger for free hosts. RMLX targets VPS and desktops.
  - `error_handler.py` (circuit breaker): no other WZML-X file imports it. It is dead code.
- **Anti-goals.** Any of these makes RMLX a failure even if every feature works:
  - plugins that can read the bot token or the database
  - file data copied through plugins
  - a crash in one plugin or provider that stops the bot (one accepted exception: the MEGA SDK, §9.1)
  - idle CPU use
  - memory that grows with file size
  - a frontend that can do something the core API can't

## 4. Constraints

- **Licensing is settled before the first outside contribution or the first public push, whichever comes first**
  (§19.2). Contributor terms can't be applied to code already merged, and porting WZML-X (AGPL-3.0) decides most of
  the answer. Nothing in the build checks the license until then.
- **Rust version:** the latest stable, pinned in `rust-toolchain.toml`. wasmtime needs a compiler released within the
  last few months (49.x needs 1.96), so an older minimum can't be promised.
- **Telegram:** Vaegram (`vaegram` crate, owned by the project) for everything Telegram.
  - Vaegram 0.3 already has parallel transfers (`download_connections`, `upload_connections`), uploads from any reader
    (`upload_stream`), and range streaming (`stream_media`).
- **Platforms:**
  - Every platform runs the release binary directly; on Linux, Docker is an option, for several bots on one host.
  - Tool paths go in config, and there is no installer.
- **Docker images:**
  - The recipes for the tool images stay private. The images are pullable, so the binaries inside them are not secret.
  - aria2, qBittorrent and GPL ffmpeg builds are GPL. Distributing them carries source-offer obligations, and the GPL
    counts build scripts as part of the source. **Private recipes for GPL tools conflict with that; see §19.2.**
  - Contributors never need the private recipes: every tool is also found on `PATH` (§8.9).
- **MEGA:** the official C++ SDK, linked in through the owner's `mega-rs` binding (§9.1). It is the only C++
  code in the bot.
- **Binaries that stay external.** These are applications, not libraries, and have no Rust replacement:
  - ffmpeg / ffprobe
  - yt-dlp
  - rclone
  - SABnzbd and par2
  - JDownloader (Java)
  - qBittorrent
  - aria2
  - 7-Zip, optional, since there's a built-in alternative
- **Telegram limits:**
  - 2000 MiB per file for a bot, 4000 MiB for a Premium user session.
  - Edits and sends are rate-limited (flood waits).

## 5. Approaches considered

### 5.1 How plugins are loaded

| | Chosen? | Why not / why |
|---|---|---|
| Compiled into the bot on restart (Caddy/xcaddy style) | No | Needs the Rust toolchain on the server. Builds take 5–20 min and can run out of memory on a 1 GB VPS. Rust only. |
| Native `.so`/`.dll`/`.dylib` | No | Rust has no stable ABI. Each plugin would have to be rebuilt per compiler version, OS and CPU, and a crashing plugin kills the bot. |
| Separate processes speaking JSON over stdio | No | Any language works, but you need one binary per OS/CPU or a script runtime on the server, plus a process and its memory per plugin. |
| **WASM components (wasmtime)** | **Yes** | One file runs on every OS and CPU. Sandboxed, with permissions listed in the manifest. A few MB per plugin. Rust first; Go and JS also compile to it. Python plugins are effectively out. **Agreed with the owner.** |

### 5.2 How parts talk inside the bot

| | Chosen? | Why |
|---|---|---|
| Internal HTTP/JSON between components | No | Serialization and sockets on every call, for nothing gained. |
| Message bus for everything | No | Hides control flow, and every call becomes async plumbing. |
| **Plain Rust traits for calls, one broadcast channel for events** | **Yes** | A call costs nanoseconds and nothing gets copied. JSON exists only at the edge: the web API and external programs. |

### 5.3 How tools (binaries) are delivered

| | Chosen? | Why |
|---|---|---|
| One big private base image (WZML-X today) | No | You can't remove a tool you don't want. |
| `COPY --from` of `/usr/local` from several images | No | Shared libraries collide, and dynamic binaries break on a different base image. |
| **One `FROM scratch` micro image per tool, self-contained under `/opt/wz/<tool>/`, with a `tool.toml`** | **Yes** | Deleting a line removes the tool. Each image is versioned and cached separately. **Agreed with the owner.** |

### 5.4 Database

**SQLite (`rusqlite`, bundled) always runs under the hood** as the local hot copy (`data/cache.db`). It serves reads on
hot paths, so no request waits on a network round trip. **MongoDB (`DATABASE_URL`) is optional, as in WZML-X. When it
is set, it is the only source of truth, and it is the only way data is retained.** *Agreed with the owner.*

- **Without `DATABASE_URL`:** the bot starts fresh, as WZML-X does. Settings and users live only in the hot copy for
  the life of `data/`; a new container or a deleted `data/` starts from zero. Migration (§15) needs `DATABASE_URL`.
- **With `DATABASE_URL`:**
  - **Writes:** MongoDB first, then the hot copy. If the MongoDB write fails, the change fails, so the copy never holds
    data MongoDB doesn't.
  - **Startup:** the hot copy is refreshed from MongoDB. If MongoDB is unreachable, the bot starts from the hot copy
    read-only and refuses writes until MongoDB is back.
  - **The hot copy is disposable:** deleting `data/cache.db` loses nothing; it is rebuilt from MongoDB on the next start.
- **Reads:** hot paths read memory (ArcSwap, §8.7) or the hot copy, never MongoDB.
- Both sit behind one `Store` trait (§8.8). The MongoDB driver is a cargo feature, so a build without it is smaller.
- **One bot per database in release 1.** Each instance has its own hot copy with no cross-instance invalidation, so two
  bots must not share a database.

---

## 6. Architecture overview

```
  Telegram users                                       Browser / other apps
        │ MTProto (Vaegram)                                 │ HTTP + WebSocket
┌───────▼────────────────┐                       ┌──────────▼──────────────┐
│ frontend-telegram      │                       │ frontend-web            │  ← only place JSON/HTML exists
│ commands, menus,       │                       │ HTTP API, WS events,    │
│ status messages        │                       │ file selector, streams  │
└───────┬────────────────┘                       └──────────┬──────────────┘
        │  core.submit(TaskSpec) · core.cancel(id) · core.answer(prompt) · core.events()   ← Rust calls
┌───────▼───────────────────────────────────────────────────▼──────────────┐
│ CORE                                                                      │
│  Tasks · Queue · Pipeline runner · Prompts · Auth · Settings · i18n       │
│  Provider registry: Resolver / Downloader / Extract / Media / Uploader /  │
│                     Search / Command                                      │
│  Tool registry + supervisor        Events: broadcast channel of Arc<Event>│──► SQLite hot copy (+ MongoDB)
└───────┬──────────────────────────────────────────┬───────────────────────┘
  built-in providers (native crates)            plugin host (wasmtime)
  Telegram transfer, HTTP, torrent,             plugins only make decisions; host::http / host::run / host::fs
  aria2, qBit, SAB, JD, rclone, GDrive, …       move the bytes natively
        │                                            │
        └──── external programs from tool packs: ffmpeg, aria2c, qbittorrent-nox, rclone, yt-dlp, … ────┘
```

**The three layers of "plugin":**

| Layer | What it is | Removed by | Example |
|---|---|---|---|
| **Built-in provider** | Native crate, compiled in, implements a core trait | A cargo feature (build) or a config switch (runtime) | Telegram transfer, torrent engine, aria2 adapter |
| **Plugin** | `.wasm` + `plugin.toml` from a repository | `/plugins` → uninstall (all files and database records deleted) | IMDB command, site scrapers, GoFile uploader |
| **Tool** | External binary from a micro image or a config path | Deleting its `COPY --from` line, or its config path | ffmpeg, qbittorrent-nox, rclone |

**Rule for where a feature lives:** if it moves file bytes, keeps a long-lived connection, or supervises a daemon, it is
a **built-in provider**. If it is decision logic or API glue (scrapers, link resolvers, file hosts, lookup commands,
search sites), it is a **plugin**. Plugins move bytes only by asking the host.

---

## 7. Workspace layout

```
Cargo.toml                    workspace
crates/
  types/                      plain data: TaskSpec, options, events, provider traits, operation schema. No runtime, no I/O (ADR 0001).
  net/                        the one guarded HTTP client: scheme allowlist, private-address refusal (§16, ADR 0002)
  engine/                     queue, pipeline + Executor, registry, events, prompts, auth, settings, i18n
  store/                      `Store` trait; SQLite hot copy; MongoDB behind the `mongo` cargo feature
  tools/                      tool registry and daemon supervisor
  ai/                         the `Llm` trait, its providers and the agent loop (§20). Cargo feature `ai`; built in Phase 11.
  plugin-api/                 WIT files + Rust guest SDK (the only crate plugin authors use). Versioned on its own.
  plugin-host/                wasmtime host: load, permissions, host functions, precompile cache, install/uninstall
  telegram/                   Vaegram client pool and session strings, shared by the Telegram frontend and tg-transfer
  frontend-telegram/          Telegram transport, command router, arg parser, menus, status renderer
  frontend-web/               axum: HTTP API, WS, file selector, stream server, player pages (embedded assets)
  providers/
    tg-transfer/              Telegram download + upload (bot, user session, helpers), streaming reads
    http/                     multi-connection direct downloader
    torrent/                  built-in engine (librqbit)
    aria2/  qbittorrent/  sabnzbd/  jdownloader/  rclone/  gdrive/  mega/  seedr/  ytdlp/  youtube/
    archive/                  built-in zip/7z/tar + 7z tool provider (also rar), HatchZip in place on a small disk
    media/                    ffmpeg/ffprobe runner (probe, thumbs, screenshots, convert, sample, split, metadata, -ff)
    tg-clone/                 Telegram → Telegram copy
  rmlx/                       the binary: reads config, builds the registry, starts frontends. Cargo features pick crates.
plugins/                      NOT in this repo. Official plugins live in a separate `rmlx-plugins` repository.
compose.yml                   runs the published image. Everything that builds it lives in a private Docker repository.
docs/
```

### 7.1 Module layout inside a crate

- **Small files, one concern each.** A file holds one type, one command family or one job. Past about 400 lines,
  tests included, it splits into submodules. Several `impl` blocks of one type may live in the submodules of that
  type's module.
- **Folders early.** Once a crate or a folder has more than about 8 modules at one level, or its modules fall into
  separate concerns, they are grouped into folders by concern. New code goes into the folder it belongs to; a new
  folder only when none fits.
- **The current layout:** `foo.rs` declares the group and `foo/` holds its modules. Never `mod.rs`.
- **Tests in their own file** once they pass about 150 lines: `foo.rs` ends with `#[cfg(test)] mod tests;` and the
  tests live in `foo/tests.rs`.
- **Shared code has its own home.** Code used by several modules never lives inside one of them: no shared helpers in
  a command module, no formatting helpers in a handler.
- **Test-only code** (harnesses, fixtures, scenario runners) lives in a `cfg(test)` `testing` module of its crate, or
  in `testkit` when other crates need it.
- **Paths follow the folders.** Nothing is re-exported under its old path after a move.

The two largest crates, the binary, and the Telegram clients' crate:

```
engine/src/
  core.rs  core/{tasks, users, settings}.rs           Core: the door, then tasks, users and roles, settings
           core/tasks/{table, driver}.rs               the live tasks and their slots; one task's driver
  access.rs  access/{auth, gates}.rs                   roles and their checks; the task gates
             access/gates/switches.rs                  the `DISABLE_*` switch table
  runtime.rs  runtime/{queue, lifecycle, pipeline, prompts, events}.rs   how a task runs
  config.rs  config/{settings, i18n}.rs  config/settings/reference.rs   settings and translations
  args.rs  args/{task, link}.rs                        the flags, what they make of a task, what a link names
  registry.rs  stats.rs  clock.rs  testing.rs (cfg(test))
rmlx/src/
  main.rs  startup.rs  app.rs                          the command line; config, store, settings; the bot put together
  providers.rs  plugins.rs                             what is switched on
telegram/src/
  pool.rs  pool/tests.rs                               the clients: build, log in, reconnect, reload
  session.rs                                           session strings
frontend-telegram/src/
  lib.rs                                               Frontend: wiring and run
  client.rs  client/{transport, vaegram}.rs            the bot's side of the connection over the pool's main bot
  dispatch.rs  dispatch/{router, handler, callback, limits}.rs   updates to handlers, the command tables
               dispatch/router/plugin.rs               plugin commands and their reply markup
  guard.rs  guard/{gates, tokens}.rs                   force-sub, BOT_PM and verify; tokens and the login lockout
  settings.rs                                          the settings as the frontend reads them (CMD_SUFFIX, …)
  ui.rs  ui/{render, format, menu, usage, status, live, prompt}.rs   rendering, menus and live messages
  commands.rs  commands/{start, tasks, admin, system}.rs   one module per command family, grouped:
               commands/tasks/{mirror, link, cancel, status}.rs
               commands/admin/{users, broadcast}.rs
               commands/system/{help, ping, log, stats, memory, shell, restart, export}.rs
  testing.rs  testing/{scenario, surface}.rs (cfg(test))     the harness, scenarios, the permission surface
```

"The core" in this document means `types` + `engine` + `store` + `tools` together. They are separate crates so that each
has one job and a change to one doesn't rebuild the rest. Providers depend on `types`, plus `tools` if they run a
binary, `net` if they make HTTP requests (ADR 0002) and `telegram` if they use the Telegram clients, never on another
provider or frontend. `telegram` depends on `types` only. Frontends never import providers; they only talk to `engine`. Heavy
dependencies (wasmtime, the MongoDB driver, librqbit, axum) are each behind a cargo feature.

---

## 8. Core

### 8.1 Task model

```rust
pub struct TaskSpec {
    pub owner: UserId,                 // who pays the limits and owns the settings
    pub origin: Origin,                // Telegram { chat, msg, thread } | Web { session } | Rss { feed } | Api { token }
    pub source: Source,                // Url | Magnet | TorrentFile | NzbFile | TgMessage | RclonePath | GDriveId | MegaLink | Bulk(Vec<Source>)
    pub engine: EngineHint,            // Auto | Named("qbittorrent") , from /qbmirror, /jdleech, /nzbleech, -ad, …
    pub opts: TaskOptions,             // every WZML-X flag as a typed field 
    pub dest: Destination,             // Telegram { chat, thread, mode } | GDrive { id } | Rclone { path } | Mega | YouTube | TgClone | Ext { provider, params }
}
```

- **`Source` and `Destination` are open.** Both have an `Ext { provider, params }` variant, and `TaskOptions` carries a
  per-provider options map checked against the schema that provider declares. A plugin downloader or uploader (the
  file hosts, for example) adds its own source, destination and options without a change to `types`.
- **The frontend's only job is to build a `TaskSpec`.** The Telegram frontend parses `/leech -z pw -sp 1g link`; the web
  frontend reads a form; RSS builds one from a feed item. The core never sees a Telegram message.
- **Lifecycle:** `QueuedDownload → Downloading → Processing(step) → QueuedUpload → Uploading → Seeding? → Done | Failed | Cancelled`.
  Every state change is an `Event`.
- **Progress** is a `Progress` struct of `AtomicU64`s (`done`, `total`, `speed`) plus a small mutex-protected `Detail`
  (name, sub-name, stage, engine, count, torrent stats), shared through `Arc`. Providers write to it, and readers take a
  `Snapshot` when they render. Nobody polls on a timer per task.
- **Working files** are a typed `FileSet` (a list of `FileEntry { path, size, kind, origin_step }`) passed between
  steps. WZML-X's file-name conventions (`mltb`, `_mltbss`, `{dir}10000`) are gone.
- **Persistence:**
  - Unfinished tasks are written to the `tasks` table so they can be reported or resumed after a restart, as in WZML-X.
  - Downloads live in `downloads/<task-id>/`, which is deleted when the task ends.

### 8.2 Queue and limits

- One `Queue` with separate download and upload slots, implementing `QUEUE_ALL`, `QUEUE_DOWNLOAD` and `QUEUE_UPLOAD`.
  Force flags `-f`, `-fd` and `-fu` skip the queue. Waiting tasks are promoted in FIFO order, uploads first, as WZML-X does.
- `/forcestart` and `-f` work by task id.
- **Gates before a task is admitted** (from `pre_task_check` and `limit_checker`):
  - bot and per-user max tasks, plus per-user overrides
  - `USER_TIME_INTERVAL`
  - force-sub, verify token, `BOT_PM`
  - per-source size limits (`*_LIMIT`) and `STORAGE_LIMIT`, checked once the size is known. Every configured limit is
    checked (WZML-X's `limit_checker` reads only the first per list); `CLONE_LIMIT` and `SEEDR_LIMIT` join the table
    with their providers.
  - **A torrent leech larger than the disk isn't refused** (`core/tasks/room.rs`): it takes the files that fit, uploads
    and deletes them, looks at the free space again and goes on. What running downloads have yet to write counts as
    taken; while another task may still free space it waits without its slot. aria2 and qBittorrent hand such a torrent
    to the built-in engine. `-stream [n]` forces it, n files at a time. It needs a Telegram destination and none of
    `-d`, `-e`, `-z`, `-j`, `-m`, `-ad`, `-seedr`; one file larger than the disk still fails. After each round
    the task's record keeps the torrent's hash, the indices of the files left and what was sent, so a resumed task
    takes only the rest and its finished message lists all; another torrent behind the same link starts from its first
    file. When a later round fails or is cancelled, the list of the files sent comes before the notice.
  - **One switch table** (`access/gates/switches.rs`): each `DISABLE_*` key maps to the source, engine or command it
    stops (`LEECH`, `MIRROR` but not the file hosts, `SEED`, `FF_MODE`, `TORRENTS`, `MEGA`, `YTDLP`, `BULK`, `MULTI`,
    and `JD`, `NZB`, `SEEDR`, `RSS`, `SEARCH`, `STREAM`, `PLUGINS` by engine or command id). Checked in `Core::submit`
    and as each task command is read, for every role, and only when a task is added, as in WZML-X; each refusal with
    its own message. A switch whose feature isn't built yet is declared and does nothing until that feature registers.
- A task waiting in the queue holds no external resources. aria2, qBittorrent and SABnzbd jobs are added paused; other
  engines simply don't start yet.

### 8.3 Pipeline

A list of steps. Each step implements:

```rust
#[async_trait]
pub trait Step: Send + Sync {
    fn id(&self) -> StepId;
    fn provider(&self) -> &str;                          // names the step's provider in the log span
    fn wanted(&self, task: TaskView) -> bool;            // from TaskOptions + user settings
    async fn run(&self, task: TaskView, ctx: &TaskCtx, files: FileSet) -> Result<FileSet>; // reads its flags from task
}
```

The order is the same as WZML-X's `task_listener.py`:

1. seed copy
2. remove excluded extensions
3. join (`-j`)
4. extract (`-e`)
5. custom ffmpeg commands (`-ff`)
6. metadata
7. name swap (`-ns`)
8. screenshots (`-ss`)
9. convert (`-ca` / `-cv`)
10. sample video (`-sv`)
11. compress (`-z`)
12. split (leech only, not with `-z`)

Step 4 uses the `Extractor` registry and step 11 the `Compressor` registry. Steps 5, 6, 8, 9, 10 and the video branch
of 12 use the media traits (§9).

The runner sits behind `trait Executor`. Release 1 builds only the local executor. Because a `TaskSpec` is plain
serializable data, a remote worker can implement the same trait later (`TODO(worker)`, §13).

**Split for leech is virtual unless the content has to change.** A document over the size limit is uploaded as byte
ranges of the original file (`upload_stream` over an offset reader), named `name.001`, `name.002`, … No part files are
written. Video splitting at keyframes still runs ffmpeg, because each part has to play on its own.

### 8.4 Prompts (questions to the user, independent of frontend)

When a provider needs the user (for example to select torrent files, pick a JDownloader package, choose a GDrive
category or a dump chat), it calls `task.ask(Prompt::SelectFiles(tree)).await`. The core emits `Event::Prompt`, and
whichever frontend owns the task renders it: Telegram as buttons plus a WebApp link, the web as a page. The answer comes
back through `core.answer(prompt_id, Answer)`. Providers never send messages themselves.

An AI confirmation card (§20.3) is a prompt owned by a user, not by a task: `core.confirm(actor, chat, card)` emits
`Event::UserPrompt { user, chat, id, prompt }` and `Event::UserPromptEnded` ends it. Telegram shows it in `chat`, or in
the user's PM when there is none (an MCP call); the web box shows a chatless one on its page. Only that user answers
it, and only on Telegram or in a browser session, never with an API token, so an outside agent can't approve its own
call. At most three cards wait on one user at a time; past that a call is refused (`ai.cards_full`) and nothing is
shown, so a token's calls can't flood the user's PM.

### 8.5 Events

`core.events()` returns a `tokio::sync::broadcast::Receiver<Arc<Event>>`. The events are:

- `TaskAdded`, `TaskChanged { id }` (merged: at most one per task per tick), `Prompt`, `TaskDone { summary }`,
  `TaskFailed`, `Notice`, `PluginsChanged`
- `PluginEvent`, for plugin commands: rendered replies, see §10.4

A frontend that falls behind gets `Lagged` and re-reads a full snapshot. The core never blocks on a frontend.

### 8.6 Auth and permissions

- **Roles:** `Owner`, `Sudo` and `User`, plus "no role" for everyone else. Blacklisting is a state on top of a
  role, not a role. The full model, the permission table and the rules for the web and the API are in §21.
- Every core call takes an `Actor` and checks it. Frontends cannot get around this.
- **`UserId` is an internal id, not a Telegram id.**
  - An `identities` table links it to ways of logging in: `telegram:<id>`, and later others such as `web:<name>`.
  - Telegram chats used as authorized or dump targets are stored as `ChatRef`, separate from users.
  - Release 1 links every user to a Telegram identity and requires `BOT_TOKEN`, as WZML-X does. A web-only mode needs
    no migration, because nothing is keyed on Telegram ids. *Architect's call.*
- Web sessions map to the same `UserId` as Telegram (see §11.2), so one person has one set of rights and settings.

### 8.7 Settings and config

- **Precedence, as in WZML-X:** `config.toml` < environment variables < runtime overrides stored in the database (edited
  from `/bsetting`). `locked` keys (§21.3) are the exception: they are never read from the database.
- Per-user settings are typed, with the user's value falling back to the bot value, then the default. **One function
  resolves them**, replacing WZML-X's `user_dict.get(K) or Config.K` repeated everywhere.
- Kept in memory behind `arc_swap::ArcSwap`. Reads are lock-free; writes go through the `Store` (§5.4), then swap the pointer.
- **Files** (thumbnails, `rclone.conf`, `token.pickle`, service-account zips, cookies, `.netrc`, list files) live in the store
  (in MongoDB when it is set; all are well under its 16 MB document limit), so a fresh container restores everything from
  `DATABASE_URL`. They are cached on disk under `data/files/…` and read from there.
- Config key names stay the same as WZML-X's wherever the meaning is the same, so a WZML-X user can recognize every key.
- **Settings export and import** (WZML-X's `settings_portal.py`): a user exports their settings as a
  passphrase-protected file and restores it later. File-backed, privileged and transient keys are left out, as in WZML-X.
  - The file is WZML-X's: kind `wzmlx-user-settings`, `v = 1`, sealed as a session is (§21.10) under the AAD
    `wzmlx.usettings.v1`, so an export opens in both bots. `USER_SESSION` is left out too (WZML-X exports it).
  - Import refuses a newer `v`, another kind and a file over 512 KiB, then sets each key through
    `Core::set_user_setting` as that user (§21.3) and reports what it restored and what it ignored.
- **Menus come from one page table,** `types/src/schema/pages.rs`:
  - the `/usetting` pages in WZML-X's order (general, leech, thumbnail, uphoster and its hosts, mirror, rclone, gdrive,
    mega, seedr, clone, ffmpeg, yt-dlp), each a list of keys with its Back target;
  - the `/bsetting` groups: on/off (`DISABLE_*`), limits (with units), restart-required and no-reset.
  - A key that isn't declared yet is skipped, so a page fills in as later phases declare its keys and no later phase
    edits a menu file. Values are parsed by the key's `Kind`; a bad value is refused, never silently kept.
  - The page offset and the view/edit mode travel in the callback data, per menu (WZML-X keeps them in globals that
    every user shares).
  - `/bsetting` follows §21.3: Sudo edits `sudo` keys, sees `owner` keys read-only, and `locked` keys are listed but
    never editable. `Core::set_bot_setting` enforces it; the menu only hides what would be refused.
- **Files through the door.** `Core::{put, delete}_user_file` and `Core::{put, delete}_bot_file` take only fixed names,
  check the bytes, store them through the `Store`, refresh the cache and audit the change without the bytes.
  - User files: thumbnail (any image ffmpeg reads, kept as a JPEG), `rclone.conf` (§21.5's check), `token.pickle` (read with
    `serde-pickle`), cookies (Netscape lines).
  - Bot files (Private Files): `token.pickle`, `rclone.conf`, `accounts.zip` (a zip of `*.json` only), `cookies.txt`,
    `.netrc`, `shortener.txt`, `terabox.txt` and `config.toml` are the owner's (credentials, §21.3);
    `categories.txt` and `list_drives.txt` are Sudo's. Any other name is refused (WZML-X writes any name it is sent).
  - `config.toml` is written to `data/config.toml`, never to the store, because it holds `locked` keys. Its other keys
    apply at once; `locked` ones at the next restart.
  - `accounts.zip` turns `USE_SERVICE_ACCOUNTS` on, and its removal off; the category and drive lists are read again
    on a change and cleared when deleted.
- **Reset.** `Core::reset_user` clears a user's settings, stored files and vault key, and keeps their role flags,
  blacklist and verification (WZML-X's reset-all drops `BLACKLIST` and leaves the file blobs and the key behind).
- **Keys added in Phase 6** (defaults are WZML-X's unless the line says otherwise):
  - `DISABLE_*` (16, bot, sudo, `Bool`): checked in one table (§8.2). `DISABLE_JD`, `_NZB` and `_SEEDR` default to
    `true`, as in WZML-X; the rest `false`.
  - `THROTTLE_SERVICES` (bot, sudo, `auto`/`always`/`never`, default `auto`): while ffmpeg work fills its slots, pause
    SABnzbd and JDownloader, and each of them while the other's heavy step runs. `auto` means a low-end host: ≤ 2
    usable cores or ≤ 1536 MiB of memory, the container's limit first (`tools::throttle`, WZML-X's `bot_lock.py`).
    The ffmpeg lock (Phase 4) has pause hooks; the jdownloader and sabnzbd providers register theirs when their daemon
    starts (Phase 8).
  - `MEDIA_STORE` (bot, sudo, `Bool`, default `true`): "Store Link" and "Share Link" under each leech file that went to
    a dump chat or `LEECH_LOG_CHAT`. The link is `/start file_<token>`, a 128-bit `streams` token (§8.8) that maps to
    the message; WZML-X's base64 of `chat&&message` let anyone copy any message the bot can read.
  - `DELETE_LINKS` (bot, sudo, `Bool`, default `false`): once a task's end message is out, the frontend deletes the
    command and the message it replies to, as WZML-X does; the BotPM "Task Started" notice is then kept.
  - `INC_TASK_NOTIFY` and `INC_TASK_RESUME` (bot, sudo, `Bool`, default `false`): after a restart, tell each chat which
    tasks were cut off, and re-submit each stored `TaskSpec` through `Core::submit` as its owner, so roles, switches and
    limits are checked again and the download starts over. With both off the records are cleared.
  - `UPLOAD_PATHS` (bot and user, `Python(Dict)`, name → destination): declared in Phase 5; Phase 6 adds the menus.
  - `RCLONE_SERVE_URL`, `_PORT` (default 8081), `_USER`, `_PASS` (bot, owner, `_PASS` secret): a supervised
    `rclone serve http` (§8.9) over the owner's `rclone.conf`, basic auth only when user and password are both set,
    restarted on an edit through `Config::changes()`. The completion message adds "🔗 Rclone Link". Built in Phase 8.
  - `LINKS_LOG_ID` (bot, sudo, `Int` chat id): a "Started" message (user, message link, source link) on `TaskAdded`.
    A source link with credentials in it is shown as text (§21.10).
  - `SET_COMMANDS` (bot, sudo, `Bool`, default `true`): the command list registered with Telegram, built from the
    command table and the help text with `CMD_SUFFIX`, leaving out switched-off features; at start and again when the
    key, `CMD_SUFFIX` or a `DISABLE_*` key changes.
  - `TIMEZONE` (bot, sudo, an IANA zone name, default `Asia/Kolkata`): one helper, `clock::local` (`jiff`), for the
    restart message, log timestamps, the unfinished-tasks notice and the crash report.
  - `DEFAULT_UPLOAD` (bot and user, sudo, `gd`/`rc`, default `rc`; anything else reads as `rc`): where a mirror without
    `-up` goes, the user's value first.
  - `STATUS_LIMIT`: unchanged, but a status page that carries a banner holds at most 2 tasks (a photo caption holds
    1024 characters). WZML-X rewrites the setting to 2; RMLX never does.
  - `INSTADL_API`: a setting of the `direct_links` plugin (Phase 7), not a core key.
  - `IMAGES` (`List` of `https` URLs or Telegram file ids) and `USE_IMAGES` (`Bool`, default `false`), bot, sudo: with
    both, start, stats and status go out as a random image with the text as its caption, falling back to plain text
    when Telegram refuses the photo. Only Sudo adds and removes images (WZML-X: any authorized user).
  - `IMG_SEARCH` (`Str`, comma-separated queries as in WZML-X, not a `List`), `IMG_PAGE` (`Int`, default 1, read
    clamped to 1..=50), `IMG_SOURCES` (`List` of `wallpaperflare`,
    `wallhaven`, `peapix`; default `wallpaperflare`), bot, sudo: at start and on a change, with `USE_IMAGES` on, image
    URLs are fetched through `rmlx-net`'s guarded client, de-duplicated and added to `IMAGES`; a failing source is
    logged and skipped. A source's page is read up to 2 MiB.
  - `MEM_BUDGET` (bot, sudo, `Int` MiB, default 0 = 15 % of the container limit, clamped to 48–512): a byte semaphore
    around HyperDL's chunk buffers; one request over the budget still passes alone. Phase 10.
  - `MEM_DEEP_STATS` (bot, sudo, `Bool`, default `false`): `/memory` adds counts it gets cheaply (tasks, pooled
    clients, open sessions, loaded plugins, cached files). Phase 10.
  - `USER_SESSION_KEY_TTL` (bot, owner, seconds, default 43200, capped at 30 days) and `ENABLE_TELEMETRY` (bot, owner, `Bool`, default
    `false`; WZML-X's is `true`, and an imported `true` is dropped): §21.10 and §16.

### 8.8 Storage (SQLite hot copy + optional MongoDB)

- **`Store` trait:** the engine reads and writes through it and never names a database. The SQLite and MongoDB
  implementations live in the `store` crate.
- **MongoDB** (only with `DATABASE_URL`, in builds with the `mongo` cargo feature, which releases turn on): one
  database per bot, named `rmlx_<bot id>` after the id at the start of `BOT_TOKEN`, or `rmlx` without a token. The
  collections are listed below. Indexes and migrations are embedded in the binary. The driver pool is small (`maxPoolSize` 4, `minPoolSize` 0).
- **Hot copy:** `data/cache.db`, WAL mode, prepared statements. It holds every collection under the same names, with
  MongoDB too, so reads keep working while MongoDB is down; an empty MongoDB is first filled from the hot copy.
  Because rusqlite blocks, it runs on its own thread.

| Collection | Contents |
|---|---|
| `settings` | runtime config overrides; aria2/qBittorrent/SABnzbd options |
| `users` | one row per internal `UserId`: role flags, blacklist expiry, preferences as JSON, encrypted user session |
| `identities` | `(kind, external_id) → UserId`, e.g. `telegram:123456` |
| `chats` | authorized chats/topics, dump chats, per-chat flags (`ChatRef`) |
| `tasks` | unfinished tasks; for a torrent sent in rounds also the files left and the links sent |
| `rss` | feeds per user, last item, filters, paused state |
| `streams`, `playlists` | stream tokens (128-bit random) → message reference, expiry; playlists |
| `plugins` | installed plugins: source, version, sha256, enabled, granted permissions, settings |
| `pm_users` | users who started the bot in PM (for broadcast) |

### 8.9 Tool registry and supervisor

- `tool.toml` lives inside each tool folder:

  ```toml
  name = "ffmpeg"
  version = "7.1"
  bin = { ffmpeg = "bin/ffmpeg", ffprobe = "bin/ffprobe" }   # may name renamed files
  ```

- **Lookup order for each tool:**
  1. `[tools]` path in `config.toml` (Windows and macOS)
  2. `/opt/wz/*/tool.toml` (Docker)
  3. `PATH`
- Providers declare `requires = ["ffmpeg"]`. Startup enables a provider only when what it needs is found, and
  `/stats` lists what is missing.
- **The supervisor owns every daemon** (aria2c, qbittorrent-nox, sabnzbd, JDownloader, `rclone serve`):
  - Each daemon is started **on first use** on `127.0.0.1` with a random free port and a random secret.
  - It is restarted with backoff if it crashes.
  - It is stopped after `DAEMON_IDLE_STOP` minutes with no tasks (default 10). Daemons that hold seeding torrents stay up.
  - All daemons are stopped when the bot exits. aria2 uses `--stop-with-process`; the others are killed through the
    child handle or job object.
- **CPU limits** (WZML-X's `taskset`/`cpulimit`, `FFMPEG_CORES`, `CPU_LIMIT`):
  - Linux: CPU affinity and nice values through `rustix`. `CPU_LIMIT` (percent of one CPU, for the JDownloader and
    SABnzbd daemons) runs the daemon under the `cpulimit` tool (`cpulimit -l <percent> -- <program>`), as WZML-X's
    `jdownloader_booter.py`, adding `-f` for Debian's limitcpu flavour, which otherwise starts the program in the
    background and exits; the tool joins the confined process's allowed programs and dies with its tree. Without
    `cpulimit` in the tool registry the daemon runs uncapped and the bot logs it.
  - Windows: affinity and the priority class through the job object; no `CPU_LIMIT` cap (a job object's CPU rate
    needs `unsafe`, which the crate forbids).
  - macOS: nice only.
  - In a container, the CPU and memory available are read from cgroup limits (v2, then v1), as WZML-X's `bot_lock.py`
    does, not from the host's totals.

### 8.10 i18n

All user-facing text lives in `engine/i18n/<lang>/<area>.toml` (en and bn, as in WZML-X), with `{name}` placeholders. Frontends
look up keys; nothing user-facing is hard-coded in provider code.

### 8.11 Operation schema and the AI seams

AI is a native part of RMLX and is designed in full in §20. It is built in Phase 11, which starts after Phases 1 and 2
(its web and plugin parts wait for Phases 9 and 7) and is not a gate for release 1. Three seams go in during Phase 1 so that Phase 11 touches no provider and no
frontend. Each is marked `TODO(ai)` until then. *Agreed with the owner.*

- **One operation schema.** Every core operation (submit, cancel, answer a prompt, change a setting, …) and every
  setting is described once, as typed data in `types`: name, description, input schema, the role it needs, and its
  effect (`Read`, `Write` or `Destructive`). The Telegram menus (§11.1) and `/api/v1` (§11.2) are generated from it,
  and so are the AI's tool definitions (§20.3). A new feature is usable by AI with no extra code.
- **`Advisor` hook.** The pipeline runner calls an optional `Advisor` between steps and on `TaskFailed`, which
  only watch, and once more before upload: `names(task, files)` may rename files (within 10 s, only without `-n`; each
  name sanitised, keeping its extension, never clashing, inside the task folder). Phase 11's name advisor is the only
  one; failure explanations are a button instead (§20.5).
- **The tool door is in `engine`.** The schema can't generate every tool (`Kind::Any`, empty inputs, one core
  method per operation), so `engine/src/core/ops/tools.rs` holds an explicit table: one row per exposed operation
  with its English description, JSON schema, token scope and core call. `Core::tools` and `Core::call` serve the AI
  loop, `/mcp` and the permission test alike.
- **The `ai` crate** exists from Phase 0 as an empty member, so the dependency direction (`ai` → `engine`, never
  the reverse) is fixed from the start.

---

## 9. Provider interfaces

Every interface below exists both as a Rust trait in `types` (for built-ins) and as a WIT interface in `plugin-api` (for
plugins). The plugin host wraps a WASM plugin so that it implements the same Rust trait. To the core, a plugin and a
built-in look the same.

The registry stores providers as `dyn Trait`, so every trait here uses `#[async_trait]` (as `Step` does in §8.3).
Each trait has one job, so a provider implements only what it can do: a rar extractor implements `Extractor` and not `Compressor`.

```rust
pub trait Resolver   { fn accepts(&self, url: &Url) -> Accept;   async fn resolve(&self, url: &Url, ctx: &Ctx) -> Result<Resolved>; }
// Resolved = Direct(Vec<DirectFile{url, headers, name?, size?}>) | Magnet | Torrent(Bytes) | Nzb(Bytes) | Folder(Vec<..>)
pub trait Downloader { fn accepts(&self, src: &Source, hint: &EngineHint) -> Accept;
                       async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded>; }
// DownloadJob = source, hint, options, owner, role, Authority (§21.4), Start (opens at the download slot)
// Downloaded = { files: FileSet, seed: Option<Box<dyn Seeder>> }
pub trait Extractor  { fn handles(&self, f: &FileEntry) -> Accept;
                       async fn extract(&self, j: &ExtractJob, ctx: &TaskCtx) -> Result<FileSet>; }
// ExtractJob = { archive, into, password, limit }
pub trait Compressor { fn formats(&self) -> &[ArchiveFormat];
                       async fn compress(&self, j: CompressJob, ctx: &TaskCtx) -> Result<FileSet>; }
// CompressJob = { files, source (the one item packed), output (<name>.zip), format, password, volume_size }
pub trait Prober      { async fn probe(&self, f: &Path) -> Result<MediaInfo>; } // is_video() skips mjpeg/png/bmp covers
pub trait Thumbnailer { async fn thumbnail(&self, f: &Path, kind: ThumbKind, ctx: &TaskCtx) -> Result<PathBuf>;
                        async fn screenshots(&self, f: &Path, count: u32, ctx: &TaskCtx) -> Result<Vec<PathBuf>>;
                        async fn leech_thumb(&self, f: &FileEntry, r: &ThumbRequest, ctx: &TaskCtx) -> Result<LeechMedia>; }
pub trait Transcoder  { async fn run(&self, job: &MediaJob, f: &FileEntry, ctx: &TaskCtx) -> Result<FileSet>; }
// MediaJob = Convert{kind, ext} | Sample{seconds, part} | VideoSplit{part_size, max_size}
//          | Metadata{video, audio, subtitle, global} | Custom{argv, delete_input}
pub trait Uploader   { fn accepts(&self, d: &Destination) -> Accept;
                       async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded>; }
//                     async fn preflight(&self, job: &UploadJob) -> Result<()>;  // in submit; refuses the task
//                     fn part_limit(&self, job: &UploadJob) -> u64;            // caps a leech's split size
//                     async fn existing(&self, name, job, ctx) -> Result<Vec<Link>>; // STOP_DUPLICATE
// UploadJob = files, destination, options, origin, owner, role, name, keep_files (a seeder still holds the files)
// Uploaded = { files: Vec<SentFile>, links: Vec<Link{name, url, kind, size}>, content, counts, path }, typed
pub trait Search     { fn kinds(&self) -> &[SearchKind];  async fn search(&self, q: Query) -> Result<Vec<Hit>>; }
pub trait Command    { fn spec(&self) -> CommandSpec;    async fn run(&self, inv: Invocation) -> Result<Reply>; }
pub trait Cloner     { fn accepts(&self, s: &Source, d: &Destination) -> Accept;
                       async fn copy(&self, job: &CloneJob, ctx: &TaskCtx) -> Result<Uploaded>; }   // /clone
pub trait Remote     { fn accepts(&self, t: &RemoteRef) -> bool;  // /count, /del, /list, /gdclean, folder pickers
                       async fn count(..) -> Result<Count>;  async fn delete(..);
                       async fn search(&self, q: &RemoteQuery, ctx) -> Result<Vec<Entry>>;
                       async fn browse(&self, f: &RemoteRef, kind: EntryKind, ctx) -> Result<Vec<Entry>>; }
pub trait Account    { async fn details(&self, s: &dyn Settings) -> Result<Vec<(String, String)>>;  // /usetting panels
                       async fn clear(&self, s: &dyn Settings) -> Result<(u32, u32)>; }  // default: refused
```

- `Accept` is `No | Yes(priority)`. The registry picks the highest priority. An engine hint (`/qbleech`) forces a
  provider by name. Config can disable any provider by id.
- `TaskCtx` gives a provider:
  - its progress handle and cancellation token (`tokio_util::sync::CancellationToken`; ADR 0001)
  - its task folder and resolved user settings
  - `ask()`, and a log scope
  - `files`: stored files (`rclone.conf`, `token.pickle`, cookies, …) copied into the task folder on demand (§21.6)
  - `leech`: the split size and document choice, worked out when a leech starts
  - `media` and `prober`: thumbnails and media facts for uploaders, when the media provider is built. ytdlp leaves
    each video's thumbnail at `<task folder>/yt-dlp-thumb/<stem>.jpg`, outside the `FileSet`, where the chooser looks
    first (`hyperul_utils.py:62-67`)
- The executor is called when a task is admitted. It waits for the download slot before calling a downloader, except
  one whose `adds_stopped()` is true (aria2, qBittorrent): that one is called at once, adds its download stopped, and
  waits on `job.start`, which opens at the slot.
- A download may hand back a `Seeder`. With `-d` the executor runs it from the end of the download beside the steps
  and the upload, which then work on linked copies under `.seed-copy/` (`FileSet.base`) and keep the files. After the
  upload the task is `Seeding` until the seeder ends; a cancel then ends the task done, with the torrent's last stats.
  Without `-d` the seeder is dropped at once.
- The executor looks the uploader up when the upload starts, so `submit` checks only the downloader. When the upload
  ends the core announces `TaskUploaded`, before any seeding; `TaskDone` follows when the task ends.
- Cancel works the same everywhere. Seeding stats, file selection, pause and resume are optional capabilities a
  provider can expose (`fn torrent(&self) -> Option<&dyn TorrentControl>`).
- Added in Phase 8 (built-ins only; a plugin can be a `Search` and an `Uploader`, not these):
  - `Cloner` (`/clone`): gdrive (server-side Drive copy), rclone (`rclone copy` between remotes), tg-clone (posts
    copied chat to chat), mega. The executor picks one by source and destination; a clone is a task with no
    download or upload stage.
  - `Remote` (`/count`, `/del`, `/list`, `/gdclean` and the folder pickers): gdrive and rclone. With an `mtp:` id or
    an `mrcc:` path a provider uses only the caller's own `token.pickle` or `rclone.conf`; the owner's Drive or
    remotes go through the §21.4 check (`access::borrowed`), refused to a User as `gate.owner_cloud`.
  - `Account` (the `/usetting` panels): Seedr and MEGA, read with the user's own credentials, else the bot's. `/seedrlink`
    is its own `SeedrLinks` seam, `None` without the `seedr` feature.
  - `Destination::Hosts(Vec<String>)` (`/uphoster`): the upload goes to each named file host at once, each a plugin
    uploader; an empty list is the user's `UPHOSTER_SERVICE`, filled in at `submit`.
  - Search is one registry for every source: Torrent-API, qBittorrent's search plugins and search plugins. A search
    plugin enabled through `/plugins` joins it at the next start.

**Provider map (first release):**

| Interface | Built-in providers | Plugins (official `rmlx-plugins` repo) |
|---|---|---|
| Resolver | t.me links | the 54 direct-link scrapers, ouo/shortener bypass, AllDebrid, Debrid-Link |
| Downloader | http, torrent (librqbit), aria2, qbittorrent, tg-transfer (incl. HyperDL-style parallel), ytdlp, gdrive, rclone, mega, jdownloader, sabnzbd, seedr | none |
| Extractor, Compressor | built-in (zip, 7z, tar.*), 7z tool (everything 7-Zip reads, including rar); HatchZip, in place, when the disk can't hold the archive and its files | none |
| Prober, Thumbnailer, Transcoder | media (ffmpeg) | none |
| Uploader | tg-transfer (leech), gdrive, rclone, mega, youtube | gofile, pixeldrain, buzzheavier, devuploads, vikingfile (Streamwish and Filelion are direct-link settings, not uploaders: WZML-X uploads to these five) |
| Search | qbittorrent search plugins, Torrent-API (`SEARCH_API_LINK`), gdrive list | nzb_search (Hydra) |
| Command | `/exportsession` (in `frontend-telegram`, can be turned off in config) | anilist, mydramalist, imdb, mediainfo, speedtest, nzb_search |
| Cloner, Remote, Account | Cloner: gdrive, rclone, tg-clone, mega. Remote: gdrive, rclone. Account: seedr, mega | none |

`/exportsession` (WZML-X's gen_pyro_sess plugin) is built in, not a plugin. It runs a Telegram login (code, 2FA) and
outputs a session, and plugins are not allowed to touch Telegram or sessions. *Architect's call.*

The routing order matches WZML-X's: Telegram → direct dict → JD → qBittorrent → NZB → Seedr → rclone → GDrive → MEGA
→ **default engine**. WZML-X's default engine is always aria2 and handles every plain link, magnet and `.torrent`.
RMLX makes the default a setting:

- `DEFAULT_TORRENT_ENGINE` and `DEFAULT_DIRECT_ENGINE` each take `builtin` or `aria2`.
- Both default to **`builtin`** (librqbit / http), so a machine with no tools still works.
- Setting both to `aria2` gives exactly WZML-X's behaviour, including the aria2 options editor and aria2 seeding.
- If a configured engine's tool is missing, RMLX falls back to `builtin` and logs it.

*Architect's call.*

### 9.1 MEGA: the SDK called directly from Rust

WZML-X uses MEGA's official C++ SDK through a Python binding that its Docker image provides, and calls it in
process. RMLX does the same in Rust: **`mega-rs`**, the owner's own Rust binding built from the SDK repository, is a
normal dependency, and the `mega` provider calls its functions directly. There is no CLI, no MEGAcmd and no helper process. *Agreed with the owner.*

- **It is possible.** Checked against `meganz/sdk` v10.24.0:
  - The license is BSD-2-Clause, which is compatible with AGPL and has no source-offer duty.
  - The SDK ships one public header made for bindings, `include/megaapi.h` (`MegaApi`, `MegaNode`, `MegaTransfer`,
    `MegaRequest`, and listener classes with virtual callbacks). Its own Java, iOS and Qt bindings are generated from
    it with SWIG. SWIG has no Rust output, so `mega-rs` is written with `cxx` plus a small C++ shim that subclasses
    the listeners and forwards each callback to Rust.
  - WZML-X calls about 45 functions of that API (login, folder login, fetch nodes, public nodes, start download and
    upload, export, cancel, account details). That is the surface `mega-rs` needs, not the full SDK.
  - The SDK builds with CMake and vcpkg. The optional parts (ffmpeg, MediaInfo, FreeImage, pdfium, libuv, readline)
    are all off by default. The required dependencies are Crypto++, curl, ICU, libsodium and SQLite, plus OpenSSL
    through the `use-openssl` feature.
- **Who owns what:**
  - **[`mega-rs`](https://crates.io/crates/mega-rs)**, published on its own: the binding and its C++ shim, and
    `sdk/build.sh`, which clones `meganz/sdk` at the tag in its `SDK_REV` (**the pin: v10.24.0**) and builds it.
  - **Docker repository (Phase 10):** the builder image carries the SDK built as static libraries for the release
    target and sets `MEGA_SDK_DIR`. `packaging/release-linux.sh` compiles the release archives in it.
  - **This repository:** `providers/mega`, which implements `Downloader` and `Uploader` on top of `mega-rs` and
    contains no `unsafe` and no C++.
- **What `mega-rs` gives the provider** (the contract between the two repositories):
  - async functions for requests (login, fetch nodes, public node, export, account details) that return `Result`
  - transfers that report progress through a handle the provider reads, and stop on a cancel call
  - SDK callbacks arrive on the SDK's own threads; `mega-rs` passes them to tokio through channels, so the provider
    never blocks the runtime
  - no C++ exception and no Rust panic crosses the boundary: both become an `Err`
- **A cargo feature, `mega`, off by default.** Building with it needs the builder image (or a machine with
  `MEGA_SDK_DIR` set). The release image is built with it; a plain `cargo build` is not, so a contributor never
  needs the SDK. Without the feature, MEGA links are answered with "not built in", and `/stats` says so.
- **`mega-rs` comes from crates.io.** Cargo resolves it whether or not the feature is on. **The stub build:** with `MEGA_SDK_DIR` unset, its `build.rs`
  compiles no shim, `mega_rs::BUILT` is `false` and every call returns `Error::NotBuilt`, so the workspace builds and
  tests on any machine; `MEGA_SDK_REQUIRED=1` turns a missing SDK into a build error for the release build.
- **Accepted risk: the SDK runs inside the bot's process.** Unwinding (§12) turns a Rust panic into a failed task,
  but a segfault inside the C++ SDK can't be caught and stops the bot; Docker then restarts it and unfinished tasks
  are reported (§18.1). This is the same exposure WZML-X has today. It is the one exception to the anti-goal in §3.
- **Linking:** the SDK and its dependencies are linked statically, including the C++ runtime.
- **Building the SDK for musl: proven** by the Phase 1H spike (the recipe is `sdk/build.sh` in `mega-rs`). It links fully static on Alpine with two small SDK source fixes applied at
  build time (an OpenSSL 3 `NULL` compile error, and libstdc++'s infinite waits on musl). `debian:stable-slim` is the
  fallback that needs neither.
- **Size and memory, measured:** the SDK adds about 24 MB to the static binary with ICU trimmed (about 48 MB
  untrimmed, so it ships trimmed). After logging in to a folder and fetching its nodes, the process holds about
  18 MB RSS, and idles at near-zero CPU.
- **The SDK keeps a local cache** per session: `<task folder>/.mega_sdk/<main|folder|upload|clone>`, removed when the
  session ends, is cancelled or fails, and never reused across sessions (WZML-X: `<downloads>/.mega_sdk/<hex>`). The
  `/usetting` panel's is `data/mega/.mega_sdk/panel-<n>`, removed after.
- **Windows and macOS:** release binaries are built without `mega` until `mega-rs` supports those targets; vcpkg
  covers both, so nothing in the design blocks it.
- **This replaces** the pure-Rust `mega` crate and MEGAcmd, which earlier drafts left as options.
---

## 10. Plugin system

### 10.1 Package

A repository contains one or more plugin folders:

```
plugin.toml
src/lib.rs                 implements one plugin-api world
.github/workflows/release.yml  builds <name>.wasm, attaches it to the release with its sha256
```

While the plugin repositories are private there are no Actions minutes, so releases are built by hand
(`just release <name>`, then `gh release create`); the workflow runs once they are public.

```toml
name = "imdb"                       # [a-z][a-z0-9_]{1,31}
version = "1.0.0"
kind = "command"                    # command | resolver | uploader | search | extractor | compressor | downloader
api = "0.3"                         # plugin-api semver; the host refuses incompatible plugins
requires = []                       # tools that must exist on this machine
platforms = ["*"]                   # or e.g. ["linux-arm64"]
permissions = ["net:imdb.com", "net:*.media-imdb.com"]   # net:<host-glob> | run:<tool> | fs:task | fs:plugin-data | ai
min_bot = "1.0.0"
[[commands]]                        # for kind = command (same fields as WZML-X wzml_plugin.yml)
name = "imdb"; aliases = []; access = "authorized"
[config_schema]                     # same types as WZML-X: integer, float, string, boolean, list; min/max/choices
```

### 10.2 Lifecycle (same actions as WZML-X `/plugins`)

| Action | What happens |
|---|---|
| **install** `owner/repo[@ref]`, a `.zip` upload, a URL, or a marketplace entry | Read `plugin.toml` → check `api`, `min_bot`, `platforms`, `requires` → download the `.wasm` → verify its sha256 → show the owner the permissions to approve → store under `data/plugins/<name>/` → record in the `plugins` table, **disabled** |
| **enable / disable** | Recorded in the database; takes effect at `/restart`. Hot reload is allowed later; the design doesn't rule it out. |
| **update** | Re-fetch from the recorded source. Atomic: the old folder is kept until the new one loads. If the new version asks for a permission the owner hasn't granted, it stays disabled until the owner approves it. |
| **uninstall** | Delete `data/plugins/<name>/`, its precompiled cache, its settings and its database rows. **Nothing is left behind.** |
| **marketplace** | `index.json` in the same format as WZML-X's (`repo` or `url`+`sha256`). The official index lives in `rmlx-plugins`; `PLUGIN_INDEXES` adds more. |

Who may do what is the same as WZML-X: install is sudo; enable, disable, update and uninstall are owner only.
Archive limits stay the same: 16 MB compressed, 48 MB unpacked, 512 entries, no symlinks or path traversal.

### 10.3 Host

- **Engine:** wasmtime with the component model, async, epoch interruption (a CPU time budget per call), a memory limit
  per instance, and no WASI ambient authority.
- **Precompiled cache:** at install time and on version change, the plugin is compiled to `data/plugins/<name>/cache.cwasm`.
  Later starts just load the file. If no plugin is enabled, the engine is never created. A `.cwasm` file only loads
  in the wasmtime version and CPU target that made it, so the cache records both and is rebuilt when either changes
  (after a bot update, for example). Loading is the workspace's one `unsafe` call (wasmtime's
  `Component::deserialize_file`, because a forged `.cwasm` is native code); it sits in `plugin-host`, which denies
  `unsafe_code` everywhere else, and runs only after the file's sha256, wasmtime version and target match what the host
  recorded when it wrote it. On any mismatch the plugin is compiled again.
- **WIT:** package `rmlx:plugin@0.3.1`, and a manifest's `api = "0.3"`. While the major is 0 the host takes only its
  own minor; a patch only adds (0.3.1 added `ai`), so plugins built against 0.3.0 still load. The HTTP import is `http.send(request)`, since WIT refuses a function and a record of one name.
- **Limits per plugin:** concurrent calls, response size for bodies returned to the plugin, `kv` size, and log rate.
  A plugin over a limit gets an error; the bot is unaffected.
- **`net:` never reaches private addresses.** After DNS resolution, the host refuses loopback, private, link-local and
  metadata addresses (`127.0.0.0/8`, `10/8`, `172.16/12`, `192.168/16`, `169.254/16`, and the IPv6 equivalents), even
  when the host glob matches, and checks again on every redirect. The local daemons are therefore out of reach.
- **Host functions** (`plugin-api` imports). Every one is checked against the granted permissions:
  - `http.send(req) -> resp`, where the request body or response body can be a **task file handle**. Uploading a
    50 GB file to GoFile streams from disk inside the host; the plugin only describes the request. With
    `follow-redirects` off, a redirect is the response: its status and `Location`, no body, its target never reached.
  - `run.spawn(tool, args, progress: ProgressSpec)`, where the host parses progress, e.g. `Percent`, a regex or a byte
    counter.
  - `http.request` can also send the response body to a **discard sink** and return the byte count and timings. The
    speedtest plugin uses this; the host still moves the bytes.
  - `fs` scoped to the task folder or the plugin's data folder.
  - **Attachments:** when a command replies to media or includes a link, the frontend asks the core to fetch the first
    `max_bytes` the plugin declared (or the whole file) into a temporary file. The plugin receives it as a file handle
    in `Invocation`. mediainfo works this way: it runs the `mediainfo`/`ffprobe` tool on the handle. The plugin never
    sees Telegram.
  - Multi-step commands use buttons and callbacks (WZML-X's pattern). The plugin keeps its state in `kv`.
  - `kv` plugin storage, `config` settings, `log`, `task.progress`/`task.ask` for downloader or uploader plugins.
- **Refusal:** an undeclared host, a private address under a matching glob, a path outside the plugin's folder and an
  undeclared tool each end the call with `plugin_refused`. The user sees "The <name> plugin couldn't answer."
  (`plugin_failed`), the log names the plugin and the rule, and the bot goes on answering.
- **No access to:** the bot token, the database, other plugins, sessions, or arbitrary paths. Fatal errors in a plugin
  become task or command errors; they never stop the bot.

### 10.4 Command plugins and both frontends

A command plugin returns a `Reply`: text in a small markup (`b i u s code pre a blockquote tg-spoiler`; any other tag
shows as text), an optional `pending` text that goes out first and is edited into the answer (or deleted when the
answer is a photo), buttons (callback data
prefixed with the plugin name; a button may instead be a URL button, a `http://`, `https://` or `tg://` link), and
optionally a file or photo. A `Reply.file` must sit inside the plugin's folder (no links out of it) and be at most
50 MiB, or it is refused. Telegram sends it as HTML; the web renders it as
sanitized HTML. **Every plugin command works in both frontends without extra code.**

### 10.5 Contributor experience

- **Official plugins:** `mediainfo` reads the file in-process with revelo (a pure-Rust port of MediaInfoLib), so it
  asks for no `run:` permission and needs no tool on the machine. A replied file is read whole up to 50 MB, else its
  first 5 MiB.
- `cargo generate SilentDemonSD/rmlx-plugin-template` creates a repository with the manifest, a trait skeleton, CI and a local test
  harness that loads the plugin into a mock host.
- Plugin authors depend only on `rmlx-plugin-api`, which is semver-versioned. Breaking changes bump `api`, and the host
  supports the current and previous `api` major versions.

---

## 11. Frontends

### 11.1 Telegram (`frontend-telegram`)

- **Client pool (Vaegram),** in its own crate `telegram` so `tg-transfer` uses the same clients. The binary builds it
  first; the frontend listens on its main bot.
  - main bot
  - optional `USER_SESSION_STRING` (Premium → 4000 MiB)
  - `HELPER_TOKENS` / `HELPER_STRINGS` with optional proxies
  - `STREAM_TOKENS`
  - per-user session pool: encrypted with scrypt + AES-GCM, at most 8, 600 s idle timeout
- **Command router:** commands, aliases and `CMD_SUFFIX` come from one table. Plugin commands are added from the plugin
  registry. A command that clashes with another is refused.
- **Argument parser:** every WZML-X flag → `TaskOptions`, with the same syntax, so WZML-X
  users don't relearn anything.
- **Status messages:**
  - One live message per chat, with pages and buttons laid out as in WZML-X.
  - Re-rendered every `STATUS_UPDATE_INTERVAL`, only for chats that have a live message, so elapsed time and ETA move
    for a queued or stalled task. No change in the rendered text, no edit.
  - Each page is rendered once and shared by every chat that shows it.
  - CPU, RAM and disk come from one background sampler, never measured per render.
- **Menus:** `/usetting`, `/bsetting`, `/plugins`, `/rss`, `/images`, `/category`, `/select`, `/stats` and `/memory` are
  driven by the schema of the settings they edit, so a new setting gets its menu entry without extra UI code.

### 11.2 Web (`frontend-web`)

- **Built with** axum on hyper and assets embedded with `rust-embed`. The pages are one SvelteKit site with Tailwind, in
  TypeScript (`frontend-web/site`); `just web` builds it into `assets/app` and `templates/app.html`, which are committed,
  so `cargo build` needs no Node. The server keeps every address and guard, and puts a page's values in that one file as
  JSON the browser never runs. The video player is its own page, a minijinja template with plain JavaScript.
  It is one listener on `PORT`, started only when `PORT` or `BASE_URL` is set (8080 with only
  `BASE_URL`). The binary binds it before start-up ends, so a taken port stops the bot, and stops it with the other
  frontends before the core (§18.1). The pages show the bot's Telegram name where WZML-X shows "WZML-X".
- **Every route's guard is a table** (`frontend-web/src/router/tests.rs`): public, capability link, login POST,
  session, session with CSRF, owner's daemon UI, selector proof, or an API scope with the least role. A route in the
  source without a row, or one whose guard changes, fails it (§21.12).
- **First release** (parity with WZML-X `web/`):
  - landing page
  - torrent/NZB file selector (Telegram WebApp)
  - authenticated access to the qBittorrent and SABnzbd web UIs
  - stream and download links with range support
  - the `/xstrm` player
  - playlists and merge
  - tracks and subtitles (WebVTT through ffmpeg)
  - posters (the `-t` link or the file's thumbnail, as WZML-X)
  - `.m3u` playlists
- **Auth** (fixing WZML-X's weaknesses):
  - Telegram WebApp pages check the signed `initData` against the bot token. This replaces the guessable 4-digit PIN.
  - Browser login uses a one-time link from the bot or the Telegram Login Widget, or `WEB_ACCESS_PASSWORD` (kept
    from WZML-X, §21.9). The session is kept on the server (§21.9).
  - Stream links carry 128-bit tokens.
  - The daemon UIs are reached through the bot, by the owner only, when `DAEMON_WEB_UI` is on (§21.9). Daemons are
    never exposed directly.
- **HTTP API** (`/api/v1`, JSON, the same operations as the core): submit, list, cancel, answer a prompt, read and write
  settings, plugins, plus `/api/v1/events` over WebSocket.
  - The web pages above use it, and it is the base for the full dashboard after parity (§13).
  - API tokens are per user and can be revoked.
- **The stream server runs in the main process.** WZML-X used a separate aiohttp server proxied by FastAPI; here,
  `stream_media` range reads come straight through the `tg-transfer` provider's client pool.

---

## 12. Performance design

| Path | Design | Target to verify |
|---|---|---|
| Telegram upload/download | Several 512 KiB parts in flight per file (`upload_connections`/`download_connections`); helper clients add more connections; flood waits retried per part | Saturate the link on a 1 Gbit VPS with one bot + one helper |
| Split > limit | Byte-range uploads from the original file, no part files | 0 extra bytes written |
| Plugins | Control calls only; bytes go through host functions | Plugin overhead per task < 1 ms |
| Status | Event-driven, merged, rendered per page | Idle CPU ≈ 0 |
| External daemons | Lazy start, idle stop, one batched poll per daemon per tick (aria2 multicall, qBittorrent `torrents/info` once), aria2 push notifications | RPC calls scale with daemons, not tasks |
| Settings | In memory, ArcSwap | 0 DB reads on hot paths |
| Database | Hot paths read the SQLite hot copy; MongoDB only on writes and at startup | 0 MongoDB round trips per request |
| Memory | Bounded buffers everywhere; fixed per-task working memory | Idle RSS < 40 MB with no plugins and no daemons; RSS doesn't grow with file size |

**Build:** release profile with `lto = "fat"`, `codegen-units = 1`, `strip = true`, and **panic = unwind**. Unwinding
lets a panic in a built-in provider be caught at its task boundary (`JoinHandle` → `TaskFailed`) instead of killing the
bot, which the anti-goals require. A `small` profile uses `opt-level = "s"` and `panic = "abort"`, trading that safety
for size. Linux builds use musl for a static binary. *Architect's call.*

**Profile-guided optimization** (`cargo-pgo`) is applied to the release binary if the Phase 10 numbers show a gain.
The profile comes from the system tests, which already run every engine and step. RMLX is
mostly waiting on the network and the disk, so the gain may be small; it is measured, not assumed.

**Lazy by default.** Nothing is started, connected or loaded until a task or a user needs it, and it is released
when idle. This is where most of the saving over WZML-X comes from: WZML-X starts aria2, qBittorrent, SABnzbd and
JDownloader at boot and keeps them running whether or not anyone uses them.

| Part | Starts | Stops |
|---|---|---|
| aria2, qBittorrent, SABnzbd, JDownloader, `rclone serve` | First task that needs it (§8.9) | After `DAEMON_IDLE_STOP` minutes with no task. A daemon that is seeding stays up |
| ffmpeg, yt-dlp, 7z, HatchZip, rclone transfers | Per call | When the call ends |
| MEGA SDK instance (§9.1) | First MEGA task for that login | When its last task ends |
| wasmtime engine and plugin instances (§10.3) | First call to an enabled plugin | Instance dropped after the call; the engine is never created with no plugin enabled |
| Per-user Telegram sessions (§11.1) | First task that needs the user's session | After 600 s idle |
| MongoDB connections (§8.8) | First write | Pool shrinks to zero when idle |
| RSS scheduler | First feed added | Last feed removed |
| AI client and conversations (§20) | First AI request | Conversation dropped after 30 min idle |
| Web frontend | Startup, only when `BASE_URL` or `PORT` is set | — |

The cost is a delay on the first task after an idle period, while the daemon starts. JDownloader (Java) is the
slow one. `DAEMON_IDLE_STOP = 0` keeps daemons running for owners who prefer that.

**Runtime:** tokio multi-thread runtime by default; `RUNTIME_THREADS = 1` gives a current-thread runtime for 1-core
servers.

**Deliberately left out until measurements call for them:**

- `io_uring`
- a custom memory allocator. musl's allocator is known to be slow under a multi-thread runtime. Phase 1H (W1)
  measured it against `mimalloc` (`performance.md`), and **the system allocator stays**. *Architect's call.*
  - `mimalloc` wasn't clearly faster. It won three of five rounds of eight parallel 1 GiB downloads, by about 9 % on
    the median wall time, and lost at 256 MiB. Load from other builds on the shared test host swung one build's CPU
    time by 2.3×.
  - It costs memory every time. Idle RSS rose from 13.4 to 29.4 MB, still under the target. Peak RSS rose from
    about 28 to about 120 MB per process, near 100 MB even for small files.
  - Measure again on a quiet host if a profile shows `malloc` as hot.
- a WASM interpreter for tiny builds

---

## 13. After parity (designed for, not built in the first release)

- **The full web dashboard:** everything the Telegram bot can do, in the browser. The HTTP API and the events already
  support it.
- **Web-only mode:** running without `BOT_TOKEN`, with users created and signed in through the web. Nothing is keyed
  on Telegram ids (§8.6), so it needs no data migration.
- **AI** (§20), built in Phase 11.
- **Remote workers:** an `Executor` that runs tasks on other machines (§8.3). This also needs cross-instance
  invalidation of the hot copy (§5.4).
- **Providers the owner has named:** uTorrent, WinRAR, more archivers.
- Hot plugin reload without restart.
- Pipe mode for a direct link with no processing: download → bounded buffer → upload with no disk writes, falling
  back to disk when the upload fails.
- Pulling tool packs at runtime for machines without Docker (OCI images through `oci-client`).
- MSI/DMG installers through `cargo-dist`, once there's code signing.

---

## 14. Deployment

### 14.1 Linux

The release archive holds one static musl binary and a run script. The Docker image `mysterysd/rmlx` is the same binary
on Alpine with one folder per tool in `/opt/wz`. Its Dockerfiles, pins and checks live in the private Docker
repository, which builds it from the signed release archive, so nothing is compiled twice. This repository holds only
`compose.yml`.

The base stays Alpine (musl) for every build, `mega` included: the Phase 1H spike linked the MEGA SDK statically
on musl (§9.1).

- **Base and tool images are pinned by digest** in the released Dockerfile.
- **The bot runs as a non-root user.** Compose also sets `read_only: true` (only `/rmlx` and a tmpfs
  `/tmp` are writable), `cap_drop: [ALL]` and `security_opt: [no-new-privileges:true]`.
- **Compose sets `init: true`.** RMLX is PID 1 in the container, and orphaned grandchildren (an ffmpeg started by
  yt-dlp, for example) would otherwise stay as zombies.
- **`rmlx health`** exits 0 when the runtime answers and the store is readable. It doesn't need the web frontend:
  every 10 s the bot pings its store (MongoDB too, when in use) and writes the time to `data/health`, and the command
  fails when that time is missing or more than 30 s old.
- **Each tool image** is `FROM scratch` and contains only `/opt/wz/<tool>/{bin,lib,tool.toml}`. Binaries are static, or
  find their own libraries relative to themselves (`$ORIGIN/../lib`). Images are multi-arch (amd64, arm64). Recipes are
  in a private repository.
- **Compose:** one `compose.yml`, one folder per bot, with an optional cloudflared tunnel (it sets `BASE_URL` as WZML-X's
  tunnel monitor does), an optional gluetun VPN and an optional `mongod` with a capped cache, as commented blocks.
- **Updates:** pull the new image tag. `/restart` exits with code 3 and Docker restarts the container.

### 14.2 Windows and macOS

- A release `.zip` / `.tar.gz` containing the `rmlx` binary and `config_sample.toml`.
- Tools go in `[tools]` in config or on `PATH`.
- **Self-update:** `/restart update` downloads the new release for the bot's OS and CPU, checks its signature, swaps
  the binary (the old one is kept as `.bak`), and restarts. A sha256 from the same download only proves the file
  arrived whole, not who made it, so releases are signed (minisign) and the public key is compiled into the binary.
  A release older than the running one is refused, so a signed but vulnerable old version can't be pushed back.

### 14.3 CI

Releases produce:

- binaries for x86_64/aarch64 Linux (musl), x86_64 Windows (MSVC) and x86_64/aarch64 macOS
- the `rmlx` image, built from the signed Linux archive
- `plugin-api`, `engine` with the four crates it needs, and `mega-rs` published to crates.io
- a signature and a GitHub build-provenance attestation for every artifact

---

## 15. Migrating from WZML-X

A WZML-X owner switches by starting RMLX with the same `BOT_TOKEN`, `OWNER_ID` and `DATABASE_URL`. Users keep their access,
settings, files, RSS feeds and stream links, and type the same commands. Nobody logs in again. *Agreed with the owner.*

### 15.1 How it runs

- **Automatic on first start.** If RMLX's database (`rmlx`) has nothing for this bot and WZML-X's database (`wzmlx`)
  does, RMLX imports it before the frontends start.
- **Finding the bot's data:**
  - WZML-X v3 keys every collection by a partition id: `p_` + the first 24 hex digits of
    `sha256("wzmlx_v3_db_partition_salt" + bot_id)`.
  - Older versions key by the bot id itself.
  - RMLX tries the partition id first, then the bot id.
- **WZML-X's data is only read, never changed.** Rolling back means starting WZML-X again. Changes made while running
  RMLX don't flow back.
- **All or nothing.** The import writes a completion marker last. If it stops partway, the next start discards the
  partial import and runs it again.
- **`rmlx migrate --dry-run`** prints the report without writing anything, so an owner can check before switching.
  `rmlx migrate --force` imports again over RMLX's data.
- **Report:** sent to the owner's PM and written to the log. It gives counts per collection, every value that was
  converted, and every value that couldn't be mapped. **Nothing is dropped silently:** what has no RMLX home yet is kept
  in a `legacy` collection, per WZML-X document exactly its unmapped keys (`<source>/<id>`, canonical Extended JSON),
  and listed in the report with the phase that maps it. A key not imported on purpose is listed with its reason.
- **Adoption at every start:** keys in `legacy` that a later phase has since declared are applied and removed, so a
  phase that declares a setting gets its import without `rmlx migrate --force`.
- **Only runtime changes become overrides.** WZML-X saves every key into `settings.config`, so a value becomes an
  override only when it differs from what RMLX resolves without one (`config.toml`, else the default); a later edit of
  `config.toml` still wins, as in WZML-X.
- The report goes to the log and to `data/migrate-report.txt`, which the next start sends to the owner's PM and then
  deletes.

### 15.2 What maps to what

`<part>` is the partition id or bot id from §15.1.

| WZML-X (`wzmlx`) | RMLX |
|---|---|
| `settings.deployConfig` | `config.toml` is written from it when none exists. Key names are the same. `locked` keys (§21.3) are left out: the owner sets `OWNER_ID` beside `BOT_TOKEN` and `DATABASE_URL`, as WZML-X also requires. |
| `settings.config` | Runtime overrides. Deprecated keys are converted the way WZML-X's `Deprecations` does (`LEECH_DUMP_CHAT` → `LEECH_LOG_CHAT`). |
| `settings.aria2c`, `settings.qbittorrent` | aria2 and qBittorrent options, unchanged |
| `settings.nzb` (`SABnzbd.ini`) | Its servers become `USENET_SERVERS` and its allowed `[misc]` keys `SABNZBD_OPTIONS`; the rest is dropped and named in the report |
| `settings.files` (`token.pickle`, `rclone.conf`, `accounts.zip`, `list_drives.txt`, `cookies.txt`, `.netrc`, `shorteners.txt`, …; `.` is stored as `__` in the keys) | Stored files with the same names. `config.py` is skipped; `deployConfig` already holds it. |
| `users.<part>`, positive `_id` (a person) | A user plus the identity `telegram:<id>`. `SUDO`, `AUTH` and `BLACKLIST` become roles. `VERIFY_TOKEN` and `VERIFY_TIME` are kept, so verified users stay verified. Every setting (`LEECH_PREFIX`, `RCLONE_PATH`, `YT_DLP_OPTIONS`, …) maps to the user setting with the same name. |
| `users.<part>`, negative `_id` (a chat) | A `ChatRef`. `AUTH` becomes an authorized chat; with `thread_ids`, its topics only (WZML-X also lets in messages outside any topic there, but RMLX's record for a whole chat would let in every topic). |
| A user's `THUMBNAIL`, `RCLONE_CONFIG`, `TOKEN_PICKLE`, `USER_COOKIE_FILE` | That user's stored files |
| A user's `USER_SESSION` | Kept byte for byte in `legacy` until Phase 6's vault reads it. RMLX reads the same sealed format: scrypt (N = 2^15, r = 8, p = 1), then AES-256-GCM with AAD `wzmlx.usess.v1:<user id>`. The user's passphrase still unlocks it. |
| `rss.<part>` | RSS feeds: last item, filters, paused state. Kept whole in `legacy` until Phase 8's RSS maps them. |
| `tasks.<part>` | Unfinished tasks. As WZML-X does after a restart, their chats are told which tasks didn't finish. |
| `streams.<part>`, `playlists.<part>` | Imported with **the same tokens**, so every stream, `/xstrm` and playlist link already shared keeps working until it expires. New links get 128-bit tokens. Kept whole in `legacy` until Phase 9's streams map them. |
| `plugins.<part>` | Not imported: WZML-X plugins are Python. The report lists each one and, when the official index has a plugin with the same name, the line that installs it. |
| `pm_users.<part>` | `pm_users` |

### 15.3 What else carries over

- Commands, aliases, `CMD_SUFFIX`, every flag, config key names, menu layout and languages (en, bn) are already
  required to match (§8.7, §8.10, §11.1).
- An imported bot sets `DEFAULT_TORRENT_ENGINE` and `DEFAULT_DIRECT_ENGINE` to `aria2`, so downloads behave exactly as
  before. A new install keeps `builtin`.
- `USER_SESSION_STRING`, `HELPER_STRINGS` and per-user sessions are Pyrogram v2 string sessions. **Vaegram must read
  Pyrogram v2 strings as they are.**
- `token.pickle` is a pickled Python object. RMLX reads the fields it needs (token, refresh token, client id and secret,
  token URI, scopes) with `serde-pickle`. A file it can't read is kept and listed in the report, and its owner logs in
  to Google Drive again. This is the only case where someone may have to log in again.

### 15.4 What users will notice

These follow from §3, §16 and §21 and are listed in the report and the release notes:

- `WEB_ACCESS_PASSWORD` signs in the owner only; other users get a one-time link with `/weblogin`.
- File selection opens a Telegram WebApp instead of asking for a 4-digit PIN.
- `/shell` is owner-only and needs `ENABLE_SHELL = true`. `/exec`, `/aexec` and `/clearlocals` are gone.
- `/log` sends a file instead of a paste link.
- The qBittorrent and SABnzbd web UIs are owner-only and off until `DAEMON_WEB_UI` is set.
- Plugins have to be installed again from the RMLX index.

### 15.5 How it is proven

- **Fixture tests in CI:** **synthetic** WZML-X databases, one in the partitioned layout and one in the older bot-id
  layout, are imported. A script builds them from WZML-X's own write paths. Real dumps never go into a public
  repository, even anonymized: ids, chat names and paths are easy to miss. Every key must be mapped or listed as unmapped, so a new WZML-X key fails the test until
  it is handled.
- **Before release:** migrate a live WZML-X bot that has real users, then check a sudo user, an authorized topic, a
  blacklisted user, a user with a thumbnail, rclone config and user session, an RSS feed, and an old stream link.

---

## 16. Security (WZML-X issues not carried over)

| WZML-X | RMLX |
|---|---|
| aria2 RPC on all interfaces, no secret | `127.0.0.1`, random port and secret, started by the supervisor |
| 4-digit PIN anyone can compute for file selection | Telegram WebApp `initData` signature, or a session cookie |
| ~40-bit stream tokens | 128-bit |
| Telemetry posts logs to public Telegraph by default | Off by default (`ENABLE_TELEMETRY`); when on, a panic or an `ERROR` event sends the owner's PM the version, the error and a backtrace, with the last 20 log lines (secrets already `***`) as a file; one report per error kind and target per 300 s, never re-entrant |
| Plugins have full access | WASM sandbox with permissions the owner approves |
| Unpinned `git reset --hard` on every boot | Versioned releases and images, signature verified |
| `/log` pastes to a public pastebin with a blocking call | Sent as a file to the requester; a paste service is optional and async |
| Sudo users get `/shell` | `/shell` is owner-only and needs `ENABLE_SHELL = true` |

**Rules beyond WZML-X's issues:**

- **Links to private addresses are refused** for everyone but the owner (the same address list as §10.3), so a user
  can't make the bot fetch from its own daemons or a cloud metadata service. `ALLOW_PRIVATE_URLS` turns this off.
  - **One guarded HTTP client.** Every request made for a user (downloads, resolvers, RSS feeds, plugin installs,
    thumbnails and posters) is built by one constructor in the `net` crate (ADR 0002). It connects to the address it checked, so a DNS
    name can't change between the check and the connection, and it checks again on every redirect.
  - **Schemes are an allowlist:** `http`, `https`, `ftp`, `magnet`, and the ones a provider declares (`mega`, `t.me`).
    `file:` and everything else are refused before any tool sees the link.
- **Secrets are a type.** Tokens, passwords, session strings and API keys are held in a `Secret` wrapper that prints
  as `***`. They can't reach a log, an error message, a crash report or `/log` by accident.
- **Web:** cookies are `HttpOnly`, `Secure` and `SameSite=Lax`; state-changing requests check a CSRF token; login
  and `WEB_ACCESS_PASSWORD` attempts are rate-limited per address.
- **The container runs as a non-root user** (§14.1).
- **Vulnerability reports** go through GitHub private reporting (`SECURITY.md`), never a public issue.

---

## 17. Left to the builder

- The Rust names, module layout and error types inside each crate.
- The exact WIT shapes, as long as §9 and §10.3 hold.
- The status message and menu wording and layout; matching WZML-X's look is the default.
- Choice of supporting crates where none is named here. Prefer one already in the tree. Approved defaults: `reqwest`
  (rustls), `axum`, `minijinja`, `mongodb`, `rusqlite`, `wasmtime`, `librqbit`, `zip`, `sevenz-rust2`, `tar`, `flate2`, `xz2`,
  `zstd`, `image`, `infer`, `sysinfo`, `feed-rs`, `scraper`, `yup-oauth2`, `jiff`, `arc-swap`, `wreq` (for
  scrapers that need browser fingerprints).
- Values for timeouts, backoffs and tick lengths not given here. WZML-X's are the default.

---

## 18. Production and long-term rules

### 18.1 Start, stop and crash

- **Shutdown** (SIGTERM, Ctrl-C, `/restart`), in order:
  1. stop taking new tasks
  2. cancel running tasks and write them to `tasks`
  3. send the restart notice
  4. stop the daemons
  5. close the store

  The whole sequence has a 20 s limit, after which the process exits anyway. Compose sets `stop_grace_period: 30s`.
- **Startup cleans up after a crash:** `downloads/<task-id>/` folders with no live task are deleted, leftover daemons
  from the previous run are killed (their pids are recorded under `data/run/`), and unfinished tasks are reported.
- **A panic in a task** fails that task only (§12). A panic anywhere else is logged with a backtrace and exits with a
  non-zero code, so Docker restarts the bot.

### 18.2 Data that outlives a version

- **Schema versions.** The hot copy uses SQLite's `user_version`; MongoDB has a `meta.schema` document. Migrations
  only go forward and run at startup, each in a transaction where the database allows it.
- **A binary refuses to start on a schema newer than it knows,** and says which version to run. It never guesses.
- **Rollback** across a schema change means restoring a backup, and the release notes of any release with a migration
  say so.

### 18.3 What stays stable

RMLX follows semantic versioning. Within one major version these don't break:

- config key names and meanings
- commands and flags
- `/api/v1`
- `plugin-api` (its own version; the host supports the current and previous major, §10.5)
- the database (migrated forward automatically)

Anything to be removed is first deprecated for at least one minor release: it still works, logs a warning at startup,
and is listed in the changelog. Rust APIs inside the workspace crates are not stable; only `plugin-api` and `plugin-template`,
the authors' test host, are published.

### 18.4 Logs and health

- **Logging** uses `tracing`. Every line from a task carries its task id, provider and step. The log file under
  `data/logs/` rotates by size with a fixed number of files, so it can't fill the disk. `LOG_LEVEL` is a runtime setting.
- **No metrics server in release 1.** `/stats` and `rmlx health` (§14.1) cover it. A `/metrics` endpoint is a small
  addition to `frontend-web` if someone needs it later.

### 18.5 Supply chain

- `Cargo.lock` is committed, and release builds use `--locked`.
- `cargo-deny` checks security advisories, duplicate versions and crate sources on every pull request.
- GitHub Actions are pinned by commit SHA and run with read-only permissions unless a job needs more.
- A new dependency needs a line in the pull request saying why.
- Plugins: the marketplace index pins a sha256 per version, and a plugin can't gain a permission without the owner
  (§10.2).

---

## 19. Decision review

Every decision in this document was re-checked for an open-source project that runs in production for years.

### 19.1 Verdicts

| Decision | Verdict | What changed |
|---|---|---|
| WASM component plugins (§5.1) | Keep | Cache tied to wasmtime version and target; per-plugin limits; private addresses blocked; re-approval when permissions grow (§10) |
| Traits for calls, one broadcast channel (§5.2) | Keep | Nothing |
| One micro image per tool (§5.3) | Keep the layout | Private recipes are an open decision (§19.2); public dev image from distribution packages (§4) |
| SQLite hot copy, optional MongoDB (§5.4) | Keep | Schema versions and forward-only migrations (§18.2) |
| Core split into `types`/`engine`/`store`/`tools` (§7) | Keep | Nothing |
| Task model, open `Source`/`Destination` (§8.1) | Keep | Crash cleanup of task folders (§18.1) |
| Queue, pipeline, `Executor` seam (§8.2, §8.3) | Keep | Nothing |
| Prompts and events (§8.4, §8.5) | Keep | Nothing |
| Internal `UserId`, `Actor` on every call (§8.6) | Keep | Nothing |
| Settings in ArcSwap, WZML-X key names (§8.7) | Keep | `Secret` type (§16); deprecation rule (§18.3) |
| Tool registry and supervisor (§8.9) | Keep | Pid records for crash cleanup (§18.1); `init: true` (§14.1) |
| AI (§8.11, §20) | **Changed** | Designed in full as a native part of RMLX; built in Phase 11; seams go in during Phase 1 |
| Small `#[async_trait]` provider traits (§9) | Keep | Shared contract tests per trait |
| Telegram frontend (§11.1) | Keep | Rendering goes through one typed value so it can be tested |
| Web frontend and auth (§11.2) | Keep | CSRF, cookie flags, login rate limit (§16) |
| `panic = unwind`, musl, fat LTO (§12) | Keep | Allocator measured in Phase 1H: the system one stays; PGO measured in Phase 10; lazy-by-default table |
| Pipe mode (§12) | **Move to §13** | It is a new feature, and a failed upload means downloading again |
| Linux in Docker only (§4, §14.1) | Keep as the supported path | Non-root, digest pins, health check |
| Self-update with sha256 (§14.2) | **Changed** | Signed releases; sha256 alone doesn't prove the author |
| Migration from WZML-X (§15) | Keep | Synthetic fixtures, not anonymized real dumps |
| Security table (§16) | Keep | Five more rules added; one guarded HTTP client and a scheme allowlist |
| Security model (§21) | Keep | Second pass: `locked` settings, `rclone.conf` checks, child confinement details, one-time link and AI auto-run fixes, five more entries in §21.13 |
| Approved crates (§17) | Keep | Nothing |
| MEGA through the `mega` crate or MEGAcmd | **Changed** | Official SDK called in process through the public `mega-rs` binding; cargo feature `mega` (§9.1) |
| rar through the `unrar` crate (§9) | **Changed** | rar is extracted by the 7z tool, as in WZML-X. The crate put a C++ parser of untrusted files inside the bot's process, outside the confinement in §21.6. *Architect's call.* |
| Licensing | **Changed** | Settled before the first outside contribution or public push, not left until going public (§19.2) |
| Long-lived branch per phase | **Changed** | Short branches into `main` |
| Web-only mode in release 1 | **Moved to §13** | §8.6 already required `BOT_TOKEN`; `WEB_ACCESS_PASSWORD` signs in the owner only |
| One large Phase 1 | **Changed** | Hardening split into Phase 1H, which runs beside Phases 2–5 |
| Full CI and tooling from Phase 0 | **Changed** | Phase 0 sets up the minimum; each other tool is added when its trigger arrives |

### 19.2 Settled before the first outside contribution or public push

None of these blocks solo development, and nothing in CI checks them. They must be decided before anyone else
contributes code or the repository goes public, whichever comes first.

1. **Project license: AGPL-3.0-only** (settled 2026-12-28), for RMLX, `mega-rs` and the official plugins: WZML-X is
   AGPL-3.0 and RMLX ports its behaviour and scrapers.
2. **Tool-image recipes.** Images of GPL tools (aria2, qBittorrent, ffmpeg) built from private recipes conflict with
   the GPL's source-offer terms (§4).
3. **`plugin-api`, `plugin-template` and template license: MIT or Apache-2.0** (settled 2026-12-29), so a plugin may carry
   any license.
4. **Contributor terms** (sign-off or a CLA). They can't be applied to code merged before them.

---

## 20. AI

AI is a native part of RMLX: its own crate, generated from the same operation schema as the menus and the HTTP API,
and usable from both frontends. It is built in Phase 11.

### 20.1 Shape

- **The `ai` crate, behind the cargo feature `ai`.** Nothing is constructed until `AI_PROVIDER` is set and someone
  makes the first AI request. No model runs in the process; every call is HTTP through the client the bot already
  has. With AI unused, it costs no memory and no CPU.
- **It sits beside the frontends, not inside the providers.** A frontend hands it text; it calls `engine` as the
  user's `Actor` and returns a `Reply` (§10.4), which Telegram and the web already know how to show.
- **AI is never on a hot path.** Transfers, the queue and status rendering never wait for a model.
- **If the model is unreachable, the bot behaves as if AI were off.** A task never fails because an `Advisor`
  couldn't get an answer.

### 20.2 The `Llm` trait

```rust
#[async_trait]
pub trait Llm: Send + Sync {
    fn caps(&self) -> LlmCaps;                              // tools, structured output, prompt caching, context size
    async fn turn(&self, req: Turn) -> Result<TurnStream>;  // text, tool calls, opaque blocks, usage, stop reason
    async fn json(&self, req: Turn, schema: &Value) -> Result<Value>;  // a structured answer, checked
}

pub struct Turn {
    pub system: Arc<[Block]>,      // stable: instructions and help text
    pub tools: Arc<[ToolDef]>,     // stable: sorted, generated from the operation schema
    pub history: Arc<[Message]>,   // append-only
    pub context: Option<String>,   // per request: the time, the user's live tasks and prompts
    pub effort: Effort,            // Low | Medium | High
    pub max_output: u32,
    pub model: ModelRole,          // Main (AI_MODEL) | Fast (AI_FAST_MODEL)
}
```

**Providers:**

| Provider | Talks to | Use |
|---|---|---|
| `claude` (default) | Anthropic Messages API, `POST /v1/messages`, over plain HTTP (there is no official Rust SDK) | The supported path |
| `openai-compat` | Any server with the Chat Completions API | Other vendors and local models (Ollama, llama.cpp). Claude is never called through it |

**Models** are config, never written anywhere else in the code:

- `AI_MODEL`, default `claude-opus-5-5`: conversations and multi-step requests.
- `AI_FAST_MODEL`, default `claude-haiku-5-5`: one-shot jobs (file names, captions, classification, explaining an error).

**The trait is shaped by what current models accept,** so it never promises something a provider rejects:

- **No sampling knobs.** There is no temperature or top-p. Depth is `Effort`: `Low` for one-shot jobs and chat,
  `Medium` for multi-step requests.
- **No forced tool choice.** Tools are offered with strict schemas and the model decides. When a job needs a JSON
  answer (a file name, a category), it uses structured output instead of a forced tool call.
- **History is append-only.** Nothing already sent is edited or removed. Provider-specific blocks, such as the
  model's reasoning, are stored as opaque data and sent back unchanged.
- **The results of tool calls made in one turn go back together** in one message, including failed ones, marked
  as errors.
- **Every turn is streamed.** Tool inputs are checked against their schema before anything runs.
- **Stop reasons are handled before tools run:** a refusal or a length cut-off ends the turn with a plain message
  to the user, not a half-executed tool call.
- **Prompt caching is designed in.** The request is ordered tools → system → history, and a cache only holds while
  the start of the request is byte-identical. So the tool list is sorted and the instructions and help text are
  fixed, and anything that changes (the time, the user's current tasks) is added as the newest message, after the
  cached part.

### 20.3 Tools from the operation schema

- **A fixed table, read from the schema.** Each exposed operation has one row in `engine`'s tool table (§8.11): its
  `OpSpec` gives the role and the effect, the row its English description, its JSON schema and the API token scope
  an MCP client needs. Exposed: `list_tasks`, `search`, `get_user_setting`, `submit` (`{link, args}`, the `/mirror`
  flag string), `answer` (a choice or file selection of one's own task), `cancel`, `set_user_setting`; for Sudo
  `force_start`, `get_bot_setting`, `set_bot_setting`, `cancel_all`. Never a tool: roles, sessions, tokens, plugins,
  the host, the owner's cloud storage, web fetch. A tool never takes or returns a secret; outputs are view structs.
- **Filtered by role.** A user is only offered the tools their `Actor` may call, so the model can't even ask for
  the rest.
- **Run through the same door as everything else.** A tool call is validated, then passed to `engine` with the
  user's `Actor`, which checks it again (§8.6).
- **The effect decides whether to ask first:**

  | Effect | Examples | What happens |
  |---|---|---|
  | `Read` | list tasks, show a setting, search | Runs |
  | `Write` | start a task, add an RSS feed | A confirmation card, unless the user switched on `AI_AUTO_RUN` for tasks. Auto-run covers only the first step, which comes from the user's own words. Once a tool result is in the conversation, every `Write` gets a card (§20.8) |
  | `Destructive` | cancel all, delete from Drive, remove a user; any settings change | Always a confirmation card; a settings change is shown as a before/after diff |

- **The confirmation card is a user-owned `Prompt`** (§8.4), built by the core from the validated input, never from
  the model's words: a `submit` card shows `/mirror <link> <flags>`, a settings card the old and new value. The rule
  lives in `Core::call`, so no surface has its own copy; `/mcp` never auto-runs.

### 20.4 The agent loop

RMLX owns the loop, because every tool runs inside the bot with the user's rights and may need a confirmation:

1. Send the turn.
2. Run the tool calls it asks for, in parallel where they are independent.
3. Send all the results back.
4. Repeat until the model answers without a tool call.

- **Limits:** 8 steps per request, 120 s of wall clock (a card's wait not counted, up to 10 minutes in all), the
  user's token budget, and shutdown. Hitting one ends the request with a message that says which. One request per
  user at a time.
- **Conversations** are kept per chat and user, so a group's members never share one; in memory only, at most 40
  messages, a 30-minute idle timeout and 1000 conversations, the oldest dropped first. When one reaches its maximum,
  the next message starts a new one; a change of provider, model or key does too. Nothing is written to the database.

### 20.5 Where it shows up

| Place | What the user gets |
|---|---|
| Input: `/ask <text>` (WZML-X's `/ai` stays `/addimage`'s alias), plain text in the bot's PM when `AI_CHAT` is on, a box in the web UI | "Get this in 720p, zip it, send it to my drive" becomes a `TaskSpec`. No flags to learn |
| Prompts (§8.4) | The `answer` tool: a suggested answer (which torrent files, which quality) that the user confirms |
| Pipeline (`Advisor`) | Clean file names, with `AI_CLEAN_NAMES`. Uses the fast model. Captions follow the new name through WZML-X's `{filename}`; the model writes none |
| Failure | A "Why?" button under the failure message: pressed by the task's owner, the fast model explains the cause and the fix. No automatic explanation and no retry button |
| Settings | "Send my uploads as documents with a prefix" becomes a settings change, shown as a diff to confirm |
| RSS and search | A filter written in plain language; ranked results |
| Help | Answers "how do I…" from the bot's own help text, which is part of the cached instructions. No vector database |

Replies are in the user's language (§8.10).

### 20.6 Agents outside the bot

`frontend-web` serves an MCP endpoint (`/mcp`) over the same tool door, authenticated with a per-user API token
(§11.2), never a cookie. Any agent that speaks MCP can then drive the bot with exactly that user's rights, filtered
again by the token's scope, and the same confirmation rules.

- **Protocol:** revision `2026-07-28`, Streamable HTTP, one JSON answer per `POST`, no sessions; an older client's
  `2025-11-25` `initialize` is answered too.
- **Off by default** (`ENABLE_MCP`, owner).
- **Cards go to the user's Telegram PM** and the call waits on them; MCP's own elicitation isn't used, since the
  agent's client could answer it.

### 20.7 Plugins

A command plugin with the `ai` permission gets `ai.complete(prompt, schema?)`, an additive interface at WIT
`rmlx:plugin@0.3.1` (plugins built against `0.3.0` still load). It uses the bot's fast model with no tools, caps the
prompt at 32 KiB and the answer at 16 KiB, and counts against the budget of the user who ran the command, also when
the host gives up on a slow answer. The plugin never sees the API key. Its replies are shown as the AI's own are
(§21.8): mentions, `tg:` links and commands defused, no link preview.

### 20.8 Safety, privacy and cost

- **Rights.** The AI acts as the user's `Actor` and can never do more than that user (§20.3).
- **Untrusted text never becomes instructions.** File names, torrent names, RSS items, page text and plugin output
  reach the model only as tool results. Whatever such text says, a tool call still has to pass the `Actor` check
  and the confirmation rule. That check is the defence against prompt injection; the wording of the prompt is not.
  `AI_AUTO_RUN` stops applying as soon as a tool result is in the conversation. Otherwise a torrent name could tell
  the model to start a task whose link carries the user's data to someone else's server.
- **What leaves the machine:** the user's message and tool results (task names, file names, links, settings that
  aren't secret). File contents are never sent, and `Secret` values can't be (§16).
- **Two switches.** The owner turns AI on for the bot; each user turns it on for themselves in `/usetting`.
- **Budgets.** A daily token budget per user (`AI_USER_DAILY_TOKENS`) and one for the whole bot. A request over
  budget is refused with a message.
- **A user can bring their own API key,** stored as a `Secret`. Their usage then isn't on the owner's bill. The
  endpoint stays the owner's setting: a user-chosen address would let them point the bot at any server.
- **The fast model does the cheap jobs,** and the cached prefix (§20.2) means the tool list and help text are paid
  for in full only once per cache lifetime.

### 20.9 Tests

- **A scripted fake `Llm`** drives the agent loop in unit and integration tests: steps, limits, confirmations,
  refusals, a failing tool.
- **Each provider passes the `Llm` contract suite** against recorded HTTP exchanges, so CI never calls a real model.
- **Intent evals:** `tests/ai/*.toml` pairs a plain-language request with the `TaskSpec` or settings change it
  should produce. They run against the real model on demand and before a release, with a fixed budget, and report a
  score. A drop in the score blocks the AI part of a release.

---

## 21. Security model

§16 lists the WZML-X problems that aren't carried over. This section is the full model: who may do what, how every
entry point proves who is calling, and the gaps found by reading both the design and the WZML-X source. *Agreed
with the owner.*

No design can promise zero flaws. What this one promises is that every rule below is enforced in one place and has
a test that fails when the rule is broken (§21.12).

### 21.1 Principles

- **Deny by default.** An operation with no rule is refused. A caller with no role can do nothing except `/start`
  and `/login`, and neither grants a role. Their core calls (`identify`, `remember_pm`, `set_verified`) take no
  `Actor`: they record what the frontend proved, a first contact, a redeemed single-use token, a correct
  `LOGIN_PASS`, which only skips the verify token. Whether `/start` also greets is an ordinary role check that grants
  nothing. Every other command and button passes the door before its handler runs, so a caller without the role
  gets the refusal and nothing else.
- **One enforcement point.** Every operation goes through `engine` with an `Actor`. Frontends, the HTTP API, the
  MCP endpoint, plugins and the AI all use that same door and can't skip it.
- **The role is looked up on every call.** It is never stored in a cookie, a token or a button. Removing a role or
  blacklisting someone takes effect on their next request, on every surface.
  A user's stored `YT_DLP_OPTIONS` and `RCLONE_FLAGS` are checked against their role again at submit (§21.5).
- **Scheduled work runs as its owner.** An RSS task is submitted with the `Actor` of the user who owns the feed,
  looked up when it fires, so a user who lost access stops getting tasks.
- **Borrowed authority is the main risk.** The bot holds powerful things that belong to the owner (a user session,
  cloud credentials, daemons). A rule is needed wherever a user's request would be carried out with them (§21.4).

### 21.2 Roles

| Role | Who | Comes from |
|---|---|---|
| `Owner` | One person | `OWNER_ID` in config only. It can't be changed at runtime, by anyone |
| `Sudo` | Trusted helpers | `SUDO_USERS` in config, plus those the owner adds |
| `User` | People allowed to use the bot | Authorized users, and members of authorized chats and topics |
| none | Everyone else | — |

- **Only the owner grants and removes `Sudo`.** In WZML-X a sudo user can add another sudo user; RMLX doesn't
  allow it.
- **A sudo user can't act on the owner or on another sudo user:** not blacklist, not remove, not cancel their tasks.
- **A `User` only changes their own** tasks, settings, files, RSS feeds, sessions and tokens, and only sees their
  own settings, files, feeds, sessions and tokens. Every role sees every task's status, as in WZML-X: `/status`
  lists all tasks, and `/status me` or `/status <user id>` lists one user's.
- **Blacklist** overrides `Sudo` and `User`, never `Owner`. It ends that person's web sessions and API tokens at once.

| Operation | Owner | Sudo | User |
|---|---|---|---|
| Start tasks, cancel own tasks, own settings, own RSS, own tokens | ✓ | ✓ | ✓ |
| See every task's status | ✓ | ✓ | ✓ |
| Cancel other people's tasks, `/cancelall` for them, `/forcestart` | ✓ | ✓ | — |
| Authorize, unauthorize, blacklist users and chats; `/users`; `/broadcast` | ✓ | ✓ | — |
| Bot settings marked `sudo` (limits, toggles, queue sizes) | ✓ | ✓ | — |
| `/log`, `/restart`, `/stats` with system detail | ✓ | ✓ | — |
| Install a plugin (it stays disabled) | ✓ | ✓ | — |
| Download, list, clone or delete from the owner's cloud storage (§21.4) | ✓ | ✓ | — |
| Grant and remove `Sudo` | ✓ | — | — |
| Bot settings marked `owner` (§21.3) | ✓ | — | — |
| Enable, update, uninstall a plugin; approve its permissions | ✓ | — | — |
| `/shell` (also needs `ENABLE_SHELL`), `/restart update`, the daemon web UIs | ✓ | — | — |
| The audit log (§21.11) | ✓ | — | — |

### 21.3 Settings have a sensitivity level

Each setting in the schema (§8.11) is marked `locked`, `owner` or `sudo`. Without this, a sudo user who can edit
bot settings can make themselves owner in practice.

- **`locked`:** read from `config.toml` and the environment only. It is never read from the database, never
  editable at runtime and never filled by the WZML-X import: `OWNER_ID`, `BOT_TOKEN`, `DATABASE_URL`, `MASTER_KEY`,
  `ENABLE_SHELL`, `ALLOW_PRIVATE_URLS`, `DAEMON_WEB_UI`, the update source, and the daemon options that run a program
  (aria2's `on-*` hooks, qBittorrent's "run external program", SABnzbd's scripts).
- **`owner`:** every other credential and token, the role lists, plugin indexes, `BASE_URL`, the AI provider and
  keys, and the aria2, qBittorrent and SABnzbd option editors.
- **`sudo`:** everything operational.
- **The database can't run code on the host.** `DATABASE_URL` leaks often, and the runtime overrides (§8.7) live
  there. Whoever can write to it can change roles and every setting that isn't `locked` (§21.13). Because
  everything that leads to command execution is `locked`, they can't go further than the bot itself.
- **Settings import** (§8.7) passes every key through the same check as an edit by that user. A hand-made export
  file can't set a key its owner couldn't set in the menu.
- **Secrets are write-only.** A secret can be replaced or cleared, and is shown as `***` plus its last four
  characters. No role, on any surface, can read one back.

### 21.4 Borrowed authority

These are places where WZML-X carries out a user's request with something that belongs to the owner. Each is
confirmed in its source.

| What is borrowed | WZML-X today | RMLX |
|---|---|---|
| **The owner's Telegram user session** | Any authorized user can give a private `t.me/c/…` link and the bot fetches it with the owner's account, so a user can pull messages out of any private chat the owner is in | The bot-wide user session fetches private links only for `Sudo` and `Owner`, or from chats listed in `USER_SESSION_CHATS`. A `User` needs their own session (§11.1) |
| **The owner's cloud credentials** (`rclone.conf`, `token.pickle`, service accounts) | A path without the `mrcc:` prefix uses the owner's `rclone.conf`, for downloads too | For a `User` the owner's storage is upload-only, to the configured destinations (`UPLOAD_PATHS`). Reading, listing, cloning and deleting there need `Sudo`. A user's own config (`mrcc:`) is unrestricted |
| **The bot's membership of chats** | `-ud` and `-up` send files to any chat id the bot can post in; a `t.me/c/…` link reads any chat the bot is in | The user must be a member of the target chat with the right to post, checked with Telegram when the task starts. The bot reads a message for a `User` only from the chat the task came from, their own chat with it, a chat they are a member of, one in `USER_SESSION_CHATS` or a public one by its username; when Telegram won't say whether they are a member, it refuses |
| **Helper and stream accounts** | Used freely | Used only for transfers the task is already allowed to make; never to read a chat on a user's behalf |
| **The local daemons** | qBittorrent and SABnzbd UIs behind a PIN | The proxied UIs are owner-only, because they can configure the daemon to run programs |

### 21.5 Options a user passes to external tools

A user can set ffmpeg commands, yt-dlp options, rclone flags and per-task aria2 options. Each of those tools has
options that read arbitrary files, open network connections or run programs.

- **No shell, ever.** Every tool is started with an argument list.
- **Allowlists, not blocklists.** Each tool has a list of the options a `User` may set. Anything else is refused
  with a message naming the option. `Sudo` and `Owner` aren't limited.
- **ffmpeg (`-ff`):** a `User` picks from the presets in `FFMPEG_CMDS`: the owner's, or their own as in WZML-X, held to
  the option list. Writing raw commands in a task needs `ALLOW_USER_FFMPEG`. Either way, inputs and outputs must be inside the task folder and network protocols are off.
- **yt-dlp:** options that run a program, read another config file, read browser cookies or write outside the task
  folder are not on the list.
- **rclone:** flags that change the config file or start a remote-control server are not on the list.
- **A stored value is checked again at submit.** A user's saved `YT_DLP_OPTIONS` and `RCLONE_FLAGS` are tested against
  the role they have now, so a user who lost `Sudo` can't keep running options they set while they had it.
- **A user's own `rclone.conf` is checked when it is uploaded.** A config file is not just credentials: a `local`
  remote reads any file the bot can, and an `sftp` remote can name a command to run. Backends are an allowlist without
  `local`. An option must be a plain name (letters, digits, `_`), so rclone's own flags (`global.…`, `override.…`)
  can't be set from a config, and may not name a local file, socket or command (sftp's checksum commands run on the
  other server). `remote` and `upstreams` must point at a named remote in the same file, whatever the backend. A path
  a user gives must start with a remote from their config. WZML-X accepts any config.
- **The servers in a user's own `rclone.conf`** (`url`, `endpoint`, `host`, …) follow the rule for links (§16): when
  the config's remote is used, itself or behind a wrapper, a private address is refused for everyone but the owner,
  unless `ALLOW_PRIVATE_URLS` is on.
- **aria2 and qBittorrent:** per-task options never include the hooks that run a program.

### 21.6 Confining the tools

ffmpeg, yt-dlp, 7z and the rest parse files and pages from strangers. A bug in one of them shouldn't expose the
bot's secrets, which today sit in files the same Linux user can read.

- **Landlock (Linux)** restricts each child process to read its tool folder (or, for a pipx program such as
  `yt-dlp`, its venv) and to read and write its task folder. `data/` (config, the store, sessions, logs) is out of reach. It needs no root and no extra container privileges.
  Where the kernel is too old, RMLX logs a warning at startup and continues.
  - On top of that comes a short fixed read-only list that tools need to run at all (CA certificates,
    `/etc/resolv.conf`, `/etc/hosts`, `/dev/null`, `/dev/urandom`). `TMPDIR` points inside the task folder.
  - A daemon gets its own state folder and `downloads/`, nothing else.
  - A file the tool needs from `data/` (cookies, a user's `rclone.conf`) is copied into the task folder for that run.
- **The bot process is marked non-dumpable** (`PR_SET_DUMPABLE`). A child running as the same user then can't read
  the bot's memory or `/proc/<pid>/environ`, and no core dump with secrets is written. This holds where Landlock
  doesn't.
- **Secrets never go on a command line,** where any process can read them. Daemon secrets and passwords go in a
  config file with owner-only permissions, or through stdin.
- **Tools a plugin starts** (`run:`) get the same confinement. On Windows and macOS, where there is none, the
  approval card says that a `run:` permission lets the plugin read the bot's files.
- **A clean environment.** Children get a minimal, fixed set of environment variables. Config that arrived as
  environment variables (`BOT_TOKEN`, `DATABASE_URL`, …) is never inherited.
- **`no_new_privs`,** resource limits (memory, open files, processes) and a wall-clock timeout on every child.
  Unless the caller sets its own, a tool gets 48 hours (WZML-X has no limit, and a transfer or transcode may take
  many hours) and an address space of the memory the bot may use, at least 4 GiB. Daemons have neither: libtorrent
  maps whole files and Java reserves its heap up front.
- **Windows and macOS** get the clean environment, the timeout and the job object limits (§8.9), but no file
  confinement and no memory limit in release 1.

### 21.7 Files

- **Names from outside are sanitized:** torrent and archive entries, `-n`, yt-dlp titles, Telegram file names. No
  path separators, no `..`, no control characters, a length limit.
- **Every path is resolved and checked to be inside the task folder** before it is opened.
- **The bot never follows a link out of a task folder.** After a tool has run, only regular files are picked up, and
  they are opened without following symlinks. A tool that was taken over can't get `data/config.toml` uploaded by
  leaving a link to it.
- **Images are decoded with a size limit** (pixels and bytes): thumbnails, posters, covers.
- **Extraction** refuses entries that would land outside the folder and refuses symlinks and hard links. It counts
  bytes as it writes and stops at `EXTRACT_LIMIT` or the free-space reserve, so an archive bomb fails the task
  instead of filling the disk.

### 21.8 Telegram

- **Button data carries no authority.** A Telegram client can send any callback data for a message. Every button
  press is looked up on the server: which menu, who owns it, is the action allowed for this `Actor`.
- **A message with no user** (an anonymous admin, a channel post) has no role.
- **Only new messages run commands.** An edited message never runs one again.
- **`/start` tokens** (verify, login, deep links) are random, single-use, tied to one user id, expire, and are
  compared in constant time.
- **`LOGIN_PASS`** attempts are rate-limited per user, with a lockout.
- **Commands are rate-limited per user,** so one person can't flood the bot.
- **Outside text is never markup.** File names, titles and plugin text enter `Rendered` as plain text and the
  renderer adds the entities; web templates escape by default. A file named `<a href=…>` shows as that name.

### 21.9 Web and API

**Every route is authenticated except the ones in this table marked public.**

| Route | Proof of identity |
|---|---|
| `/health`, the landing page | Public; they reveal nothing about the bot's state |
| Telegram WebApp pages (file selector) | `initData`: the signature is checked against the bot token and `auth_date` must be recent |
| Browser pages | A session cookie |
| `/api/v1/*`, `/mcp` | An API token in the `Authorization` header |
| `/api/v1/events` (WebSocket) | The session cookie or a token sent in the first message, never in the URL. The `Origin` header is checked |
| Stream and download links | A 128-bit token in the URL, with an expiry. The player and playlist pages hold no data and load for any well-shaped token, as WZML-X's; their data routes check it |
| `/tasks`, `/panel` | A session cookie; changes also need the CSRF header and the same origin. The core checks the role. `/api/v1` takes tokens only |
| Daemon web UIs | A session cookie of the owner, and only when `DAEMON_WEB_UI` is on (`locked`, off by default; §21.13) |

- **Logging in:**
  - **A one-time link from the bot** is the default. `/weblogin` in Telegram returns a link valid for 5 minutes and
    one use. There is no password to steal or guess. (`/login` keeps its WZML-X meaning, `LOGIN_PASS`.)
    The link opens a page with a button, and the button's POST is what uses it up. Telegram and chat apps fetch
    links to build previews, and a link that logged in on a plain GET would be spent, or used, by the previewer.
  - The Telegram Login Widget, with its signature and `auth_date` checked.
  - **`WEB_ACCESS_PASSWORD`**, kept from WZML-X. In WZML-X one shared password gives everyone the same access.
    Here it is stored as an argon2id hash and signs in the owner only; everyone else uses a one-time link.
  - Attempts are rate-limited: 5 a minute per address, and 300 per account so a stranger can't lock it. A forged widget or `initData` payload is audited (§21.11).
- **Sessions are kept on the server.** The cookie holds a random 256-bit id; the store holds its hash, the user,
  and the expiry. That is what makes it possible to end a session: on logout, on blacklist, or from a "my sessions"
  list. Sessions expire after 7 days idle and 30 days in total. Cookies are `__Host-` prefixed, `HttpOnly`,
  `Secure`, `SameSite=Lax`.
- **API tokens:**
  - shown once, stored only as a hash, with a recognizable prefix (`rmlx_`) so secret scanners catch a leaked one
  - a scope (`read`, `tasks`, `settings`, `admin`) and an optional expiry
  - never more powerful than the user is at the moment of the request
  - listed with their last use, and revocable
- **Cross-site rules:** cookie routes that change state need a CSRF token. The API takes only bearer tokens, so it
  needs none. CORS is off unless `CORS_ORIGINS` lists an origin.
- **Behind a proxy:** the client address comes from `X-Forwarded-For` only when the request arrives from an address
  in `TRUSTED_PROXIES`. Otherwise anyone could fake their address and dodge the rate limits.
- **Limits:** request body size, header and body timeouts, requests per token and per address, and connections: 1024 in
  all and 64 per address, except for a proxy or tunnel (`TRUSTED_PROXIES`, loopback, a private address). The server
  speaks HTTP/1 only.
- **Headers on every response:** a Content-Security-Policy with no inline script (except the proxied daemon UIs,
  whose own pages need it and whose policy keeps them to their own path, §21.13), `X-Content-Type-Options: nosniff`,
  `Referrer-Policy: no-referrer` (stream tokens are in URLs and would otherwise leak to other sites), and framing
  allowed only from Telegram's web clients for the WebApp pages.
- **Stream links serve files from strangers on the bot's own web address.** An HTML file served inline there would
  run with a logged-in user's session. So anything that isn't audio, video or an image is sent as a download, every
  stream response carries a `sandbox` Content-Security-Policy, and `STREAM_BASE_URL` can move streams to a separate
  address entirely.

### 21.10 Secrets at rest

WZML-X keeps `rclone.conf`, `token.pickle`, cookies and the bot-wide session strings in MongoDB as they are. Anyone
who gets `DATABASE_URL` gets all of them.

- **`MASTER_KEY`** (optional, from the environment or a file, never in the database). When set, stored files and
  secret settings are encrypted before they are written (AES-256-GCM, a fresh nonce per value, the record id as
  associated data). Imported WZML-X data is encrypted on first write.
  It seals MongoDB only: the local hot copy (`data/cache.db`, owner-only, §8.8) holds every setting and file in
  clear, and a bot without `DATABASE_URL` keeps only that copy. Whoever reads `data/` reads the secrets; whoever
  reads only the database doesn't.
- **Without `MASTER_KEY`** the bot works as WZML-X does and says so in `/stats` and the startup log.
- **Tokens are stored as hashes:** web sessions, API tokens, one-time links.
- **Task records hold secrets too:** archive passwords, `-au`/`-ap`, links with credentials in them. Those fields
  are `Secret` and are encrypted like settings.
- **File permissions:** `data/` is created owner-only (`0700`, files `0600`), including `config.toml` when the
  import writes it. On Windows the folder inherits the user profile's ACL.
- **Per-user sessions** keep WZML-X's passphrase encryption (§15.2). Keys held in memory are wiped when dropped.
  - **The record** (`engine/src/crypto/sealed.rs`, WZML-X's `session_crypt.py` byte for byte): scrypt N = 2^15,
    r = 8, p = 1 into a 32-byte key, AES-256-GCM with a 16-byte salt and a 12-byte nonce, kept as WZML-X's JSON
    (`v`, `kdf`, `n`, `r`, `p`, `salt`, `nonce`, `ct`). The AAD is `wzmlx.usess.v1:<Telegram user id>`: the Telegram
    id, not RMLX's internal `UserId`, so an imported record still opens. A record's own `n`, `r`, `p` come from the
    database or an import file, so they are bounded before deriving (N a power of two, scrypt memory at most WZML-X's
    128 MiB, and N·r·p ≤ 2^20, four times today's, which hashlib doesn't bound). Derivation runs on a blocking thread, at most two at once; a record with old parameters is sealed again
    once it opens.
  - **The vault** keeps each user's derived key and salt, never the passphrase, for `USER_SESSION_KEY_TTL` seconds
    (default 43200), wiping it on expiry, `/lockmysession`, a new session or a reset. One unlock runs per user; other
    tasks wait on it. A pending unlock owns the user's PM (`Waiters::own`): it ends any settings wait there, no
    other wait ends it, and only a newer unlock or a press on its menu does. Cancel answers only its own prompt, so
    it never cancels the next unlock. Only the task's owner may answer its passphrase prompt.
  - **The seam.** A task reaches its owner's session only through `TaskCtx.sessions` (`Sessions::open(user, ctx)`).
    With no key in the vault it asks the user in PM (`Prompt::Passphrase`); the reply is deleted at once.
    `USER_SESSION` is written only by the vault: `Core::set_user_setting` refuses it.
  - Settings exports use the same module under the AAD `wzmlx.usettings.v1` (§8.7).
- **`Secret` zeroizes its string on drop,** as the derived keys do.
- **Randomness** always comes from the operating system. No home-made cryptography: AEAD, argon2id and scrypt come
  from audited crates.

### 21.11 Audit log

An append-only record of every security-relevant action, kept in the store:

- role changes, authorizations, blacklists
- settings changes (the key and who, never the value of a secret)
- plugin install, enable, update, uninstall and permission approvals
- `/shell` commands, restarts, updates
- logins, failed logins, sessions and tokens created or revoked. A forged Login Widget or `initData` payload proves no
  user, so it is recorded as user `#0` with the caller's address, at most 30 a minute so strangers can't flood the
  log
- every refused operation that needed a higher role

Each entry has the time, the actor, the surface (Telegram, web, API, AI, plugin) and the result. The owner reads it
with `/audit` and through the API. It is trimmed by age (`AUDIT_KEEP_DAYS`, default 90).

### 21.12 How it is proven

- **The permission table is a test.** The operation schema says which role each operation needs. A generated test
  calls every operation as every role, and as a blacklisted user, and checks the result against §21.2. A new
  operation without a declared role fails to compile.
- **Every surface runs the same test:** Telegram command, button, HTTP route, MCP tool, AI tool, plugin host function.
  That is what shows no surface has a side door.
- **A negative test for every rule in §21.3 to §21.10:** a `User` using the owner's session, a tool option that isn't
  allowed, an archive entry escaping its folder, forged button data, an expired token, a revoked session, a child
  process reading `data/`, a `locked` key set in the database, an `rclone.conf` with a `local` remote, a symlink
  left in a task folder, a DNS name that changes address after the check, a one-time link fetched with GET.
- **Fuzzing** of everything that parses outside input.
- **Logs are checked for secrets:** a test runs a full task with known fake secrets and searches every log line,
  error and reply for them. Links are logged without their user-info and query string.
- **A security review ends each phase** against this section, and an outside review before 1.0 is recommended.

### 21.13 What remains

- **Links handed to aria2, yt-dlp, qBittorrent, JDownloader and rclone** are checked for private addresses before
  they are handed over (§16), but those programs follow redirects themselves, and they look the name up again: a
  name that answers with a public address for the check and a private one for the tool (DNS rebinding) gets past
  it. Pinning the checked address would break https certificates and still leave the redirects. The local daemons
  are protected by their secrets; a cloud metadata address is not. Hosts that have one should block it at the
  network level, and `docs/install.md` shows how.
- **The same holds for the servers in a user's `rclone.conf`.** An address inside a credential (a Storj access grant, a
  sealed token) isn't seen at all.
- **Torrent peers and trackers aren't checked.** A magnet's `x.pe` and `tr`, a `.torrent`'s trackers and any peer they
  answer with can name a private address, and the torrent engines connect to it. They speak only the BitTorrent and
  tracker protocols there and the answer never reaches the user, so this probes which ports are open at most. The
  network rule for links above stops it too.
- **A bug in the MEGA SDK** runs inside the bot (§9.1).
- **Whoever can write to the database controls the bot at runtime:** they can change roles, settings and the
  audit log. `MASTER_KEY` keeps them from reading secrets, and `locked` settings keep them off the host (§21.3). Keep
  `DATABASE_URL` as safe as the bot token.
- **The proxied daemon UIs are someone else's JavaScript on the bot's own web address.** They are off unless
  `DAEMON_WEB_UI` is set. Their pages need inline script, so the proxy replaces their policy with one that keeps
  every source to `/<name>/` on the bot's host and sets `Cross-Origin-Opener-Policy: same-origin`: an injected
  script (through a torrent name, for example) can't read or post to the bot's other pages. It still drives the
  daemon itself with the owner's rights, which in qBittorrent includes "run a program on completion". An owner who
  needs the UIs should keep that in mind, or put them on their own address.
- **Imported stream links keep WZML-X's short tokens** until they expire (§15.2). Request limits per address make
  guessing one impractical, not impossible.
- **A plugin's sha256 proves the file arrived whole, not who wrote it.** The sandbox and the permission approval are
  the defence, and plugins aren't signed in release 1.
- **A `Sudo` user is trusted with a lot:** other users' tasks, the logs, the owner's cloud storage. Give the role
  to people, not to groups.
- **Windows and macOS** children aren't confined to their folders (§21.6).
