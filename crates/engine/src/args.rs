//! Reads the `/mirror`, `/leech` and clone argument strings exactly as WZML-X does, shared by Telegram, web and AI.
//! `parse`, `parse_with`: first line against a flag table; `Args`: link, flags and `-ff` values, whose `Display`
//! parses back identically.

use std::collections::BTreeMap;
use std::fmt;

pub mod link;
pub mod task;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Optional,
    Valued,
}

pub const FLAGS: &[(&str, Kind)] = &[
    ("-s", Kind::Bool),
    ("-j", Kind::Bool),
    ("-f", Kind::Bool),
    ("-fd", Kind::Bool),
    ("-fu", Kind::Bool),
    ("-hl", Kind::Bool),
    ("-doc", Kind::Bool),
    ("-med", Kind::Bool),
    ("-ut", Kind::Bool),
    ("-bt", Kind::Bool),
    ("-yt", Kind::Bool),
    ("-ad", Kind::Bool),
    ("-rd", Kind::Bool),
    ("-b", Kind::Optional),
    ("-e", Kind::Optional),
    ("-z", Kind::Optional),
    ("-d", Kind::Optional),
    ("-sv", Kind::Optional),
    ("-ss", Kind::Optional),
    ("-stream", Kind::Optional),
    ("-seedr", Kind::Optional),
    ("-i", Kind::Valued),
    ("-sp", Kind::Valued),
    ("link", Kind::Valued),
    ("-n", Kind::Valued),
    ("-m", Kind::Valued),
    ("-meta", Kind::Valued),
    ("-up", Kind::Valued),
    ("-ud", Kind::Valued),
    ("-gc", Kind::Valued),
    ("-rcf", Kind::Valued),
    ("-au", Kind::Valued),
    ("-ap", Kind::Valued),
    ("-h", Kind::Valued),
    ("-t", Kind::Valued),
    ("-ca", Kind::Valued),
    ("-cv", Kind::Valued),
    ("-ns", Kind::Valued),
    ("-tl", Kind::Valued),
    ("-ff", Kind::Valued),
    ("-opt", Kind::Valued),
];

pub const CLONE_FLAGS: &[(&str, Kind)] = &[
    ("link", Kind::Valued),
    ("-i", Kind::Valued),
    ("-b", Kind::Optional),
    ("-n", Kind::Valued),
    ("-up", Kind::Valued),
    ("-gc", Kind::Valued),
    ("-rcf", Kind::Valued),
    ("-sync", Kind::Bool),
    ("-ud", Kind::Valued),
    ("-ct", Kind::Valued),
    ("-ex", Kind::Valued),
    ("-mn", Kind::Valued),
    ("-xn", Kind::Valued),
    ("-mc", Kind::Valued),
    ("-xc", Kind::Valued),
    ("-fwd", Kind::Bool),
];

