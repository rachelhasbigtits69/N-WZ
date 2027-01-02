//! Tells what a link names, matching WZML-X. `classify`: the `Source`, or `None` for the usage page; `telegram`:
//! message links; `is_magnet`, `is_mega_link`, `is_url`, `is_gdrive_id`, `is_rclone_path`: link tests.

use rmlx_types::{ChatRef, Secret, Source};

#[must_use]
pub fn classify(link: &str) -> Option<Source> {
    let starts = ["https://t.me/", "https://telegram.me/", "https://telegram.dog/", "https://telegram.space/"];
    if starts.into_iter().chain(["tg://openmessage?user_id="]).any(|s| link.starts_with(s)) {
        return telegram(link);
    }
    if is_magnet(link) {
        return Some(Source::Magnet(link.into()));
    }
    if matches!(link, "rcl" | "gdl") {
        return None;
    }
    if is_rclone_path(link) {
        return Some(Source::RclonePath(link.into()));
    }
    if link.contains("drive.google.com") || link.contains("drive.usercontent.google.com") || is_gdrive_id(link) {
        return Some(Source::GDriveId(link.into()));
    }
    if is_mega_link(link) {
        return Some(Source::MegaLink(Secret::new(link)));
    }
    is_url(link).then(|| Source::Url(Secret::new(link)))
}

fn telegram(link: &str) -> Option<Source> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (chat, rest): (Result<i64, &str>, &str) = match link.strip_prefix("tg://openmessage?user_id=") {
        Some(rest) => {
            let (user, rest) = rest.split_once("&message_id=")?;
            (Ok(digits(user).then(|| user.parse().ok())??), rest)
        }
        None => {
            let path = link.strip_prefix("https://")?;
            let path = ["t.me/", "telegram.me/", "telegram.dog/", "telegram.space/"]
                .into_iter()
                .find_map(|host| path.strip_prefix(host))?;
            let (chat, rest) = path.strip_prefix("c/").and_then(tg_path).or_else(|| tg_path(path))?;
            (if digits(chat) { Ok(format!("-100{chat}").parse().ok()?) } else { Err(chat) }, rest)
        }
    };
    let id = &rest[..rest.find(|c: char| !c.is_ascii_digit() && c != '-').unwrap_or(rest.len())];
    if id.contains('-') {
        return None;
    }
    let message = id.parse().ok()?;
    Some(match chat {
        Ok(chat) => Source::TgMessage { chat: ChatRef { chat, thread: None }, message, last: None },
        Err(username) => Source::TgPublic { username: username.into(), message, last: None },
    })
}

fn tg_path(path: &str) -> Option<(&str, &str)> {
    let (chat, rest) = path.split_once('/')?;
    let id = |s: &str| s.starts_with(|c: char| c.is_ascii_digit() || c == '-');
    if let Some((topic, after)) = rest.split_once('/')
        && !topic.is_empty()
        && id(after)
    {
        return (!chat.is_empty()).then_some((chat, after));
    }
    (!chat.is_empty() && id(rest)).then_some((chat, rest))
}

fn is_magnet(link: &str) -> bool {
    let Some(rest) = link.strip_prefix("magnet:?") else { return false };
    let line = rest.split('\n').next().unwrap_or_default();
    ["xt=urn:btih:", "xt=urn:btmh:"].into_iter().any(|p| {
        line.match_indices(p)
            .any(|(i, _)| line[i + p.len()..].bytes().take(32).filter(u8::is_ascii_alphanumeric).count() == 32)
    })
}

fn is_mega_link(link: &str) -> bool {
    let rest = match link.split_once(':') {
        Some((scheme, rest))
            if scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) =>
        {
            rest
        }
        _ => link,
    };
    let host = rest.strip_prefix("//").and_then(|r| r.split(['/', '?', '#']).next()).unwrap_or_default();
    matches!(host.to_lowercase().trim_start_matches("www."), "mega.nz" | "mega.co.nz")
}

#[must_use]
pub fn is_url(link: &str) -> bool {
    if link.starts_with('/') {
        return false;
    }
    let schemes = ["rtmp://", "rtmps://", "mms://", "rtsp://", "http://", "https://", "ftp://"];
    let rest = schemes.into_iter().find_map(|s| link.strip_prefix(s)).unwrap_or(link);
    let userinfo = || {
        let (user, after) = rest.split_once(':')?;
        let (password, host) = after.split_once('@')?;
        let fine = |s: &str| !s.is_empty() && !s.contains('/');
        (fine(user) && fine(password)).then_some(host)
    };
    host_then_rest(rest) || userinfo().is_some_and(host_then_rest)
}

fn host_then_rest(s: &str) -> bool {
    let run = s.find(|c: char| c == '/' || c == ':' || c.is_whitespace()).unwrap_or(s.len());
    let has_dot = |h: &str| h.char_indices().any(|(i, c)| c == '.' && i > 0 && i + 1 < h.len());
    s[..run].match_indices(['?', '#']).map(|(i, _)| i).chain([run]).any(|end| has_dot(&s[..end]) && url_tail(&s[end..]))
}

