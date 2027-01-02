//! Parses `/stream` arguments and Telegram message links. `Args::parse`: flags, links and name; `seconds`: sums `d h m
//! s` durations; `TgLink::parse`: private or public message ranges; `count`, `ids`: range size and capped ids;
//! `is_telegram_link`: link check.

use rmlx_engine::args::link::is_url;

const TG_LINKS: &[&str] = &[
    "https://t.me/",
    "https://telegram.me/",
    "https://telegram.dog/",
    "https://telegram.space/",
    "tg://openmessage?user_id=",
];

pub(crate) fn is_telegram_link(text: &str) -> bool {
    TG_LINKS.iter().any(|prefix| text.starts_with(prefix))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Args {
    pub link: Option<String>,
    pub poster: Option<String>,
    pub playlist: bool,
    pub merge: bool,
    pub delete: bool,
    pub ttl: u64,
    pub urls: Vec<String>,
    pub name: String,
}

impl Args {
    #[must_use]
    pub fn parse(parts: &[&str]) -> Self {
        let mut args = Self {
            link: None,
            poster: None,
            playlist: false,
            merge: false,
            delete: false,
            ttl: 0,
            urls: Vec::new(),
            name: String::new(),
        };
        let (mut words, mut poster_next, mut ttl_next) = (Vec::new(), false, false);
        for part in parts {
            if poster_next {
                poster_next = false;
                if is_telegram_link(part) || is_url(part) {
                    args.poster = Some((*part).to_owned());
                    continue;
                }
            } else if ttl_next {
                ttl_next = false;
                let seconds = seconds(part);
                if seconds > 0 {
                    args.ttl = seconds;
                    continue;
                }
            }
            match *part {
                "-t" | "-thumb" => poster_next = true,
                "-ttl" | "-expire" => ttl_next = true,
                "-pl" | "-playlist" => args.playlist = true,
                "-m" | "-merge" => args.merge = true,
                "-d" | "-del" | "-delete" => args.delete = true,
                _ if is_telegram_link(part) => {
                    if args.link.is_none() {
                        args.link = Some((*part).to_owned());
                    }
                }
                _ if is_url(part) => args.urls.push((*part).to_owned()),
                _ => words.push((*part).to_owned()),
            }
        }
        args.name = words.join(" ").trim().to_owned();
        args
    }
}

fn seconds(text: &str) -> u64 {
    fn factor(unit: u8) -> u64 {
        match unit {
            b'd' => 86_400,
            b'h' => 3_600,
            b'm' => 60,
            _ => 1,
        }
    }
    let bytes = text.as_bytes();
    let (mut total, mut at): (u64, usize) = (0, 0);
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && bytes[at].is_ascii_digit() {
            at += 1;
        }
        if let Some(&unit) = bytes.get(at)
            && matches!(unit, b'd' | b'h' | b'm' | b's')
        {
            let value = text[start..at].parse::<u64>().unwrap_or(u64::MAX);
            total = total.saturating_add(value.saturating_mul(factor(unit)));
            at += 1;
        }
    }
    total
}

