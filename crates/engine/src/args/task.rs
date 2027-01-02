//! Turns parsed flags into a task's options. `Args::task`: the `Mapped` result, or `BadFlag` naming the first bad
//! value; `size`, `chat`, `target`: values; `leech_dest`, `mirror_dest`: `-up`; `headers`: `-h`; `ffmpeg`: `-ff`;
//! `dict`: `-opt`, never evaluated.

use std::collections::BTreeMap;
use std::str::FromStr;

use rmlx_types::{
    Archive, BasicAuth, BulkRange, ChatRef, Destination, EngineHint, Ffmpeg, Force, SampleVideo, Screenshots, Secret,
    Seed, TaskOptions, TgTarget, Transmission, UploadAs,
    py_literal::{self, PyValue},
};
use thiserror::Error;

use super::link::{is_gdrive_id, is_rclone_path};
use super::{Args, Value, strip};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("bad value for {flag}")]
pub struct BadFlag {
    pub flag: &'static str,
}

impl BadFlag {
    pub const KEY: &'static str = "args.bad_value";
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mapped {
    pub opts: TaskOptions,
    pub dest: Destination,
    pub engine: EngineHint,
}

impl Args {
    fn on(&self, flag: &str) -> bool {
        match self.flags.get(flag) {
            Some(Value::On) => true,
            Some(Value::Text(text)) => !text.is_empty(),
            None => false,
        }
    }

    fn text(&self, flag: &str) -> Option<&str> {
        match self.flags.get(flag) {
            Some(Value::Text(text)) if !text.is_empty() => Some(text),
            _ => None,
        }
    }

    fn optional<T>(&self, flag: &'static str, f: impl FnOnce(Option<&str>) -> Option<T>) -> Result<Option<T>, BadFlag> {
        let value = match self.flags.get(flag) {
            None => return Ok(None),
            Some(Value::On) => None,
            Some(Value::Text(text)) if text.is_empty() && !matches!(flag, "-d" | "-b") => return Ok(None),
            Some(Value::Text(text)) => Some(text.as_str()),
        };
        f(value).map(Some).ok_or(BadFlag { flag })
    }