fn flag(token: &str, flags: &[(&'static str, Kind)]) -> Option<(&'static str, Kind)> {
    flags.iter().find(|(name, _)| *name == token).copied()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    On,
    Text(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Args {
    pub link: String,
    pub flags: BTreeMap<&'static str, Value>,
    pub ff: Vec<String>,
}

fn strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

fn open(value: &str) -> bool {
    let value = strip(value);
    value.starts_with('[') && !value.ends_with(']')
}

#[must_use]
pub fn parse(text: &str) -> Args {
    parse_with(text, FLAGS)
}

#[must_use]
pub fn parse_with(text: &str, flags: &'static [(&'static str, Kind)]) -> Args {
    let items: Vec<&str> = text.split('\n').next().unwrap_or_default().split(' ').collect();
    let mut args = Args::default();
    let mut start = None;
    let mut i = 0;
    while i < items.len() {
        let Some((part, kind)) = flag(items[i], flags) else {
            i += 1;
            continue;
        };
        start.get_or_insert(i);
        if kind == Kind::Bool || (kind == Kind::Optional && i + 1 == items.len()) {
            args.flags.insert(part, Value::On);
        } else {
            let mut sub: Vec<&str> = Vec::new();
            for &item in &items[i + 1..] {
                if flag(item, flags).is_some() {
                    if part == "-gc" && item == "-gc" {
                        sub.push(item);
                        continue;
                    }
                    if sub.is_empty() {
                        if kind == Kind::Optional {
                            args.flags.insert(part, Value::On);
                        }
                        break;
                    }
                    if !open(&sub.join(" ")) {
                        break;
                    }
                }
                sub.push(item);
            }
            if !sub.is_empty() {
                let value = sub.join(" ");
                i += sub.len();
                match part {
                    "link" => args.link = value,
                    "-ff" => args.ff.push(value),
                    _ => {
                        args.flags.insert(part, Value::Text(value));
                    }
                }
            }
        }
        i += 1;
    }
    match start {
        Some(0) => {}
        Some(start) => args.link = items[..start].join(" "),
        None => args.link = items.join(" "),
    }
    args
}

impl fmt::Display for Args {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keyword = self.link.split(' ').any(|token| flag(token, FLAGS).is_some());
        let mut parts: Vec<String> = Vec::new();
        if !keyword && !self.link.is_empty() {
            parts.push(self.link.clone());
        }
        let mut last = None;
        let mut put = |name: &str, value: &Value| {
            let part = match value {
                Value::On => name.to_owned(),
                Value::Text(text) => format!("{name} {text}"),
            };
            match value {
                Value::Text(text) if open(text) => last = Some(part),
                _ => parts.push(part),
            }
        };
        if keyword {
            put("link", &Value::Text(self.link.clone()));
        }
        for (name, value) in &self.flags {
            put(name, value);
        }
        for value in &self.ff {
            put("-ff", &Value::Text(value.clone()));
        }
        parts.extend(last);
        f.write_str(&parts.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    use proptest::prelude::*;

    use super::{Args, CLONE_FLAGS, FLAGS, Value, parse, parse_with};

    fn args(link: &str, flags: &[(&'static str, Option<&str>)], ff: &[&str]) -> Args {
        let flags = flags.iter().map(|(n, v)| (*n, v.map_or(Value::On, |v| Value::Text(v.into()))));
        Args { link: link.into(), flags: BTreeMap::from_iter(flags), ff: ff.iter().map(|&v| v.into()).collect() }
    }

    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static [(&'static str, Option<&'static str>)],
        &'static [&'static str],
    );

    const CASES: &[Case] = &[
        ("-s", "http://x -s", "http://x", &[("-s", None)], &[]),
        ("-s", "-s http://x", "", &[("-s", None)], &[]),
        ("-j", "x -j", "x", &[("-j", None)], &[]),
        ("-f", "x -f", "x", &[("-f", None)], &[]),
        ("-fd", "x -fd y", "x", &[("-fd", None)], &[]),
        ("-fu", "x -fu", "x", &[("-fu", None)], &[]),
        ("-hl", "x -hl", "x", &[("-hl", None)], &[]),
        ("-doc", "x -doc", "x", &[("-doc", None)], &[]),
        ("-med", "x -med", "x", &[("-med", None)], &[]),
        ("-ut", "x -ut", "x", &[("-ut", None)], &[]),
        ("-bt", "x -bt", "x", &[("-bt", None)], &[]),
        ("-yt", "x -yt", "x", &[("-yt", None)], &[]),
        ("-ad", "x -ad", "x", &[("-ad", None)], &[]),
        ("-rd", "x -rd", "x", &[("-rd", None)], &[]),
        ("-b", "-b", "", &[("-b", None)], &[]),
        ("-b", "-b 2:3 -m f", "", &[("-b", Some("2:3")), ("-m", Some("f"))], &[]),
        ("-e", "x -e -z", "x", &[("-e", None), ("-z", None)], &[]),
        ("-e", "x -e secret pw", "x", &[("-e", Some("secret pw"))], &[]),
        ("-z", "-z http://x", "", &[("-z", Some("http://x"))], &[]),
        ("-z", "x -z pw -z", "x", &[("-z", None)], &[]),
        ("-z", "x -z ", "x", &[("-z", Some(""))], &[]),
        ("-d", "x -d 0.5:60", "x", &[("-d", Some("0.5:60"))], &[]),
        ("-sv", "x -sv 60:4", "x", &[("-sv", Some("60:4"))], &[]),
        ("-ss", "x -ss", "x", &[("-ss", None)], &[]),
        ("-stream", "x -stream 3 -s", "x", &[("-stream", Some("3")), ("-s", None)], &[]),
        ("-seedr", "magnet:?x -seedr", "magnet:?x", &[("-seedr", None)], &[]),
        ("-i", "x -i 3", "x", &[("-i", Some("3"))], &[]),
        ("-i", "x -i", "x", &[], &[]),
        ("-sp", "x -sp 2g -doc", "x", &[("-sp", Some("2g")), ("-doc", None)], &[]),
        ("link", "-n my link here", "here", &[("-n", Some("my"))], &[]),
        ("link", "a b -z link c", "a b", &[("-z", None)], &[]),
        ("-n", "x  -n  new name -z", "x ", &[("-n", Some(" new name")), ("-z", None)], &[]),
        ("-n", "x -n [a] b -z c", "x", &[("-n", Some("[a] b -z c"))], &[]),
        ("-n", "x -n [a -z b] -e", "x", &[("-n", Some("[a -z b]")), ("-e", None)], &[]),
        ("-n", "x -n -z", "x", &[("-z", None)], &[]),
        ("-m", "x -m folder name", "x", &[("-m", Some("folder name"))], &[]),
        ("-meta", "x -meta title=a|artist=b", "x", &[("-meta", Some("title=a|artist=b"))], &[]),
        ("-up", "x -up remote:dir -sync", "x", &[("-up", Some("remote:dir -sync"))], &[]),
        ("-ud", "x -ud -1001|7", "x", &[("-ud", Some("-1001|7"))], &[]),
        ("-gc", "x -gc a -gc b -z", "x", &[("-gc", Some("a -gc b")), ("-z", None)], &[]),
        ("-rcf", "x -rcf --buffer-size:8M|key", "x", &[("-rcf", Some("--buffer-size:8M|key"))], &[]),
        ("-au", "x -au me -ap pass word", "x", &[("-au", Some("me")), ("-ap", Some("pass word"))], &[]),
        ("-ap", "x -ap", "x", &[], &[]),
        ("-h", "x -h key: value key1: value1", "x", &[("-h", Some("key: value key1: value1"))], &[]),
        ("-t", "x -t none", "x", &[("-t", Some("none"))], &[]),
        ("-ca", "x -ca mp3", "x", &[("-ca", Some("mp3"))], &[]),
        ("-cv", "x -cv mp4", "x", &[("-cv", Some("mp4"))], &[]),
        ("-ns", "x -ns a:b|c:d", "x", &[("-ns", Some("a:b|c:d"))], &[]),
        ("-tl", "x -tl 2x2", "x", &[("-tl", Some("2x2"))], &[]),
        ("-opt", "x -opt {'format': 'b'} -z", "x", &[("-opt", Some("{'format': 'b'}")), ("-z", None)], &[]),
        ("-ff", "x -ff sub -ff audio", "x", &[], &["sub", "audio"]),
        ("-ff", "x -ff [\"-i a -c copy b\"]", "x", &[], &["[\"-i a -c copy b\"]"]),
    ];

    #[test]
    fn every_flag_has_a_case() {
        let covered: HashSet<&str> = CASES.iter().map(|c| c.0).collect();
        let missing: Vec<&str> = FLAGS.iter().map(|f| f.0).filter(|f| !covered.contains(f)).collect();
        assert!(missing.is_empty(), "no case for {missing:?}");
        for &(_, text, link, flags, ff) in CASES {
            assert_eq!(parse(text), args(link, flags, ff), "{text:?}");
        }
    }

    #[test]
    fn only_the_first_line_is_read_and_unknown_flags_are_text() {
        assert_eq!(parse("a -sync -c b\n-z"), args("a -sync -c b", &[], &[]));
        assert_eq!(parse(""), Args::default());
        assert_eq!(parse("-n [a -z"), args("", &[("-n", Some("[a -z"))], &[]));
    }

    #[test]
    fn clone_flags_parse_against_the_clone_table() {
        assert_eq!(
            parse_with("t.me/c/1/5-9 -ud chan -fwd -mn ^a", CLONE_FLAGS),
            args("t.me/c/1/5-9", &[("-ud", Some("chan")), ("-fwd", None), ("-mn", Some("^a"))], &[])
        );
        assert_eq!(parse("x -fwd"), args("x -fwd", &[], &[]));
    }

    fn tokens() -> impl Strategy<Value = String> {
        let words = FLAGS.iter().map(|f| f.0).chain(["", "[", "]", "[x", "x]", "[x]", "x", "-c", "\x1f"]);
        prop::collection::vec(prop::sample::select(words.collect::<Vec<_>>()), 0..14).prop_map(|t| t.join(" "))
    }

    proptest! {
        #[test]
        fn parse_print_parse_is_stable(text in tokens()) {
            let parsed = parse(&text);
            prop_assert_eq!(parse(&parsed.to_string()), parsed, "{}", text);
        }

        #[test]
        fn parsing_never_panics(text in ".*") {
            let parsed = parse(&text);
            prop_assert_eq!(parse(&parsed.to_string()), parsed);
        }
    }
}