fn url_tail(mut t: &str) -> bool {
    if let Some(port) = t.strip_prefix(':') {
        let digits = port.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return false;
        }
        t = &port[digits..];
    }
    if t.starts_with('/') {
        return true;
    }
    if let Some(query) = t.strip_prefix('?') {
        t = query.trim_start_matches(|c: char| c != '#' && !c.is_whitespace());
    }
    if let Some(fragment) = t.strip_prefix('#') {
        t = fragment.trim_start_matches(|c| c != '\n');
    }
    t.is_empty() || t == "\n"
}

#[must_use]
pub(crate) fn is_gdrive_id(v: &str) -> bool {
    let id = ["tp:", "sa:", "mtp:"].into_iter().find_map(|p| v.strip_prefix(p)).unwrap_or(v);
    let chars = id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    v == "gdl" || (chars && matches!(id.len(), 19 | 33)) || (id == "root" && !v.starts_with("sa:"))
}

#[must_use]
pub(super) fn is_rclone_path(v: &str) -> bool {
    let remote = |v: &str| {
        let Some((name, path)) = v.split_once(':') else { return false };
        !["magnet:", "mtp:", "sa:", "tp:"].into_iter().any(|p| v.starts_with(p))
            && !name.is_empty()
            && !name.starts_with(['-', ' '])
            && !name.ends_with(' ')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "_. -".contains(c))
            && !path.contains("//")
            && !path.contains('\n')
    };
    v == "rcl" || remote(v) || v.strip_prefix("mrcc:").is_some_and(remote)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use rmlx_types::{ChatRef, Secret, Source};

    use super::{classify, is_gdrive_id, is_rclone_path};

    #[test]
    fn every_kind_of_link_is_classified() {
        let url = |s: &str| Some(Source::Url(Secret::new(s)));
        let message =
            |chat, message| Some(Source::TgMessage { chat: ChatRef { chat, thread: None }, message, last: None });
        let magnet = "magnet:?dn=x&xt=urn:btih:0123456789abcdef0123456789ABCDEF";
        let cases = [
            ("https://example.com/a b?c#d", url("https://example.com/a b?c#d")),
            ("ftp://u:p@files.example.org:21/x", url("ftp://u:p@files.example.org:21/x")),
            ("example.com", url("example.com")),
            ("a.b#x y", url("a.b#x y")),
            (magnet, Some(Source::Magnet(magnet.into()))),
            ("https://t.me/c/123/45", message(-100_123, 45)),
            ("https://t.me/c/123/7/45?single", message(-100_123, 45)),
            ("tg://openmessage?user_id=99&message_id=5", message(99, 5)),
            ("https://t.me/rmlx/7/45", Some(Source::TgPublic { username: "rmlx".into(), message: 45, last: None })),
            ("remote:dir/file", Some(Source::RclonePath("remote:dir/file".into()))),
            ("mrcc:main:x", Some(Source::RclonePath("mrcc:main:x".into()))),
            ("1AbCdEfGhIjKlMnOpQrStUvWxYz012345", Some(Source::GDriveId("1AbCdEfGhIjKlMnOpQrStUvWxYz012345".into()))),
            (
                "https://drive.google.com/file/d/x/view",
                Some(Source::GDriveId("https://drive.google.com/file/d/x/view".into())),
            ),
            ("https://www.MEGA.nz/file/x#k", Some(Source::MegaLink(Secret::new("https://www.MEGA.nz/file/x#k")))),
        ];
        for (link, source) in cases {
            assert_eq!(classify(link), source, "{link:?}");
        }
        let refused =
            ["", "x", " http://a.b", "/etc/passwd", "rcl", "gdl", "https://t.me/c/1/5-9", "https://t.me/rmlx", "a.b x"];
        for link in refused {
            assert_eq!(classify(link), None, "{link:?}");
        }
        assert_eq!(classify("magnet:?xt=urn:btih:short"), None);
    }

    #[test]
    fn links_are_told_apart_as_wzml_x_does() {
        assert!(
            is_gdrive_id("1AbCdEfGhIjKlMnOpQrStUvWxYz012345") && is_gdrive_id("tp:root") && !is_gdrive_id("sa:root")
        );
        assert!(is_rclone_path("remote:") && is_rclone_path("mrcc:my remote:a/b") && is_rclone_path("rcl"));
        assert!(!is_rclone_path("magnet:?xt") && !is_rclone_path("https://x.y/z") && !is_rclone_path(" r:x"));
    }

    proptest! {
        #[test]
        fn classifying_never_panics(text in r"(https://t\.me/(c/)?|tg://openmessage\?user_id=|magnet:\?xt=urn:btih:|mrcc:)?.{0,40}") {
            let _ = classify(&text);
        }
    }
}