    pub fn task(&self, leech: bool) -> Result<Mapped, BadFlag> {
        let bad = |flag| BadFlag { flag };
        let dump = self.text("-ud").map(|v| target(v, false).ok_or(bad("-ud"))).transpose()?;
        let mut transmission = [("-hl", Transmission::Hybrid), ("-ut", Transmission::User), ("-bt", Transmission::Bot)]
            .into_iter()
            .find_map(|(flag, mode)| self.on(flag).then_some(mode));
        let up = self.text("-up");
        let dest = if self.on("-yt") {
            Destination::YouTube
        } else if leech {
            let up = up.map(|v| leech_dest(v).ok_or(bad("-up"))).transpose()?;
            transmission = transmission.or(up.as_ref().and_then(|(mode, _)| *mode));
            Destination::Telegram { chat: dump, copy: up.map(|(_, copy)| copy), pm: None }
        } else {
            up.map_or(Some(Destination::GDrive { id: None, index: None }), mirror_dest).ok_or(bad("-up"))?
        };
        let ap = self.text("-ap").map(Secret::new);
        let opts = TaskOptions {
            upload_as: if self.on("-doc") {
                Some(UploadAs::Document)
            } else {
                self.on("-med").then_some(UploadAs::Media)
            },
            select: self.on("-s"),
            join: self.on("-j"),
            stream: self.optional("-stream", |v| v.map_or(Some(1), int).filter(|n| *n > 0))?,
            sample_video: self.optional("-sv", |v| {
                let Some(v) = v else { return Some(SampleVideo::default()) };
                let mut parts = v.split(':');
                let seconds = match parts.next() {
                    Some("") | None => None,
                    Some(s) => Some(int(s)?),
                };
                let part_seconds = match parts.next() {
                    Some(s) => Some(int(s)?),
                    None => None,
                };
                Some(SampleVideo { seconds, part_seconds })
            })?,
            screenshots: self.optional("-ss", |v| {
                let count = match v {
                    Some(v) => Some(int(v)?),
                    None => None,
                };
                Some(Screenshots { count })
            })?,
            force: Force { run: self.on("-f"), download: self.on("-fd"), upload: self.on("-fu") },
            transmission,
            debrid: self.on("-ad"),
            real_debrid: self.on("-rd"),
            seed: self.optional("-d", |v| {
                let (ratio, minutes) = halves(v.unwrap_or_default());
                let ratio = if ratio.is_empty() { None } else { Some(float(ratio).filter(|r| *r >= 0.0)?) };
                let minutes = if minutes.is_empty() { None } else { Some(int(minutes)?) };
                Some(Seed { ratio, minutes })
            })?,
            bulk: self.optional("-b", |v| {
                let (start, end) = halves(v.unwrap_or_default());
                let at = |s: &str| {
                    if s.is_empty() {
                        Some(None)
                    } else {
                        int::<i64>(s).map(|n| u32::try_from(n).ok().filter(|n| *n > 0))
                    }
                };
                Some(BulkRange { start: at(start)?, end: at(end)? })
            })?,
            extract: self.optional("-e", |v| Some(Archive { password: v.map(Secret::new) }))?,
            compress: self.optional("-z", |v| Some(Archive { password: v.map(Secret::new) }))?,
            multi: self.text("-i").and_then(int::<i64>).map_or(0, |n| u32::try_from(n.max(0)).unwrap_or(u32::MAX)),
            split_size: self
                .text("-sp")
                .map(|v| if v.bytes().all(|b| b.is_ascii_digit()) { v.parse().ok() } else { size(v) }.ok_or(bad("-sp")))
                .transpose()?
                .filter(|n| *n > 0),
            name: self.text("-n").map(Into::into),
            folder: self.text("-m").map(|m| m.trim_end_matches('/')).filter(|m| !m.is_empty()).map(Into::into),
            merge: None,
            metadata: self.text("-meta").map(Into::into),
            category: self.text("-gc").map(Into::into),
            rclone_flags: self.text("-rcf").map(Into::into),
            sync: self.on("-sync"),
            ytdlp_options: self.text("-opt").map(|t| dict(t).then(|| t.to_owned()).ok_or(bad("-opt"))).transpose()?,
            auth: (self.on("-au") || ap.is_some())
                .then(|| BasicAuth { user: self.text("-au").map(Into::into), password: ap }),
            headers: self.text("-h").map(|v| headers(v).ok_or(bad("-h"))).transpose()?.unwrap_or_default(),
            thumbnail: self.text("-t").map(Into::into),
            convert_audio: self.text("-ca").map(Into::into),
            convert_video: self.text("-cv").map(Into::into),
            name_swap: self.text("-ns").map(Into::into),
            thumbnail_layout: self.text("-tl").map(Into::into),
            ffmpeg: ffmpeg(&self.ff).ok_or(bad("-ff"))?,
            provider: BTreeMap::new(),
        };
        let engine = if self.on("-seedr") { EngineHint::Named("seedr".into()) } else { EngineHint::Auto };
        Ok(Mapped { opts, dest, engine })
    }
}

fn halves(v: &str) -> (&str, &str) {
    let mut parts = v.split(':');
    let first = parts.next().unwrap_or_default();
    match (parts.next(), parts.next()) {
        (Some(second), None) => (first, second),
        _ => (first, ""),
    }
}

fn int<T: FromStr>(s: &str) -> Option<T> {
    strip(s).parse().ok()
}

fn float(s: &str) -> Option<f64> {
    strip(s).parse().ok().filter(|f: &f64| f.is_finite())
}

fn size(v: &str) -> Option<u64> {
    let v = v.to_lowercase();
    let Some((n, shift)) = [('k', 10), ('m', 20), ('g', 30), ('t', 40)]
        .into_iter()
        .find_map(|(unit, shift)| v.split_once(unit).map(|(n, _)| (n, shift)))
    else {
        return Some(0);
    };
    let bytes = float(n)? * (1_u64 << shift) as f64;
    (0.0..u64::MAX as f64).contains(&bytes).then_some(bytes as u64)
}

fn chat(v: &str) -> Option<ChatRef> {
    let (chat, thread) = v.split_once('|').unwrap_or((v, ""));
    let (chat, thread) = (strip(chat), strip(thread));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(chat.trim_start_matches('-')) {
        return None;
    }
    Some(ChatRef { chat: chat.parse().ok()?, thread: if digits(thread) { thread.parse().ok() } else { None } })
}

fn target(v: &str, up: bool) -> Option<TgTarget> {
    let v = strip(v);
    if v.is_empty() {
        return None;
    }
    if up && v.eq_ignore_ascii_case("pm") {
        return Some(TgTarget::Pm);
    }
    if let Some(chat) = chat(v) {
        return Some(TgTarget::Chat(chat));
    }
    let Some(name) = v.strip_prefix('@') else { return Some(TgTarget::Named(v.into())) };
    let (name, thread) = name.split_once('|').map_or((name, None), |(n, t)| (n, strip(t).parse().ok()));
    let name = strip(name);
    (!name.is_empty()).then(|| TgTarget::Username { name: name.into(), thread })
}

fn leech_dest(v: &str) -> Option<(Option<Transmission>, TgTarget)> {
    let modes = [("b:", Transmission::Bot), ("u:", Transmission::User), ("h:", Transmission::Hybrid)];
    match modes.into_iter().find_map(|(prefix, mode)| v.strip_prefix(prefix).map(|rest| (mode, rest))) {
        Some((mode, rest)) => Some((Some(mode), target(rest, true)?)),
        None => Some((None, target(v, true)?)),
    }
}

fn mirror_dest(v: &str) -> Option<Destination> {
    match v {
        "gd" => Some(Destination::GDrive { id: None, index: None }),
        "rc" => Some(Destination::Rclone { path: None }),
        "mega" | "mega:" => Some(Destination::Mega),
        "gdl" | "rcl" => Some(Destination::Named(v.into())),
        _ if is_gdrive_id(v) => Some(Destination::GDrive { id: Some(v.into()), index: None }),
        _ if is_rclone_path(v) => Some(Destination::Rclone { path: Some(v.trim_matches('/').into()) }),
        _ => Some(Destination::Named(v.into())),
    }
}

fn headers(v: &str) -> Option<Vec<(String, Secret)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    for word in v.split(' ').filter(|w| !w.is_empty()) {
        if let Some(name) = word.strip_suffix(':') {
            out.push((name.into(), String::new()));
            continue;
        }
        match out.last_mut() {
            Some((_, value)) => {
                if !value.is_empty() {
                    value.push(' ');
                }
                value.push_str(word);
            }
            None => {
                let (name, value) = word.split_once(':')?;
                out.push((name.into(), value.into()));
            }
        }
    }
    out.into_iter().map(|(name, value)| (!name.is_empty()).then(|| (name, Secret::new(value)))).collect()
}

