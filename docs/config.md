# Config reference

Generated from the settings the code declares (`rmlx_types::settings()`), so don't edit it by hand. After changing a
setting, regenerate it with `RMLX_BLESS=1 cargo nextest run -p rmlx-engine config_reference`.

Set a key in `config.toml` or as an environment variable; the environment wins. Keys that aren't `locked` can also be
changed at runtime, which overrides both (architecture §8.7). A list in the environment is separated by spaces.

| Key | Type | Default | Scope | Who may change it at runtime | Description |
|---|---|---|---|---|---|
| `OWNER_ID` | integer, at least 1 | — | bot | nobody (`locked`) | Telegram id of the bot's owner. |
| `BOT_TOKEN` | text | — | bot | nobody (`locked`); write-only secret | Bot token from @BotFather. |
| `DATABASE_URL` | text | — | bot | nobody (`locked`); write-only secret | MongoDB connection string. Without it everything stays in data/cache.db. |
| `MASTER_KEY` | text | — | bot | nobody (`locked`); write-only secret | Key that encrypts the secrets stored in the database. |
| `ALLOW_PRIVATE_URLS` | bool | `false` | bot | nobody (`locked`) | Allow links to private and local network addresses. |
| `SUDO_USERS` | list of integer, at least 1 | — | bot | owner | Telegram ids of sudo users. |
| `BLACKLIST_USERS` | list of integer, at least 1 | — | bot | owner | Telegram ids that may not use the bot. The owner is never blacklisted. |
| `AUTHORIZED_CHATS` | list of text | — | bot | owner | Chats whose members may use the bot: a chat id, or chat\|thread for one topic. |
| `QUEUE_ALL` | integer, at least 0 | `0` | bot | sudo | Most tasks downloading and uploading at once. 0 is no limit. |
| `QUEUE_DOWNLOAD` | integer, at least 0 | `0` | bot | sudo | Most tasks downloading at once. 0 is no limit. |
| `QUEUE_UPLOAD` | integer, at least 0 | `0` | bot | sudo | Most tasks uploading at once. 0 is no limit. |
| `BOT_MAX_TASKS` | integer, at least 0 | `0` | user, falls back to the bot's | sudo | Most tasks the bot accepts at once. 0 is no limit. Sudo and the owner are exempt. |
| `USER_MAX_TASKS` | integer, at least 0 | `0` | user, falls back to the bot's | sudo | Most tasks one user may have at once. 0 is no limit. Sudo and the owner are exempt. |
| `USER_TIME_INTERVAL` | integer, at least 0 | `0` | bot | sudo | Seconds a user waits between tasks. 0 is off. Sudo and the owner are exempt. |
| `DAILY_TASK_LIMIT` | integer, at least 0 | `0` | bot | sudo | Most tasks a user can add in one day. 0 is off. Sudo and the owner are exempt. |
| `AUTO_DELETE_MESSAGE_DURATION` | integer, at least 0 | `0` | bot | sudo | Seconds after which refusals and other short notices are deleted, with their command. 0 deletes only the /del and empty /status messages, after 90 seconds. |
| `DAEMON_IDLE_STOP` | integer, at least 0 | `10` | bot | sudo | Minutes with no task before a download daemon is stopped. 0 keeps daemons running. |
| `STATUS_LIMIT` | integer, at least 0 | `10` | bot | sudo | Tasks shown in one status message. |
| `PLAYLIST_LIMIT` | integer, at least 0 | `0` | bot | sudo | Most items allowed in one yt-dlp playlist. 0 is off. Sudo and the owner are exempt. |
| `STATUS_UPDATE_INTERVAL` | integer, at least 5 | `15` | bot | sudo | Seconds between status message updates. |
| `DEFAULT_TORRENT_ENGINE` | one of `builtin`, `aria2` | `builtin` | bot | sudo | Engine for torrents and magnets when the task doesn't choose one. |
| `DEFAULT_DIRECT_ENGINE` | one of `builtin`, `aria2` | `builtin` | bot | sudo | Engine for direct links when the task doesn't choose one. |
| `LOG_LEVEL` | one of `error`, `warn`, `info`, `debug`, `trace` | `info` | bot | sudo | Lowest level written to the log. |
| `DEFAULT_LANG` | one of `en`, `bn` | `en` | user, falls back to the bot's | sudo | Language of the bot's messages. |
| `ENABLE_SHELL` | bool | `false` | bot | nobody (`locked`) | Allow the owner's /shell command. |
| `TELEGRAM_API` | integer, at least 0 | — | bot | owner | API id from my.telegram.org. A change applies at the next start. |
| `TELEGRAM_HASH` | text | — | bot | owner; write-only secret | API hash from my.telegram.org. A change applies at the next start. |
| `USER_SESSION_STRING` | text | — | bot | owner; write-only secret | Pyrogram v2 session string of a user account, for restricted chats and, with Premium, files up to 4000 MiB. |
| `HELPER_TOKENS` | list of text | — | bot | owner; write-only secret | More bot tokens, separated by spaces, that share the transfers. |
| `HELPER_STRINGS` | list of text | — | bot | owner; write-only secret | More user session strings, separated by spaces, that share the transfers. |
| `HELPER_BOT_PROXIES` | text | — | bot | owner; write-only secret | One proxy per line for each helper bot, in HELPER_TOKENS order. An empty line or `none` uses TG_PROXY. |
| `HELPER_USER_PROXIES` | text | — | bot | owner; write-only secret | One proxy per line for each helper session, in HELPER_STRINGS order. An empty line or `none` uses TG_PROXY. |
| `STREAM_TOKENS` | list of text | — | bot | owner; write-only secret | Bot tokens, separated by spaces, kept for streaming. Without them streaming uses HELPER_TOKENS. |
| `TG_PROXY` | text | — | bot | owner; write-only secret | Proxy for every Telegram client, such as socks5://user:pass@host:port. |
| `CMD_SUFFIX` | text | — | bot | sudo | Text added to every command name, so more than one bot can share a chat. |
| `FORCE_SUB_IDS` | list of text | — | bot | sudo | Channels or groups, separated by spaces, a user must join before starting a task. |
| `BOT_PM` | bool | `false` | user, falls back to the bot's | sudo | Also send finished files and links to the user's PM. |
| `VERIFY_TIMEOUT` | integer, at least 0 | `0` | bot | sudo | Seconds a verify token keeps a user verified. 0 is off. |
| `PROTECTED_API` | text | — | bot | owner; write-only secret | Shortener API URL for verify links, called with the long link as url, when shortener.txt has none. |
| `LOGIN_PASS` | text | — | bot | owner; write-only secret | Password for /login, which skips the verify token. Empty turns /login off. |
| `EXPORT_SESSION` | bool | `true` | bot | sudo | Allow /exportsession, which makes a session string for the user's own account. |
| `DIRECT_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for direct links, and for any source whose own limit is off, in GB. 0 is off. Sudo and the owner are exempt. |
| `MEGA_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for Mega, in GB. 0 is off. Sudo and the owner are exempt. |
| `TORRENT_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for torrents, in GB. 0 is off. Sudo and the owner are exempt. |
| `GD_DL_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for Google Drive downloads, in GB. 0 is off. Sudo and the owner are exempt. |
| `RC_DL_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for rclone downloads, in GB. 0 is off. Sudo and the owner are exempt. |
| `CLONE_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for Google Drive clones, in GB. 0 is off. Sudo and the owner are exempt. |
| `JD_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for JDownloader, in GB. 0 is off. Sudo and the owner are exempt. |
| `NZB_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for Usenet downloads, in GB. 0 is off. Sudo and the owner are exempt. |
| `SEEDR_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for Seedr, in GB. 0 is off. Sudo and the owner are exempt. |
| `YTDLP_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for yt-dlp, in GB. 0 is off. Sudo and the owner are exempt. |
| `LEECH_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for leech (upload to Telegram), in GB. 0 is off. Sudo and the owner are exempt. |
| `EXTRACT_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for extraction, in GB. 0 is off. Sudo and the owner are exempt. |
| `ARCHIVE_LIMIT` | number, at least 0 | `0` | bot | sudo | Size limit for archiving, in GB. 0 is off. Sudo and the owner are exempt. |
| `STORAGE_LIMIT` | number, at least 0 | `0` | bot | sudo | Free space to keep on disk, in GB. 0 is off. Sudo and the owner are exempt. |
| `DAILY_MIRROR_LIMIT` | number, at least 0 | `0` | bot | sudo | Most a user can mirror in one day, in GB. 0 is off. Sudo and the owner are exempt. |
| `DAILY_LEECH_LIMIT` | number, at least 0 | `0` | bot | sudo | Most a user can leech in one day, in GB. 0 is off. Sudo and the owner are exempt. |
| `TORRENT_TIMEOUT` | integer, at least 0 | `0` | bot | sudo | Seconds a torrent may go without download progress before it is cancelled as dead. 0 is off. |
| `YT_DLP_OPTIONS` | Python dict | — | user, falls back to the bot's | sudo | Extra yt-dlp options, as a Python dict of option names. A user's own are checked against the allowlist when set. |
| `USE_DEFAULT_COOKIE` | bool | `false` | user, falls back to the bot's | sudo | Always use the bot's cookies.txt for yt-dlp, even when the user has their own. Off: the user's own first, then the bot's. |
| `USE_SERVICE_ACCOUNTS` | bool | `false` | bot | sudo | Upload to Google Drive with the service accounts in accounts.zip, rotating on quota errors. |
| `RCLONE_FLAGS` | text | — | user, falls back to the bot's | sudo | Extra rclone flags: key:value pairs separated by \|. |
| `ARIA2C_OPTIONS` | list of `key=value` | — | bot | owner | aria2 daemon options, key=value each, applied at start and to each download. An option you remove or reset stays on until aria2 starts again. |
| `QBIT_OPTIONS` | list of `key=value` | — | bot | owner | qBittorrent preferences, key=value each, applied at start and when changed. One you remove or reset stays on until qBittorrent starts again. |
| `USER_SESSION_CHATS` | list of text | — | bot | owner | Chats the bot's user session may read for any user, by id or username. |
| `USER_SESSION_MAX_CLIENTS` | integer, at least 1 | `8` | bot | owner | Most user-session clients kept connected at once. |
| `USER_SESSION_IDLE` | integer, at least 0 | `600` | bot | owner | Seconds before an idle user-session client disconnects. |
| `USER_SESSION` | text | — | user, falls back to the bot's | owner; write-only secret | The user's own Telegram session string, for private chats and Premium uploads. |
| `USE_HYPER` | bool | `true` | bot | sudo | Use the helper bots for parallel Telegram downloads and uploads. |
| `HYPER_THREADS` | integer, at least 0 | `0` | bot | sudo | Helper clients that share one Telegram download. 0 picks from the number of helpers and CPUs. |
| `HYPER_PIPELINE` | integer, at least 0 | `4` | bot | sudo | Requests in flight per part of a Telegram transfer. |
| `HYPER_CHUNK` | integer, at least 0 | `524288` | bot | sudo | Bytes per Telegram transfer request. |
| `TRANSMISSION_MODE` | one of `both`, `bot`, `user` | `both` | bot | sudo | Which Telegram account moves files: bot, user (the user session) or both (user when it can, else bot). |
| `LEECH_LOG_CHAT` | text | — | bot | sudo | The chat leeched files go to, as chat or chat\|thread. Empty sends them to the task's chat. |
| `EXCLUDED_EXTENSIONS` | text | — | user, falls back to the bot's | sudo | Extensions left out of downloads and extractions, separated by spaces, without the dot. aria2 and !qB files always are. |
| `NAME_SWAP` | text | — | user, falls back to the bot's | sudo | Rename rules, pattern:replacement:count:FLAG, joined by \|. Each applies to the name without its extension. |
| `EQUAL_SPLITS` | bool | `false` | user, falls back to the bot's | sudo | Split a leeched file into parts of equal size rather than of the split size. |
| `LEECH_SPLIT_SIZE` | integer, at least 0 | `2097152000` | user, falls back to the bot's | sudo | The size of each part a leech splits a file into, in bytes. Capped at what the uploading account may send. |
| `AS_DOCUMENT` | bool | `false` | user, falls back to the bot's | sudo | Leech files as documents rather than as media. |
| `THUMBNAIL_LAYOUT` | text | — | user, falls back to the bot's | sudo | The grid of a generated thumbnail, columns x rows, such as 2x2. |
| `AUTO_THUMBNAIL` | bool | `false` | user, falls back to the bot's | sudo | Look up a poster for a leeched video and use it as its thumbnail. Needs TMDB_ACCESS_TOKEN. |
| `FFMPEG_CMDS` | Python dict of lists | — | user, falls back to the bot's | sudo | ffmpeg presets for -ff: a Python dict of name to list of commands. |
| `METADATA` | text | — | user, falls back to the bot's | sudo | Metadata written to every leeched or mirrored video and audio file, key=value joined by \|. |
| `AUDIO_METADATA` | text | — | user, falls back to the bot's | sudo | Metadata written to audio streams, key=value joined by \|. |
| `VIDEO_METADATA` | text | — | user, falls back to the bot's | sudo | Metadata written to video streams, key=value joined by \|. |
| `SUBTITLE_METADATA` | text | — | user, falls back to the bot's | sudo | Metadata written to subtitle streams, key=value joined by \|. |
| `TMDB_ACCESS_TOKEN` | text | — | bot | owner; write-only secret | TMDB read access token, for posters when AUTO_THUMBNAIL is on. |
| `FFMPEG_CORES` | text | `auto` | bot | owner | CPUs ffmpeg and 7z may use: auto (60%), all, N%, N, or a list such as 0-3,5. |
| `ALLOW_USER_FFMPEG` | bool | `false` | bot | owner | Let users write their own ffmpeg commands with -ff. Without it they pick from the bot's presets or their own, which only take safe options. |
| `MEDIA_GROUP` | bool | `false` | user, falls back to the bot's | sudo | Send a leech's split parts as one media group. |
| `LEECH_PREFIX` | text | — | user, falls back to the bot's | sudo | Text put before each leeched file's caption. |
| `LEECH_SUFFIX` | text | — | user, falls back to the bot's | sudo | Text put after each leeched file's caption. |
| `LEECH_CAPTION` | text | — | user, falls back to the bot's | sudo | A caption template for leeched files. |
| `LEECH_FONT` | one of `b`, `i`, `u`, `s`, `code`, `pre`, `blockquote`, `spoiler` | — | user, falls back to the bot's | sudo | The style of a leeched file's caption: b, i, u, s, code, pre, blockquote or spoiler. |
| `LEECH_DUMP_CHATS` | Python dict | — | user, falls back to the bot's | sudo | Named chats for -ud: a Python dict of name to chat or chat\|thread. |
| `SHOW_MEDIAINFO` | bool | `false` | user, falls back to the bot's | sudo | Add a MediaInfo button under leeched files. It runs the mediainfo plugin, so install that first. |
| `SAVE_MODE` | bool | `false` | user, falls back to the bot's | sudo | Save Message copies to your first dump chat instead of your PM. |
| `MIRROR_PREFIX` | text | — | user, falls back to the bot's | sudo | Text put before each mirrored file's name. |
| `MIRROR_SUFFIX` | text | — | user, falls back to the bot's | sudo | Text put after each mirrored file's name, before its extension. |
| `MIRROR_NAME_SWAP` | text | — | user, falls back to the bot's | sudo | Rename rules for mirrors, like NAME_SWAP. Empty uses NAME_SWAP. |
| `GDRIVE_ID` | text | — | user, falls back to the bot's | sudo | The Google Drive folder or drive id mirrors go to. |
| `INDEX_URL` | text | — | user, falls back to the bot's | sudo | The index link of the GDRIVE_ID drive, shown with uploaded files. |
| `STOP_DUPLICATE` | bool | `false` | user, falls back to the bot's | sudo | Refuse a mirror whose name is already in the Drive folder. Uploads with the user's own account (My Account, or mtp:) aren't checked. |
| `IS_TEAM_DRIVE` | bool | `false` | bot | sudo | GDRIVE_ID is a shared drive. |
| `GD_DESP` | text | `Uploaded with RMLX` | bot | sudo | The description given to files uploaded to Google Drive. |
| `DRIVE_CATEGORY_MODE` | bool | `false` | bot | sudo | Let users choose a Drive category for each mirror. |
| `DRIVE_CATEGORY_SA` | text | — | bot | owner | The service account used for the Drive categories. |
| `DRIVE_CAT` | text | — | user, falls back to the bot's | sudo | The user's own Drive categories, name\|drive id\|index url a line. |
| `DRIVE_CAT_MODE` | bool | `false` | user, falls back to the bot's | sudo | Use your own Drive categories, when DRIVE_CATEGORY_MODE is on. |
| `RCLONE_PATH` | text | — | user, falls back to the bot's | sudo | The rclone remote and path mirrors go to, as remote:path. |
| `UPLOAD_PATHS` | Python dict | — | user, falls back to the bot's | sudo | Named destinations for -up: a Python dict of name to remote:path or Drive id. |
| `USER_TOKENS` | bool | `false` | user, falls back to the bot's | sudo | Upload with the user's own token.pickle and rclone.conf rather than the bot's. |
| `SHOW_CLOUD_LINK` | bool | `true` | bot | sudo | Show the cloud link on a finished mirror. |
| `MIRROR_LOG_ID` | text | — | bot | sudo | Chats a finished mirror's message is copied to, by id. |
| `AUTHOR_NAME` | text | `RMLX` | bot | sudo | The author name on Telegraph pages. |
| `AUTHOR_URL` | text | `https://t.me/WZMLX_Updates` | bot | sudo | The author link on Telegraph pages. |
| `AUDIT_KEEP_DAYS` | integer, at least 1 | `90` | bot | owner | Days an audit log entry is kept. |
| `DISABLE_PLUGINS` | bool | `false` | bot | owner | Load no plugins and refuse every change in /plugins. |
| `PLUGIN_INDEXES` | list of text | — | bot | owner | Extra marketplace index.json URLs, separated by spaces, after the official index. |
| `PLUGIN_GITHUB_TOKEN` | text | — | bot | owner; write-only secret | GitHub token for installing plugins from private repositories; sent only to api.github.com. |
| `DISABLE_TORRENTS` | bool | `false` | bot | sudo | Refuse torrents and magnets, and turn off qBittorrent search and its web UI. |
| `DISABLE_LEECH` | bool | `false` | bot | sudo | Refuse leech tasks. |
| `DISABLE_MIRROR` | bool | `false` | bot | sudo | Refuse mirror tasks to Google Drive, rclone, MEGA and YouTube. Uploads to file hosts still work. |
| `DISABLE_BULK` | bool | `false` | bot | sudo | Refuse bulk tasks (-b). |
| `DISABLE_MULTI` | bool | `false` | bot | sudo | Refuse multi-link tasks (-i). |
| `DISABLE_SEED` | bool | `false` | bot | sudo | Refuse seeding after a torrent download (-d). |
| `DISABLE_FF_MODE` | bool | `false` | bot | sudo | Refuse custom ffmpeg commands (-ff). |
| `DISABLE_SCREENSHOTS` | bool | `false` | bot | sudo | Refuse screenshots (-ss). |
| `DISABLE_MEGA` | bool | `false` | bot | sudo | Refuse MEGA links and uploads to MEGA. |
| `DISABLE_JD` | bool | `true` | bot | sudo | Refuse JDownloader downloads. |
| `DISABLE_NZB` | bool | `true` | bot | sudo | Refuse SABnzbd (Usenet) downloads. |
| `DISABLE_SEEDR` | bool | `true` | bot | sudo | Refuse Seedr downloads. |
| `DISABLE_RSS` | bool | `false` | bot | sudo | Turn RSS feeds off. |
| `DISABLE_SEARCH` | bool | `false` | bot | sudo | Turn torrent search off. |
| `DISABLE_STREAM` | bool | `false` | bot | sudo | Turn stream links off. |
| `DISABLE_YTDLP` | bool | `false` | bot | sudo | Refuse yt-dlp tasks. |
| `DISABLE_QBIT` | bool | `false` | bot | sudo | Turn qBittorrent off. Torrents and magnets still work with the other engines. |
| `DISABLE_ARIA2` | bool | `false` | bot | sudo | Turn aria2 off. Its links go to the built-in engines. |
| `DISABLE_RCLONE` | bool | `false` | bot | sudo | Refuse rclone links, uploads and remotes. |
| `DISABLE_GDRIVE` | bool | `false` | bot | sudo | Refuse Google Drive links, uploads and Drive commands. |
| `IMAGES` | list of text | — | bot | sudo | Banner images: https links or Telegram photo ids, sent with start, stats and status. |
| `USE_IMAGES` | bool | `false` | bot | sudo | Send messages with a random banner image from IMAGES. |
| `IMG_SEARCH` | text | — | bot | sudo | Comma-separated keywords whose wallpapers are added to IMAGES at start, such as anime, nature, space. |
| `IMG_PAGE` | integer, at least 1 | `1` | bot | sudo | Result pages fetched for each IMG_SEARCH keyword. |
| `IMG_SOURCES` | list of one of `wallpaperflare`, `wallhaven`, `peapix` | `wallpaperflare` | bot | sudo | Where IMG_SEARCH looks: wallpaperflare, wallhaven, peapix. |
| `DEFAULT_UPLOAD` | one of `gd`, `rc` | `rc` | user, falls back to the bot's | sudo | Where a mirror without -up goes: gd (Google Drive) or rc (rclone). |
| `MEDIA_STORE` | bool | `true` | bot | sudo | Add Save Link and Share buttons under leeched files sent to a dump or log chat. |
| `DELETE_LINKS` | bool | `false` | bot | sudo | Delete the command and the message it replies to when the task ends. |
| `SAFE_MODE` | bool | `false` | bot | sudo | In groups, hide task names, source links and result links: they go to the user's PM only. Leeched files still land in the group unless LEECH_LOG_CHAT is set. |
| `SOURCE_LINK` | bool | `false` | bot | sudo | Add a button with the source link to a finished task. A link that may carry a password or token never gets one. |
| `SAVE_MSG` | bool | `false` | bot | sudo | Add a Save Message button under leeched files the bot sends to a group or channel. |
| `SHOW_EXTRA_CMDS` | bool | `false` | bot | sudo | Add commands that zip or unzip without -z or -e, like /zipmirror and /unzipleech. |
| `CLEAN_LOG_MSG` | bool | `false` | bot | sudo | Delete the Task started messages in the log chat and in PM once the task ends. |
| `EXCEP_CHATS` | list of integer, at least -9223372036854775808 | — | bot | sudo | Chat ids whose tasks don't go to LINKS_LOG_ID, MIRROR_LOG_ID or LEECH_LOG_CHAT. |
| `EXTRA_BUTTONS` | Python dict | — | bot | sudo | Buttons added to every finished task, as a Python dict of button names and links. |
| `INC_TASK_NOTIFY` | bool | `false` | bot | sudo | After a restart, tell each chat which tasks didn't finish. |
| `INC_TASK_RESUME` | bool | `false` | bot | sudo | After a restart, start each unfinished task again. |
| `SET_COMMANDS` | bool | `true` | bot | sudo | Register the bot's command list with Telegram. |
| `TIMEZONE` | text | `Asia/Kolkata` | bot | sudo | Time zone for the restart message, logs and reports, such as Asia/Kolkata. |
| `LINKS_LOG_ID` | integer | — | bot | sudo | Chat id that gets a message for every task started. |
| `THROTTLE_SERVICES` | one of `auto`, `always`, `never` | `auto` | bot | sudo | Pause SABnzbd and JDownloader while ffmpeg runs: auto (on small hosts), always or never. |
| `USER_SESSION_KEY_TTL` | integer, at least 1 | `43200` | bot | owner | Seconds an unlocked user session stays unlocked. |
| `ENABLE_TELEMETRY` | bool | `false` | bot | owner | Send crash reports to the owner's private chat. |
| `PORT` | integer, 1 to 65535 | — | bot | owner | The port the web server listens on. The server starts only when PORT or BASE_URL is set; with only BASE_URL it listens on 8080. |
| `BASE_URL` | text | — | bot | owner | Public URL of the web pages, such as https://example.com or http://ip:port. File selection, stream links and the player use it. A tunnel URL in TUNNEL_URL_FILE takes its place. Without PORT, the first BASE_URL starts the web server only after /restart. |
| `STREAM_BASE_URL` | text | — | bot | owner | Another address for /stream and /dl only, so files from strangers are served away from the pages. Default: BASE_URL. |
| `TRUSTED_PROXIES` | list of text | — | bot | owner | Addresses or ranges, separated by spaces, of the reverse proxies whose X-Forwarded-For header is believed. |
| `CORS_ORIGINS` | list of text | — | bot | owner | Origins, separated by spaces, allowed to call the API from a browser. Empty: none. |
| `WEB_ACCESS_PASSWORD` | text | — | bot | owner; write-only secret | Signs the owner in to the web pages. Kept only as its argon2id hash. Changing it here signs the owner out everywhere and ends their API tokens. |
| `STREAM_PIPELINE` | integer, at least 1 | `8` | bot | sudo | How far a /dl download reads ahead, from 2 to 8. A value outside counts as the nearest of these. Default: 8. |
| `STREAM_CHUNK` | integer, at least 1 | `1048576` | bot | sudo | Largest chunk of a /dl download in bytes: 1048576, or 524288 for any smaller value. Default: 1048576. |
| `STREAM_PER_CLIENT` | integer, at least 1 | `6` | bot | sudo | Concurrent playback streams allowed per bot. Raise for more simultaneous viewers, lower if Telegram floods. Default: 6. |
| `STREAM_GATE` | integer, at least 1 | `96` | bot | sudo | Most requests to Telegram at once for all streams together, at least 8. Default: 96. Read at start. |
| `DAEMON_WEB_UI` | bool | `false` | bot | nobody (`locked`) | Lets the owner open the qBittorrent and SABnzbd web UIs through the bot. Set in config.toml or the environment only. |
| `TUNNEL_URL_FILE` | text | `data/tunnel_url.txt` | bot | nobody (`locked`) | File the cloudflared tunnel writes its URL to; when it holds one, it replaces BASE_URL. |
| `MEGA_EMAIL` | text | — | user, falls back to the bot's | sudo | Mega.nz account email for premium downloads; a user's own overrides it. |
| `MEGA_PASSWORD` | text | — | user, falls back to the bot's | owner; write-only secret | Mega.nz account password for premium downloads; a user's own overrides it. |
| `SEEDR_EMAIL` | text | — | user, falls back to the bot's | sudo | Seedr account email for magnet mirroring; a user's own overrides it. |
| `SEEDR_PASSWORD` | text | — | user, falls back to the bot's | owner; write-only secret | Seedr account password for magnet mirroring; a user's own overrides it. |
| `SEEDR_DELETE_FOLDER` | bool | `false` | user, falls back to the bot's | sudo | Delete the folder from Seedr once its download finishes, so the account does not fill up. |
| `UPHOSTER_SERVICE` | text | `gofile` | user, falls back to the bot's | sudo | File hosts for /uphoster, comma separated: gofile, pixeldrain, buzzheavier, devuploads, vikingfile, streamtape (needs the streamtape plugin), or the name of any uploader plugin. |
| `GOFILE_TOKEN` | text | — | user, falls back to the bot's | owner; write-only secret | Gofile API token for file uploads. |
| `GOFILE_FOLDER_ID` | text | — | user, falls back to the bot's | sudo | Gofile folder id for uploads; empty uploads to the account root. |
| `GOFILE_AUTO_CREATE_FOLDER` | bool | `false` | user, falls back to the bot's | sudo | With no GOFILE_FOLDER_ID, make a folder per upload instead of using the account root. |
| `BUZZHEAVIER_TOKEN` | text | — | user, falls back to the bot's | owner; write-only secret | BuzzHeavier API token (account id) for uploads. |
| `BUZZHEAVIER_FOLDER_ID` | text | — | user, falls back to the bot's | sudo | BuzzHeavier folder id for uploads. |
| `PIXELDRAIN_KEY` | text | — | user, falls back to the bot's | owner; write-only secret | PixelDrain API key for uploads. |
| `DEVUPLOADS_KEY` | text | — | user, falls back to the bot's | owner; write-only secret | DevUploads API key. |
| `DEVUPLOADS_FOLDER` | text | — | user, falls back to the bot's | sudo | DevUploads folder id; empty uploads to root. |
| `VIKINGFILE_HASH` | text | — | user, falls back to the bot's | owner; write-only secret | VikingFile user hash for uploads. |
| `VIKINGFILE_FOLDER` | text | — | user, falls back to the bot's | sudo | VikingFile folder name or path; empty uploads to root. |
| `STREAMTAPE_LOGIN` | text | — | user, falls back to the bot's | owner; write-only secret | Streamtape API login for uploads, from Account Settings on the site; needs the streamtape plugin. |
| `STREAMTAPE_KEY` | text | — | user, falls back to the bot's | owner; write-only secret | Streamtape API key, from Account Settings on the site; needs the streamtape plugin. |
| `CLONE_CONTENT_TYPE` | one of `all`, `doc`, `med` | `all` | user, falls back to the bot's | sudo | Restrict /clone to documents only, media only, or everything. |
| `CLONE_DUMP_CHATS` | Python dict | — | user, falls back to the bot's | sudo | Default destinations for /clone when -ud is not given: a Python dict of name to chat or chat\|thread. |
| `CLONE_EXCLUDED_EXTENSIONS` | text | — | user, falls back to the bot's | sudo | Extensions skipped by /clone only, separated by spaces; independent of the leech list. |
| `CLONE_FILTERS` | Python dict | — | user, falls back to the bot's | sudo | Regex applied to every /clone task: a Python dict where mn keeps matching names, xn drops them, and mc and xc do the same against the caption. |
| `YT_DESP` | text | `Uploaded with RMLX` | user, falls back to the bot's | sudo | Description for YouTube uploads. Default: Uploaded with RMLX. |
| `YT_TAGS` | list of text | `telegram bot youtube` | user, falls back to the bot's | sudo | Tags for YouTube uploads, as a list. |
| `YT_CATEGORY_ID` | integer, at least 1 | `22` | user, falls back to the bot's | sudo | YouTube video category id. Default: 22 (People & Blogs). |
| `YT_PRIVACY_STATUS` | one of `public`, `private`, `unlisted` | `unlisted` | user, falls back to the bot's | sudo | YouTube upload privacy: public, private or unlisted. Default: unlisted. |
| `CLONE_TG_LIMIT` | integer, at least 0 | `10000` | bot | sudo | Most messages one /clone range may copy. 0 is no cap. Default: 10000. |
| `JD_EMAIL` | text | — | bot | sudo | JDownloader account email for premium downloads. |
| `JD_PASS` | text | — | bot | owner; write-only secret | JDownloader account password. |
| `USENET_SERVERS` | Python list of server dicts | — | bot | owner; write-only secret | Usenet servers: a Python list of dicts, each with name, host, port, username, password, connections and, if you want, other SABnzbd server options such as ssl. |
| `SABNZBD_OPTIONS` | list of `key=value` | — | bot | owner | SABnzbd [misc] options, key=value each, checked against an allowlist when applied. An option you remove or reset may stay on until SABnzbd starts again. |
| `HYDRA_IP` | text | — | bot | owner | Hydra API IP address for NZB search. |
| `HYDRA_API_KEY` | text | — | bot | owner; write-only secret | Hydra API key for NZB search. |
| `CPU_LIMIT` | integer, at least 0 | `20` | bot | sudo | CPU limit percentage for background services (SABnzbd, JDownloader); 0 is no cap. Default: 20. |
| `RCLONE_SERVE_URL` | text | — | bot | owner | Public URL for rclone serve, such as http://ip; uploads under it get its link. |
| `RCLONE_SERVE_PORT` | integer, 1 to 65535 | `8081` | bot | owner | Port for rclone serve. Default: 8081. |
| `RCLONE_SERVE_USER` | text | — | bot | owner | Username for rclone serve authentication. |
| `RCLONE_SERVE_PASS` | text | — | bot | owner; write-only secret | Password for rclone serve authentication. |
| `RSS_CHAT` | text | — | bot | sudo | Chat id for RSS feed notifications. |
| `RSS_DELAY` | integer, at least 1 | `600` | bot | sudo | RSS feed check interval in seconds. Default: 600. |
| `RSS_SIZE_LIMIT` | number, at least 0 | `0` | bot | sudo | RSS download size limit in GB. 0 is unlimited. |
| `SEARCH_API_LINK` | text | — | bot | sudo | Search API app URL for multi-search. |
| `SEARCH_LIMIT` | integer, at least 0 | `0` | bot | sudo | Most search results per site. 0 is the API's own limit. |
| `SEARCH_PLUGINS` | list of text | — | bot | owner | qBittorrent search plugin URLs, installed at the first search after a start or a change. |
| `AI_PROVIDER` | one of ``, `claude`, `openai-compat` | `` | bot | owner | The AI provider: claude or openai-compat. Empty turns AI off. |
| `AI_BASE_URL` | text | — | bot | nobody (`locked`) | The AI provider's address. Unset is https://api.anthropic.com for claude; openai-compat needs one. |
| `AI_MODEL` | text | `claude-opus-5-5` | bot | owner | The model for conversations and multi-step requests. |
| `AI_FAST_MODEL` | text | `claude-haiku-5-5` | bot | owner | The model for one-shot jobs: file names, explanations. |
| `AI_API_KEY` | text | — | user, falls back to the bot's | owner; write-only secret | The AI provider's API key. A user's own key is used for their requests and isn't counted in the budgets. |
| `AI_ENABLED` | bool | `false` | user, falls back to the bot's | sudo | Turns the AI assistant on. |
| `AI_CHAT` | bool | `false` | bot | sudo | Plain text in the bot's PM goes to the AI. |
| `AI_AUTO_RUN` | bool | `false` | user, falls back to the bot's | sudo | The AI starts a task without asking, on the first step of a request only. |
| `AI_CLEAN_NAMES` | bool | `false` | user, falls back to the bot's | sudo | The AI tidies uploaded file names. |
| `AI_USER_DAILY_TOKENS` | integer, at least 1000 | `100000` | bot | sudo | AI tokens each user may spend a day. |
| `AI_BOT_DAILY_TOKENS` | integer, at least 1000 | `1000000` | bot | owner | AI tokens the whole bot may spend a day. |
| `ENABLE_MCP` | bool | `false` | bot | owner | Serves the MCP endpoint /mcp for API tokens. |
| `UPDATE_URL` | text | `https://github.com/SilentDemonSD/RMLX/releases/latest/download/` | bot | nobody (`locked`) | Where /restart update fetches signed releases (SHA256SUMS, its .minisig and the archives). Empty turns it off. |
| `MEM_BUDGET` | integer, at least 0 | `0` | bot | sudo | MiB that HyperDL's chunk buffers may hold at once; one request over it still runs alone. 0 is 15 % of the container's memory limit, between 48 and 512 MiB. Read at start. |
| `MEM_DEEP_STATS` | bool | `false` | bot | sudo | /memory also counts tasks, pooled clients, open sessions, loaded plugins and cached files. |