#[derive(Debug, Clone, PartialEq)]
pub struct TgLink {
    pub chat: LinkChat,
    pub start: i64,
    pub end: i64,
    pub private: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LinkChat {
    Id(i64),
    Username(String),
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn digits(text: &str) -> Option<i64> {
    is_digits(text).then(|| text.parse().ok()).flatten()
}

fn range(segment: &str) -> Option<(i64, i64)> {
    let (start, end) = match segment.split_once('-') {
        Some((start, end)) => (digits(start)?, digits(end)?),
        None => {
            let start = digits(segment)?;
            (start, start)
        }
    };
    Some((start.min(end), start.max(end)))
}

impl TgLink {
    #[must_use]
    pub fn parse(link: &str) -> Option<Self> {
        let link = link.trim();
        if let Some(rest) = link.strip_prefix("tg://openmessage?user_id=") {
            let (user, rest) = rest.split_once('&')?;
            let (start, end) = range(rest.strip_prefix("message_id=")?)?;
            let user = digits(user)?;
            return Some(Self { chat: LinkChat::Id(user), start, end, private: true });
        }
        let rest = link.strip_prefix("https://")?;
        let (host, path) = rest.split_once('/')?;
        if !matches!(host, "t.me" | "telegram.me" | "telegram.dog" | "telegram.space") || path.contains(['?', '#']) {
            return None;
        }
        let path = path.strip_suffix('/').unwrap_or(path);
        if let Some(after) = path.strip_prefix("c/") {
            let (group, rest) = after.split_once('/')?;
            if !is_digits(group) {
                return None;
            }
            let chat: i64 = format!("-100{group}").parse().ok()?;
            let (start, end) = topic_and_start(rest)?;
            return Some(Self { chat: LinkChat::Id(chat), start, end, private: false });
        }
        let (username, rest) = path.split_once('/')?;
        let chat = match digits(username) {
            Some(id) => LinkChat::Id(id),
            None => LinkChat::Username(username.to_owned()),
        };
        let (start, end) = topic_and_start(rest)?;
        Some(Self { chat, start, end, private: false })
    }

    #[must_use]
    pub fn count(&self) -> i64 {
        self.end.saturating_sub(self.start) + 1
    }

    #[must_use]
    pub fn ids(&self, cap: i64) -> Vec<i64> {
        let end = if cap > 0 && self.count() > cap { self.start + cap - 1 } else { self.end };
        (self.start..=end).collect()
    }
}

fn topic_and_start(rest: &str) -> Option<(i64, i64)> {
    match rest.split_once('/') {
        Some((topic, start)) => {
            digits(topic)?;
            range(start)
        }
        None => range(rest),
    }
}

#[cfg(test)]
mod tests {
    use super::{Args, LinkChat, TgLink, seconds};

    fn parse(text: &str) -> Args {
        Args::parse(&text.split_whitespace().collect::<Vec<_>>())
    }

    #[test]
    fn args_parse_as_wzml_x() {
        let args = parse("-t https://t.me/c/1/2 -ttl 1d https://t.me/c/5/9");
        assert_eq!(args.poster.as_deref(), Some("https://t.me/c/1/2"));
        assert_eq!(args.ttl, 86_400);
        assert_eq!(args.link.as_deref(), Some("https://t.me/c/5/9"));
        assert_eq!((args.urls.as_slice(), args.name.as_str()), (&[] as &[String], ""));

        let args = parse("-pl My Show https://t.me/c/5/9-12");
        assert!(args.playlist);
        assert_eq!(args.name, "My Show");
        assert_eq!(args.link.as_deref(), Some("https://t.me/c/5/9-12"));

        let args = parse("-ttl x https://t.me/c/5/9");
        assert_eq!((args.ttl, args.name.as_str()), (0, "x"));
        assert_eq!(args.link.as_deref(), Some("https://t.me/c/5/9"));

        let args = parse("-t notalink");
        assert_eq!((args.poster, args.name.as_str()), (None, "notalink"));

        let args = parse("https://t.me/c/1/2 https://t.me/c/3/4");
        assert_eq!(args.link.as_deref(), Some("https://t.me/c/1/2"));
        assert!(args.urls.is_empty());

        let args = parse("-d https://host.example/stream/abc");
        assert!(args.delete);
        assert_eq!(args.urls, ["https://host.example/stream/abc".to_owned()]);

        assert_eq!(seconds("1d2h3m"), 93_780);

        let link = TgLink::parse("https://t.me/c/123/45-40").unwrap();
        assert_eq!((link.start, link.end, link.chat, link.private), (40, 45, LinkChat::Id(-100_123), false));
        let link = TgLink::parse("https://t.me/somechan/7/9").unwrap();
        assert_eq!((link.start, link.end, link.chat.clone()), (9, 9, LinkChat::Username("somechan".to_owned())));
        let link = TgLink::parse("tg://openmessage?user_id=9&message_id=3").unwrap();
        assert_eq!((link.chat, link.start, link.end, link.private), (LinkChat::Id(9), 3, 3, true));
        assert!(TgLink::parse("https://t.me/c/1/2?x=1").is_none());
    }
}
