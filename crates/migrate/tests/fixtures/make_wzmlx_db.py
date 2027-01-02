"""Writes the two synthetic WZML-X databases the importer is tested on (architecture §15.5), as canonical Extended
JSON: `{collection: [document, ...]}`.

Usage: python make_wzmlx_db.py <WZML-X checkout> <output folder>

The documents have the shapes WZML-X's own code writes, without running it (WZML-X's package needs pyrogram and a
live bot to import): `db_handler.py` (`DbManager`), `startup.py:261-285` (`save_settings`, every `Config` key) and,
for the older layout, the same files before commit 5e3455e. The `Config` keys and defaults are read from the
checkout's `config_manager.py`, so a key WZML-X adds shows up here and fails the key test until it is handled.
Everything is fixed, so running it twice gives the same bytes. No real data ever goes in.
"""

import ast
import json
import sys
from base64 import b64encode
from hashlib import sha256
from pathlib import Path

BOT = 7000000001
OTHER_BOT = 7000000002
OWNER = 6000000001
SUDO = 6000000002
AUTHORIZED = 6000000003
BLACKLISTED_UNTIL = 6000000004
BLACKLISTED = 6000000005
TOKEN_USER = 6000000006
LOGIN_USER = 6000000007
SESSION_USER = 6000000008
LDUMP_USER = 6000000009
TOPICS_CHAT = -1001000000001
CHAT = -1001000000002


class Bin(bytes):
    pass


def partition(bot_id):
    # tg_client.py:14-19
    return "p_" + sha256(b"wzmlx_v3_db_partition_salt" + str(bot_id).encode()).hexdigest()[:24]


def config_defaults(wzmlx):
    """`Config.get_all()` (config_manager.py:9-204) with the class's defaults."""
    tree = ast.parse((Path(wzmlx) / "bot/core/config_manager.py").read_text(encoding="utf-8"))
    config = next(n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == "Config")
    out = {}
    for node in config.body:
        if isinstance(node, ast.Assign) and isinstance(node.targets[0], ast.Name):
            out[node.targets[0].id] = eval(compile(ast.Expression(node.value), "config_manager.py", "eval"))
    return out


def deploy_config():
    """`config.py`'s variables (db_handler.py:72-83)."""
    return {
        "BOT_TOKEN": f"{BOT}:AAfixture-not-a-real-token",
        "OWNER_ID": OWNER,
        "TELEGRAM_API": 12345,
        "TELEGRAM_HASH": "0123456789abcdef0123456789abcdef",
        "DATABASE_URL": "mongodb://fixture.invalid",
        "ENABLE_SHELL": True,
        "STATUS_LIMIT": 4,
        "QUEUE_ALL": 3,
        "LEECH_DUMP_CHAT": "-100777",
        "AUTHOR_NAME": "Deploy",
        "LOGIN_PASS": "fixture-pass",
        "VERIFY_TIMEOUT": 3600,
        "UPSTREAM_REPO": "https://example.invalid/wzml-x",
    }


def runtime_config(defaults, old):
    """`settings.config`: every key, as `save_settings` writes it after the owner changed some at runtime."""
    config = dict(defaults)
    config.update(deploy_config())
    for key in ("LEECH_DUMP_CHAT", "ENABLE_SHELL"):
        config.pop(key)
    config.update(
        {
            "STATUS_LIMIT": 6,
            "AUTHOR_NAME": "Fixture",
            "MEGA_PASSWORD": "hunter2",
            "ARCHIVE_LIMIT": 50,
            "LEECH_LOG_CHAT": "" if old else "-100777",
            "YT_DLP_OPTIONS": {"format": "best"},
        }
    )
    if old:
        # A key older versions kept in `Config` (deprecations.py:7).
        config["LEECH_DUMP_CHAT"] = "-100888"
    return config


def files(owner):
    return {
        "THUMBNAIL": Bin(b"\xff\xd8\xff\xe0 thumbnail of " + str(owner).encode()),
        "RCLONE_CONFIG": Bin(b"[remote]\ntype = drive\n"),
        "TOKEN_PICKLE": Bin(b"\x80\x04 pickle"),
        "USER_COOKIE_FILE": Bin(b"# Netscape HTTP Cookie File\n"),
    }


def users():
    """`users.<part>` (db_handler.py:140-191, chat_permission.py:78-216, services.py:122-154)."""
    return [
        {"_id": OWNER, "RCLONE_FLAGS": "--fast-list", "AS_DOCUMENT": True},
        {"_id": SUDO, "SUDO": True, "YT_DLP_OPTIONS": {"format": "bv*+ba"}, "LEECH_PREFIX": "@me",
         "YT_DESP": "Sudo's uploads", **files(SUDO)},
        {"_id": AUTHORIZED, "AUTH": True, "DEFAULT_LANG": "bn", "BOT_PM": True, **files(AUTHORIZED)},
        {"_id": BLACKLISTED_UNTIL, "BLACKLIST": 1893456000.5},
        {"_id": BLACKLISTED, "BLACKLIST": True},
        {"_id": TOKEN_USER, "VERIFY_TOKEN": "6f1c2d3e-0000-4000-8000-000000000001", "VERIFY_TIME": 1765000000.25},
        {"_id": LOGIN_USER, "VERIFY_TOKEN": "Fixture-Pass", "AUTH": True},
        {
            "_id": SESSION_USER,
            # session_crypt.py:79-91
            "USER_SESSION": {
                "v": 1,
                "kdf": "scrypt",
                "n": 32768,
                "r": 8,
                "p": 1,
                "salt": "2ZnMzL5V0ByN86BQjAvqVg==",
                "nonce": "TVVlU4MTnoa5IvQI",
                "ct": "94TstlT0+K8TokcvDW5HY6qxRS7sMgw+hPOS4VHUsd3hOTEpzPKmnQRq",
            },
            "VERIFY_TOKEN": "6f1c2d3e-0000-4000-8000-000000000002",
        },
        {"_id": LDUMP_USER, "ldump": "-100123456789", "METADATA_CMDS": "-map 0"},
        {"_id": TOPICS_CHAT, "AUTH": True, "thread_ids": [3, 7]},
        {"_id": CHAT, "AUTH": True},
    ]


