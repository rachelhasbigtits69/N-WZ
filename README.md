<div align="center">

<img src="docs/assets/rmlx.png" alt="RMLX: Mirror. Leech. Anywhere.">

### The WZML-X you know, rebuilt from zero in Rust

[![Release](https://img.shields.io/github/v/release/SilentDemonSD/RMLX?style=for-the-badge&labelColor=140A06&color=F4511E)](https://github.com/SilentDemonSD/RMLX/releases/latest) [![License](https://img.shields.io/badge/License-AGPL--3.0-F4511E?style=for-the-badge&labelColor=140A06)](LICENSE) [![Telegram](https://img.shields.io/badge/Telegram-Community-F4511E?style=for-the-badge&labelColor=140A06&logo=telegram&logoColor=white)](https://t.me/WZML_X)

**English** · [हिन्दी](docs/readme/README.hi.md) · [বাংলা](docs/readme/README.bn.md) · [Bahasa Indonesia](docs/readme/README.id.md) · [Español](docs/readme/README.es.md) · [Português](docs/readme/README.pt-BR.md) · [Русский](docs/readme/README.ru.md) · [العربية](docs/readme/README.ar.md) · [简体中文](docs/readme/README.zh-CN.md)

</div>

RMLX is a Telegram bot that downloads from almost anywhere, processes your files, and sends them to Telegram or your cloud. It is the next step for [WZML-X](https://github.com/SilentDemonSD/WZML-X): one light program, for Windows and Linux.

<img src="docs/assets/telegram.png" alt="Three messages of the bot: a running task, a finished leech with its files, and the settings menu">

## Install

You need four values:

| | Where to get it |
|:--|:--|
| `BOT_TOKEN` | send `/newbot` to [@BotFather](https://t.me/BotFather) |
| `OWNER_ID` | your own Telegram id, from [@userinfobot](https://t.me/userinfobot) |
| `TELEGRAM_API`, `TELEGRAM_HASH` | [my.telegram.org](https://my.telegram.org), under *API development tools* |

**Windows:** open [RMLX-Setup.exe](https://rmlx.mysterysd.in/RMLX-Setup.exe), or run this in PowerShell:

```powershell
irm https://rmlx.mysterysd.in/install.ps1 | iex
```

**Linux:** 64-bit Intel or AMD, in a terminal:

```bash
curl -fsSL https://rmlx.mysterysd.in/install.sh | bash
```

Then send `/start` to your bot. Manual setup, updates and checking a download are in the [install guide](docs/install.md).

> [!TIP]
> Many bots on one server? [RView](https://github.com/SilentDemonSD/RView) installs and manages them all.

## Features

<details>
<summary><b>Downloads</b></summary>

- Direct links, yt-dlp sites with a size menu, Google Drive, MEGA, rclone, Telegram files and links
- JDownloader, Usenet through SABnzbd, Seedr, and MediaFire, Gofile, TeraBox and more through a plugin
- AllDebrid, Real-Debrid and Debrid-Link through plugins
- Many links in one message, a list from a text file, or several links into one folder

</details>

<details>
<summary><b>Torrents</b></summary>

- A built-in engine for magnets and `.torrent` files; qBittorrent and aria2 are optional
- Torrents larger than your free disk space, leeched a few files at a time
- Choose files before the download, seed after it
- Search on torrent sites

</details>

<details>
<summary><b>Telegram uploads</b></summary>

- Files up to 2 GB, or 4 GB with a Premium session; larger files are split
- Your own caption, prefix, suffix and thumbnail; as media or as a document
- Albums, MediaInfo, copies to your chats and to your private chat

</details>

<details>
<summary><b>Clouds and file hosts</b></summary>

- Google Drive, any rclone cloud, YouTube, and Gofile, PixelDrain and others through plugins
- Copy between clouds or chats without downloading
- Search, count and delete in Google Drive, and sort uploads by category

</details>

<details>
<summary><b>Files and media</b></summary>

- Zip and extract with a password, join and split
- Rename rules, metadata, screenshots, sample videos, thumbnails
- Convert audio and video, or run your own FFmpeg commands

</details>

<details>
<summary><b>Web and API</b></summary>

- A full panel in the browser, light or dark
- Watch files in the browser while they stay in Telegram
- Access tokens for your own tools, with only the rights you choose

</details>

<details>
<summary><b>Control</b></summary>

- Queues, size limits and daily limits, for the bot and for each user
- Own settings for every user, with export and import
- RSS feeds with filters, and tasks that go on after a restart
- Owner, sudo users, allowed chats and topics, required channels

</details>

<details>
<summary><b>Safety</b></summary>

- Plugins run in a sandbox with only the access you approve
- Updates must be signed, and `rmlx rollback` goes back one version
- Secrets in MongoDB can be encrypted with your own key

</details>

## Why RMLX

<img src="docs/assets/rmlx-vs-wzmlx.png" alt="RMLX against WZML-X. Idle memory: 28 MB against 134 MB. Start time: 0.13 s against 1.1 s. Size on disk: 96 MB against 460 MB.">

[How this was measured](docs/performance.md)

## Web panel

Everything from your browser: downloads, search, cloud, feeds, settings, users and plugins.

<img src="docs/assets/web/tasks.png" alt="The Downloads page of the web panel with three running downloads">

Put these at the top of `config.toml`, restart, and open <http://localhost:8080>:

```toml
PORT = 8080
BASE_URL = "http://localhost:8080"
WEB_ACCESS_PASSWORD = "a long password"
```

## Migration

1. Stop WZML-X. Keep the same `BOT_TOKEN`, `OWNER_ID` and `DATABASE_URL`.
2. Run `rmlx migrate --dry-run` to see what will be imported.
3. Start RMLX.

RMLX only reads the old database, so you can go back at any time. See [what works differently](docs/release-notes/1.0.0.md).

## Documentation

[Install and update](docs/install.md) · [Every setting](docs/config.md) · [Release notes](docs/release-notes/1.0.0.md) · [Write a plugin](docs/plugins.md)

> [!IMPORTANT]
> Keep `config.toml` and the `data/` folder private: they hold your bot token and settings.

[AGPL-3.0-only](LICENSE). The plugin crates are MIT or Apache-2.0, so a plugin can carry any license.