fn ffmpeg(values: &[String]) -> Option<Option<Ffmpeg>> {
    let (mut presets, mut list) = (Vec::<String>::new(), None);
    for value in values {
        if strip(value).starts_with('[') {
            list = Some(value.as_str());
            presets.clear();
        } else if list.is_some() {
            return None;
        } else if !presets.contains(value) {
            presets.push(value.clone());
        }
    }
    match list {
        Some(list) => Some(Some(python_strings(list)?).filter(|c: &Vec<String>| !c.is_empty()).map(Ffmpeg::Commands)),
        None => Some((!presets.is_empty()).then_some(Ffmpeg::Presets(presets))),
    }
}

fn python_strings(list: &str) -> Option<Vec<String>> {
    let mut chars = strip(list).strip_prefix('[')?.strip_suffix(']')?.chars().peekable();
    let mut out = Vec::new();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(quote) = chars.next() else { return Some(out) };
        if !matches!(quote, '"' | '\'') {
            return None;
        }
        let mut item = String::new();
        loop {
            match chars.next()? {
                c if c == quote => break,
                '\\' => item.push(match chars.next()? {
                    'n' => '\n',
                    't' => '\t',
                    c @ ('\\' | '\'' | '"') => c,
                    _ => return None,
                }),
                c => item.push(c),
            }
        }
        out.push(item);
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        match chars.next() {
            None => return Some(out),
            Some(',') => {}
            Some(_) => return None,
        }
    }
}

fn dict(text: &str) -> bool {
    matches!(py_literal::parse(text), Ok(PyValue::Dict(_)))
}

#[cfg(test)]
mod tests;