def tasks(old):
    links = [("https://example.com/file.bin", CHAT, AUTHORIZED, "/mirror", 41),
             ("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567", SUDO, SUDO, "/leech", 42)]
    if old:
        # Before 5e3455e: `{"_id": link, "cid", "tag"}` (db_handler.py at 5e3455e^, 183-188).
        return [{"_id": link, "cid": cid, "tag": f"@user{user}"} for link, cid, user, _, _ in links]
    # db_handler.py:213-233
    return [
        {
            "_id": f"{n:032x}",
            "cid": cid,
            "tag": f"@user{user}",
            "link": link,
            "command": command,
            "user_id": user,
            "reply_to_msg_id": reply,
            "dump_msg_id": 0,
        }
        for n, (link, cid, user, command, reply) in enumerate(links, 1)
    ]


def sabnzbd_ini():
    """The whole ini `settings.nzb` holds (`db_handler.py:131-137`), with its old bot-token-derived key."""
    return Bin(
        b"[misc]\n"
        b"bandwidth_max = 50M\n"
        b"direct_unpack = 0\n"
        b"script_dir = /x\n"
        b"api_key = abc\n"
        b"[servers]\n"
        b"[[main]]\n"
        b"host = news.example.com\n"
        b"connections = 8\n"
        b"port = 563\n"
        b"username = u\n"
        b'password = "s3cretpw"\n'
        b"[[backup]]\n"
        b"host = news2.example.com\n"
        b"port = 119\n"
        b"[[empty]]\n"
        b"host = \n"
    )


def database(defaults, old):
    me = str(BOT) if old else partition(BOT)
    other = str(OTHER_BOT) if old else partition(OTHER_BOT)
    one = lambda doc: [{"_id": me, **doc}]
    return {
        "settings.deployConfig": one(deploy_config()),
        "settings.config": one(runtime_config(defaults, old))
        + [{"_id": other, "BOT_TOKEN": f"{OTHER_BOT}:BBsecond-bot", "STATUS_LIMIT": 9}],
        "settings.aria2c": one({"max-connection-per-server": "16", "split": "10", "seed-ratio": "1.0"}),
        "settings.qbittorrent": one({"MaxRatio": 1.5, "DHT": True, "max_ratio_act": 1}),
        "settings.files": one(
            {
                "accounts__zip": Bin(b"PK\x03\x04 accounts"),
                "__netrc": Bin(b"machine example.com login me password pw\n"),
                "config__py": Bin(b"BOT_TOKEN = ''\n"),
                "rclone__conf": Bin(b"[bot]\ntype = drive\n"),
            }
        ),
        "settings.nzb": one({"SABnzbd__ini": sabnzbd_ini()}),
        f"users.{me}": users(),
        f"users.{other}": [{"_id": 6000000099, "SUDO": True}],
        # rss.py's `rss_dict[user][title]`
        f"rss.{me}": [
            {
                "_id": SUDO,
                "Feed One": {
                    "link": "https://example.com/feed.xml",
                    "last_feed": "https://example.com/item/1",
                    "last_title": "Item 1",
                    "inf": [["720p"]],
                    "exf": [],
                    "paused": False,
                    "command": "/mirror",
                    "sensitive": False,
                    "tag": "@sudo",
                },
            }
        ],
        f"tasks.{me}": tasks(old),
        # db_handler.py:243-263, 347-373
        f"streams.{me}": [
            {"_id": "stream-token-one", "cid": CHAT, "mid": 100},
            {"_id": "stream-token-two", "cid": CHAT, "mid": 101, "exp": 1893456000, "pl": "playlist-token", "pi": 0},
        ],
        f"playlists.{me}": [
            {
                "_id": "playlist-token",
                "name": "Season 1",
                "items": ["stream-token-two"],
                "merged": False,
                "durs": [60],
                "trims": [0],
                "purl": None,
                "pcid": None,
                "pmid": None,
                "exp": 1893456000,
            }
        ],
        f"plugins.{me}": [{"_id": "imdb", "enabled": True, "config": {"template": "default"}}],
        f"pm_users.{me}": [{"_id": SUDO}, {"_id": 1234}],
    }


def extjson(value):
    """pymongo's encoding: an int is Int32 when it fits, else Int64; a float is a double."""
    if isinstance(value, Bin):
        return {"$binary": {"base64": b64encode(value).decode(), "subType": "00"}}
    if isinstance(value, bool) or value is None or isinstance(value, str):
        return value
    if isinstance(value, int):
        return {"$numberInt" if -(2**31) <= value < 2**31 else "$numberLong": str(value)}
    if isinstance(value, float):
        return {"$numberDouble": repr(value)}
    if isinstance(value, dict):
        return {k: extjson(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [extjson(v) for v in value]
    raise TypeError(type(value))


def main():
    wzmlx, out = sys.argv[1], Path(sys.argv[2])
    defaults = config_defaults(wzmlx)
    for name, old in (("wzmlx-partitioned.json", False), ("wzmlx-bot-id.json", True)):
        text = json.dumps(extjson(database(defaults, old)), indent=1, ensure_ascii=False) + "\n"
        (out / name).write_bytes(text.encode())


if __name__ == "__main__":
    main()
