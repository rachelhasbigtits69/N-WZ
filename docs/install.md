# Install and upgrade

The easy way is the one-line install in the [README](../README.md#install). This page is for doing it by hand, from an
archive of the [releases](https://github.com/SilentDemonSD/RMLX/releases).

A release holds, per platform:

| File | What it is |
|---|---|
| `rmlx-<version>-x86_64-pc-windows-msvc.zip` | `rmlx.exe`, `config_sample.toml`, `README.md`, `run.cmd` (with MEGA) |
| `rmlx-<version>-x86_64-pc-windows-msvc-nomega.zip` | The same without MEGA |
| `rmlx-<version>-x86_64-unknown-linux-musl.tar.gz` | `rmlx`, `config_sample.toml`, `README.md`, `run.sh` (with MEGA) |
| `rmlx-<version>-x86_64-unknown-linux-musl-nomega.tar.gz` | The same without MEGA |
| `SHA256SUMS`, `SHA256SUMS.minisig` | The checksums, and the owner's signature on them |

The Docker image `mysterysd/rmlx:<version>` will hold the same Linux binary, taken from the signed archive. It is not
published yet.

There is no macOS archive in release 1 (see [macOS](#macos)).

## Before you start

- A bot token from @BotFather, and your own Telegram id: `BOT_TOKEN` and `OWNER_ID`.
- An api_id and api_hash from <https://my.telegram.org>, "API development tools": `TELEGRAM_API` and `TELEGRAM_HASH`.
  The bot does not start without them.
- Optional: a MongoDB connection string (`DATABASE_URL`). Without it everything stays in `data/cache.db`.
- Optional: `MASTER_KEY`, 64 hex characters (`openssl rand -hex 32`). Keep it somewhere other than the database
  and the `data/` folder.

`MASTER_KEY` seals what RMLX stores in MongoDB: secret settings and stored files. It does **not** seal the local
`data/cache.db`. That file holds every setting and stored file in clear and is protected only by its owner-only
folder, so anyone who can read `data/` can read your secrets, and a bot without `DATABASE_URL` keeps only that file.
Back it up and share it with the same care as `config.toml`.

All settings are in [config.md](config.md); [config_sample.toml](../config_sample.toml) lists every key, commented
out. A setting can be in `config.toml` or in the environment; the environment wins. `locked` keys (including
`UPDATE_URL`, `ENABLE_SHELL` and `ALLOW_PRIVATE_URLS`) can only be set there, never from the chat or the database.

## The working folder

RMLX reads and writes relative to the folder it runs from:

```
config.toml      your settings (keep it private)
data/            the local database, plugins, logs, the health file; owner-only
downloads/       task folders while a task runs
rmlx[.exe]       the binary, and rmlx.bak after a self-update
run.sh / run.cmd the run script
```

In the Docker image this folder is `/rmlx`, and `data/` and `downloads/` are volumes. Never run the binary from a
source checkout that holds a real `config.toml`.

## Linux

```sh
mkdir -p ~/rmlx && tar -xzf rmlx-<version>-x86_64-unknown-linux-musl.tar.gz -C ~/rmlx && cd ~/rmlx
cp config_sample.toml config.toml && chmod 600 config.toml      # set OWNER_ID, BOT_TOKEN, TELEGRAM_API, TELEGRAM_HASH
./run.sh
```

`run.sh` starts `rmlx` and starts it again while it exits with code 3 (`/restart`, `/restart update`). Any other exit
code stops it and is passed on, so a crash is not retried in a loop. Install the tools you need (`ffmpeg`, `aria2c`,
`yt-dlp`, `rclone`, `7z`, `hatchzip`, ...) on `PATH`, or name them under `[tools]` as below. Run it under systemd or tmux if you
want it to survive a logout.

For another bot, unpack into another folder with its own `config.toml` and, if it has web pages, its own `PORT`.

## Linux with Docker

You need Docker with the compose plugin. The image runs as uid 1000 with a read-only root, no capabilities and
`no-new-privileges`; tools (FFmpeg, aria2, rclone and the rest) are inside it.

The image is not published yet. Once it is, the `latest` tag follows full releases, and
`<version>-nomega` is the image without MEGA.

1. Make a folder owned by uid 1000 and put [`compose.yml`](../compose.yml) next to a `config.toml`:

   ```sh
   mkdir -p ~/rmlx && cd ~/rmlx
   cp <RMLX>/compose.yml .
   cp <RMLX>/config_sample.toml config.toml   # uncomment OWNER_ID, BOT_TOKEN, TELEGRAM_API, TELEGRAM_HASH
   chmod 600 config.toml
   sudo chown -R 1000:1000 ~/rmlx
   ```

   The compose file mounts the folder as `/rmlx`, restarts the bot unless you stop it, and publishes no port. To stay
   on one version, put `RMLX_VERSION=<version>` in `.env` beside it.

2. Start it:

   ```sh
   docker compose up -d
   docker compose logs -f rmlx
   docker compose ps          # healthy once `rmlx health` passes
   ```

   Exit code 3 (`/restart`) makes Docker start the container again; the run scripts are for the bare binary.

### Several bots

Each bot is its own folder: make a second one the same way, with its own `compose.yml`, `config.toml` and bot token.
Compose names the containers after the folder, so give the folders different names. Bots with web pages need different
ports: set `PORT` in each folder's `.env`.

### Web pages, tunnel and VPN

These are commented blocks in `compose.yml`; uncomment the ones you want and run `docker compose up -d` again.

- **Web pages:** put `PORT=8080` in `.env` and uncomment `environment:` and `ports:`.
- **Tunnel:** also uncomment the `tunnel` service, the `tunnel:/tunnel:ro` line and `volumes:` with `tunnel:`. It serves
  the pages on a `trycloudflare.com` address, which takes the place of `BASE_URL`; `ports:` can stay commented.
  Keep `TRUSTED_PROXIES: 127.0.0.1`: without it all visitors count as one, and one of them can use up the sign-in tries
  of everybody. Behind any other reverse proxy, put the proxy's address there.
  For a fixed address on your own domain, use the image `cloudflare/cloudflared` there with
  `command: tunnel --no-autoupdate run` and `TUNNEL_TOKEN` from `.env`, and set `BASE_URL`.
- **VPN:** uncomment the `gluetun` service and, under `rmlx`, `network_mode:` and `depends_on:`. Your provider's settings
  go in `vpn.env`. Ports then go under `gluetun`, not `rmlx`.

### Block the cloud metadata address

RMLX refuses private and link-local addresses itself, but also block the cloud metadata address at the host, so a
bug can never reach it. On a Docker host, for example:

```sh
sudo iptables -I DOCKER-USER -d 169.254.169.254 -j DROP
```

Make the rule persistent with your distribution's firewall tool.

### MongoDB

- **External:** set `DATABASE_URL` to its connection string, as `<MONGODB_URL>`, in `config.toml`, or in `.env` and the
  compose `environment`. RMLX uses a database named `rmlx_<bot id>`.
- **Self-hosted:** uncomment the `mongo` service and its volume in the compose file. Its cache is kept small for a small
  server. Do not publish its port.

## Windows

1. Unpack `rmlx-<version>-x86_64-pc-windows-msvc.zip` into its own folder in your user folder, such as
   `%USERPROFILE%\rmlx`, where other users of the PC can't read your token.
2. Double-click `setup.cmd`. It asks for the four settings above, writes `config.toml`, and offers to install yt-dlp,
   FFmpeg, aria2, rclone and 7-Zip with winget. Run it again to fill in anything missing.
3. Double-click `run.cmd` and leave its window open. Send the bot `/start`.

`run.cmd` starts `rmlx.exe` again while it exits with code 3, so `/restart` and `/restart update` come back; any other
exit code stops it. Closing the window or Ctrl-C stops the bot. To start it when you sign in, put a shortcut to
`run.cmd` in the folder that `shell:startup` opens.

### In the browser, without Telegram

Put these in `config.toml`, above the first `[table]`, and start the bot:

```toml
OWNER_ID = 1                          # any number, if you never use Telegram
PORT = 8080
BASE_URL = "http://localhost:8080"
WEB_ACCESS_PASSWORD = "<a long password>"
```

Open <http://localhost:8080> (that exact address, not `127.0.0.1`), choose **Open Downloads** and sign in with the
password. **This PC** puts finished files in the `saved` folder beside `config.toml`; only the owner can choose it.
**Cloud** needs Google Drive or rclone: add `token.pickle` or `rclone.conf` under **My settings** or **Bot settings**.

| Page | What it does |
|---|---|
| Downloads | Links, magnets and `.torrent`, `.nzb` or `.dlc` files; where to send them; progress; choosing a torrent's files |
| Search, Cloud, Feeds | Torrent search, browsing and deleting in Drive or rclone, RSS feeds |
| My settings | Everything `/usetting` has, with export and import |
| Bot settings | Everything `/bsetting` has, the port and the stored files (owner and sudo) |
| Users, Plugins | Who may use the bot; installing and approving plugins (owner and sudo) |
| System | Memory, disk, missing tools, the log, restart and updates |

With `BOT_TOKEN` set, Telegram and the browser both work, and **Telegram** appears under **Send to**. `/shell`,
`/broadcast`, `/exportsession`, saving a user session and posting feed items stay in Telegram.
A link from YouTube or another video site needs yt-dlp and FFmpeg.

![The Downloads page](assets/web/tasks.png)
![Bot settings](assets/web/settings.png)

The port is open to your network. If Windows Firewall asks, choose **Cancel** to keep the pages to this PC.

### Tools and folders

**No paths to set.** The bot looks for each tool in this order:

1. `[tools]` in `config.toml`, if you name one there;
2. a `tools` folder beside `rmlx.exe`: the program itself, or a release archive unpacked as it is, such as
   `tools\ffmpeg-8.0\bin\ffmpeg.exe`;
3. `PATH`;
4. where winget and 7-Zip's installer put programs.

`config.toml`, `data` and `downloads` are those of the folder the bot is started in; with no `config.toml` there, those
beside `rmlx.exe`. The whole folder can be moved while the bot is stopped.

Name a tool yourself only to choose one of several. The value is a binary, or a folder holding a `tool.toml`:

```toml
[tools]
ffmpeg = "C:/other/ffmpeg.exe"
```

A folder of `PATH` may hold a `tool.toml` too, as the one RView fills does: the bot then takes the programs it names.

A provider whose tool is missing is switched off and named in the startup log and `/stats`. On Windows qBittorrent is
the ordinary client, because `qbittorrent-nox` has no official build there: RView can get it, or name its
`qbittorrent.exe` as `qbittorrent-nox` under `[tools]`. It runs in a profile of its own, beside any you use yourself, and
shows an icon in the tray. Its search plugins need Python on the PC; without it, only that search fails.

RView also gets SABnzbd and JDownloader with its Java on Windows, and JDownloader on Linux, and turns them on in the bot.
Without RView, set `DISABLE_NZB` and `DISABLE_JD` to `false` yourself.

### Extracting on a small disk

`-e` needs room for the archive and its files together. With [HatchZip](https://github.com/xevrion/hatchzip/releases)
installed (the `hatchzip` command line build, 0.2.1 or later), an archive that doesn't fit that way is extracted in
place: it is checked in full first, then removed bit by bit as its files come out. Archives that fit are extracted as
before, `EXTRACT_LIMIT` and `STORAGE_LIMIT` still hold, and an archive that is being seeded is never touched. If such an
extraction stops partway, the archive is used up: the task fails and says so, and uploads nothing.

Some archives can't be freed piece by piece, such as a solid RAR or a 7z made of one solid block. Those still need room
for both.

## macOS

Release 1 has no macOS archive. Build one yourself from a checkout with Rust and the toolchain in
`rust-toolchain.toml`:

```sh
cargo build --release --locked -p rmlx --features mongo
mkdir -p ~/rmlx && cp target/release/rmlx packaging/run.sh config_sample.toml ~/rmlx/
```

A binary that arrived by download carries the quarantine flag, and macOS refuses to run it until you clear it:

```sh
xattr -d com.apple.quarantine rmlx
```

Then set up `config.toml` and `[tools]` (Homebrew paths such as `/opt/homebrew/bin/ffmpeg`) as on Windows and start
with `./run.sh`. macOS builds from the same code, but it is not part of the release checks.

## Verifying a download

Check the checksums first, then the signature on the checksum file.

```sh
sha256sum -c SHA256SUMS --ignore-missing            # Linux
minisign -V -x SHA256SUMS.minisig -m SHA256SUMS -P U0zCuvlaUojeYyg/h7umPb8gQcaRZuar/UYvy763Hr1PSBklcMZA3Z78
```

On Windows: `Get-FileHash .\rmlx-<version>-x86_64-pc-windows-msvc.zip -Algorithm SHA256`, and compare it with the
line in `SHA256SUMS`. The signature needs minisign 2 (`winget install jedisct1.minisign`), and its trusted comment must
read `rmlx <version>`. The public key is the one built into the binary for self-update. The secret key never leaves the
owner's machine; `just sign <version> <key>` signs `dist/SHA256SUMS` there.

## Upgrading

Migrations only go forward and run at start. A binary that finds a schema newer than it knows refuses to start and
says which version to run.

- **Docker:** `docker compose pull && docker compose up -d`, after raising `RMLX_VERSION` if you set it. The image is the unit of
  upgrade: self-update is off inside a container.
- **A binary on Linux or Windows:** the owner sends `/restart update`. RMLX asks first, then downloads the release
  from `UPDATE_URL`, checks the signature on `SHA256SUMS` and the archive's sha256, swaps the binary in, keeps the old
  one as `rmlx.bak`, and restarts through the run script. Only the owner can run it.

  `UPDATE_URL` is a locked setting, set in `config.toml` or the environment only. It is the newest release on GitHub
  unless you name another folder holding `SHA256SUMS`, `SHA256SUMS.minisig` and the archives. Empty turns updates off.
  Whatever the address answers, only files signed with the release key are used. The version must be newer than the
  running one.
- **By hand:** stop the bot, replace the binary with the one from the new archive, start it.

### Rolling back

- **An update:** stop the bot, run `rmlx rollback` in the working folder, start it again. It puts `rmlx.bak` back as
  `rmlx` and the replaced binary becomes `rmlx.bak`, so a second `rmlx rollback` undoes the first.
- **Docker:** set `RMLX_VERSION` to the previous tag and `docker compose up -d`.
- **Across a schema change:** an old binary will not open a newer database. RMLX keeps a copy, `data/cache.db.bak`,
  before it upgrades one, and `rmlx rollback` puts it back when it is needed; settings changed since the update are then
  in `data/cache.db.new`. With Docker, stop the bot and rename the copy to `cache.db` yourself. MongoDB has no such copy:
  restore the backup you took before the upgrade (below).

## Backups

Stop the bot, then copy:

- `config.toml`, and `data/` (the local database, plugins and stored files);
- MongoDB: `mongodump --uri "<MONGODB_URL>" --db rmlx_<bot id> --out <BACKUP_DIR>`.

`data/cache.db` and `config.toml` are in clear, so protect the backup like the originals. Keep `MASTER_KEY` apart from
the backup: with the key, the MongoDB dump is readable; without it, the sealed data is lost.

## Moving from WZML-X

Use the same `BOT_TOKEN`, `OWNER_ID` and `DATABASE_URL` as the WZML-X bot, with MongoDB reachable from RMLX.

1. Stop WZML-X (two bots with one token fight over the updates).
2. Take a `mongodump` of its database.
3. Run `rmlx migrate --dry-run` in the new working folder. It reads WZML-X's data, writes nothing to RMLX's database (only a report
   under `data/migrate-dry-run`), and prints what would be imported and which keys it could not map.
4. Start RMLX. On the first start it imports the data, writes a `config.toml` if there is none, and sends the owner a
   report. `rmlx migrate --force` imports again over RMLX's data.

RMLX writes its own database (`rmlx_<bot id>`) and only reads WZML-X's. To go back, stop RMLX and start WZML-X again.
Plugins have to be installed again from the RMLX index.

What users will notice, in short: `WEB_ACCESS_PASSWORD` signs in the owner only (others use `/weblogin`); file
selection opens a Telegram WebApp, not a PIN; `/shell` is owner-only and needs `ENABLE_SHELL = true`; `/exec`,
`/aexec` and `/clearlocals` are gone; `/log` sends a file; the qBittorrent and SABnzbd web UIs are owner-only and off
until `DAEMON_WEB_UI` is set; `/restart` is a plain restart and `/restart update` installs a signed release. The full
list is in [release-notes/1.0.0.md](release-notes/1.0.0.md).
