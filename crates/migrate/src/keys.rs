//! What becomes of each WZML-X key RMLX doesn't declare. `Fate`: mapped by the importer or dropped; `fate`: looks a
//! key up. A `Dropped` entry wins over a declared setting.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fate {
    Mapped,
    Dropped(&'static str),
}

const KEYS: &[(&str, Fate)] = &[
    ("SUDO", Fate::Mapped),
    ("AUTH", Fate::Mapped),
    ("BLACKLIST", Fate::Mapped),
    ("VERIFY_TOKEN", Fate::Mapped),
    ("VERIFY_TIME", Fate::Mapped),
    ("thread_ids", Fate::Mapped),
    ("THUMBNAIL", Fate::Mapped),
    ("RCLONE_CONFIG", Fate::Mapped),
    ("TOKEN_PICKLE", Fate::Mapped),
    ("USER_COOKIE_FILE", Fate::Mapped),
    ("ldump", Fate::Mapped),
    ("is_sudo", Fate::Dropped("set from SUDO_USERS at each WZML-X start; RMLX reads SUDO_USERS itself")),
    ("is_auth", Fate::Dropped("set from AUTHORIZED_CHATS at each WZML-X start; RMLX reads it itself")),
    ("METADATA_CMDS", Fate::Dropped("deprecated; WZML-X deletes it too (deprecations.py:15)")),
    ("LEECH_DUMP_CHAT", Fate::Mapped),
    ("USER_SESSION", Fate::Mapped),
    (
        "usess",
        Fate::Dropped("WZML-X's old plain session, kept unused; WZML-X asks to set it again (deprecations.py:11)"),
    ),
    (
        "ALLDEBRID_API_KEY",
        Fate::Dropped(
            "a setting of the alldebrid plugin (api_key): install it from the official index and set it there; the value isn't copied",
        ),
    ),
    (
        "ALLDEBRID_NO_SEED_TIMEOUT",
        Fate::Dropped(
            "a setting of the alldebrid plugin (no_seed_timeout): install it from the official index and set it there; the value isn't copied",
        ),
    ),
    (
        "REAL_DEBRID_API",
        Fate::Dropped(
            "a setting of the real_debrid plugin (api_key): install it from the official index and set it there; the value isn't copied",
        ),
    ),
    (
        "DEBRID_LINK_API",
        Fate::Dropped(
            "a setting of the debrid_link plugin (api_key): install it from the official index and set it there; the value isn't copied",
        ),
    ),
    (
        "FILELION_API",
        Fate::Dropped(
            "a setting of the direct_links plugin (filelion_api): install it from the official index and set it there; the value isn't copied",
        ),
    ),
    ("GOFILE_API", Fate::Mapped),
    ("BUZZHEAVIER_API", Fate::Mapped),
    (
        "INSTADL_API",
        Fate::Dropped(
            "a setting of the direct_links plugin (instadl_api): install it from the official index and set it there; the value isn't copied",
        ),
    ),
    (
        "IMDB_TEMPLATE",
        Fate::Dropped(
            "a setting of the imdb plugin (template): install it from the official index and set it there; the value isn't copied",
        ),
    ),
    (
        "STREAMWISH_API",
        Fate::Dropped(
            "a setting of the direct_links plugin (streamwish_api): install it from the official index and set it there; the value isn't copied",
        ),
    ),
    ("UPSTREAM_REPO", Fate::Dropped("RMLX updates by its release image, not from a repository (§14)")),
    ("UPSTREAM_BRANCH", Fate::Dropped("RMLX updates by its release image, not from a repository (§14)")),
    ("ENABLE_TELEMETRY", Fate::Dropped("RMLX's crash reporter is off until the owner turns it on (§16)")),
    ("WEB_PINCODE", Fate::Dropped("file selection is a Telegram WebApp, with no PIN (§15.4)")),
];

pub(crate) fn fate(key: &str) -> Option<Fate> {
    KEYS.iter().find(|(name, _)| *name == key).map(|&(_, fate)| fate)
}

#[cfg(test)]
mod tests {
    use rmlx_types::{pages, settings};

    use super::fate;
    use crate::Wzmlx;

    #[test]
    fn every_menu_key_is_declared_or_a_file() {
        let declared: Vec<String> = settings().into_iter().map(|s| s.key).collect();
        let user = pages::USER_PAGES.iter().flat_map(|p| p.keys.iter().copied());
        let bot = pages::ON_OFF.iter().chain(pages::LIMITS.iter().map(|(k, _)| k)).chain(pages::RESTART).copied();
        for key in user.chain(bot).chain(pages::NO_RESET.iter().copied()) {
            let file = pages::USER_FILES.iter().any(|(name, _)| *name == key);
            assert!(declared.iter().any(|k| k == key) || file, "{key}");
        }
    }

    #[test]
    fn every_fixture_key_is_known() {
        let declared: Vec<String> = settings().into_iter().map(|s| s.key).collect();
        for text in [
            include_str!("../tests/fixtures/wzmlx-partitioned.json"),
            include_str!("../tests/fixtures/wzmlx-bot-id.json"),
        ] {
            let wzmlx = Wzmlx::from_fixture(text).unwrap();
            let keyed = ["settings.config", "settings.deployConfig"]
                .into_iter()
                .chain(wzmlx.names().filter(|name| name.starts_with("users.")));
            let names: Vec<String> = keyed.map(str::to_owned).collect();
            for name in names {
                for key in wzmlx.docs(&name).iter().flat_map(|doc| doc.keys()).filter(|key| *key != "_id") {
                    assert!(declared.contains(key) || fate(key).is_some(), "{name}: {key} isn't handled");
                }
            }
        }
    }

    #[test]
    fn every_wzmlx_key_has_a_home() {
        let declared: Vec<String> = settings().into_iter().map(|s| s.key).collect();
        let lost: Vec<&str> = include_str!("../tests/fixtures/wzmlx-keys.txt")
            .lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .filter(|key| {
                let file = pages::USER_FILES.iter().any(|(name, _)| name == key);
                !(declared.iter().any(|k| k == key) || file || fate(key).is_some())
            })
            .collect();
        assert!(lost.is_empty(), "no home: {lost:?}");
    }
}
