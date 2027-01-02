//! Turns text a user sends into the stored setting value; nothing is ever evaluated, dicts go through a literal
//! reader. `value`: parses by key and kind; `split_size`: size with unit, capped at Premium's limit; `metadata`,
//! `dict`, `ffmpeg`, `clone_filters`, `drive_cats`, `dump_chats`, `dest`: per-format readers and checks; `repr`:
//! writes Python literals back; `Bad`: why refused.

use rmlx_telegram::pool::PREMIUM_SPLIT;
use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{Kind, OptionValue};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Bad(pub(super) &'static str, pub(super) Vec<(&'static str, String)>);

fn bad<T>(key: &'static str) -> Result<T, Bad> {
    Err(Bad(key, Vec::new()))
}

fn bad_with<T>(key: &'static str, name: &'static str, value: impl Into<String>) -> Result<T, Bad> {
    Err(Bad(key, vec![(name, value.into())]))
}

pub(super) const DICTS: &[&str] = &["YT_DLP_OPTIONS", "FFMPEG_CMDS", "UPLOAD_PATHS", "DRIVE_CAT", "LEECH_DUMP_CHATS"];

pub(super) fn value(key: &str, text: &str, kind: &Kind) -> Result<OptionValue, Bad> {
    let words = |items: Vec<String>, sep: &str| match kind {
        Kind::List(_) => OptionValue::List(items.into_iter().map(OptionValue::Str).collect()),
        _ => OptionValue::Str(items.join(sep)),
    };
    Ok(match key {
        "LEECH_SPLIT_SIZE" => OptionValue::Int(split_size(text)?),
        "EXCLUDED_EXTENSIONS" | "CLONE_EXCLUDED_EXTENSIONS" => {
            words(text.split_whitespace().map(|x| x.trim_start_matches('.').to_lowercase()).collect(), " ")
        }
        "YT_TAGS" => words(text.split(',').map(str::trim).filter(|t| !t.is_empty()).map(Into::into).collect(), ","),
        "CLONE_CONTENT_TYPE" => match text.trim().to_lowercase().as_str() {
            "media" | "medias" | "med" => OptionValue::Str("med".into()),
            t @ ("doc" | "all") => OptionValue::Str(t.into()),
            _ => return bad("content_type"),
        },
        "YT_CATEGORY_ID" => OptionValue::Int(text.trim().parse().or_else(|_| bad("category_id"))?),
        "YT_PRIVACY_STATUS" => match text.trim().to_lowercase().as_str() {
            t @ ("public" | "private" | "unlisted") => OptionValue::Str(t.into()),
            _ => return bad("privacy"),
        },
        k if k.ends_with("METADATA") => {
            metadata(text).map_or_else(|| bad("metadata"), |_| Ok(OptionValue::Str(text.to_owned())))?
        }
        "DRIVE_CAT" => OptionValue::Str(drive_cat_lines(&drive_cats(dict(key, text, "not_dict")?)?)),
        "FFMPEG_CMDS" => OptionValue::Str(repr(&PyValue::Dict(ffmpeg(dict(key, text, "not_dict")?)?))),
        "CLONE_DUMP_CHATS" => OptionValue::Str(repr(&PyValue::Dict(dict(key, text, "clone_dict")?))),
        "CLONE_FILTERS" => OptionValue::Str(repr(&PyValue::Dict(clone_filters(dict(key, text, "filters_dict")?)?))),
        _ => match kind {
            Kind::Int { .. } => OptionValue::Int(text.trim().parse().or_else(|_| bad("number"))?),
            Kind::Float { .. } => OptionValue::Float(text.trim().parse().or_else(|_| bad("number"))?),
            Kind::Python(_) => OptionValue::Str(repr(&PyValue::Dict(dict(key, text, "not_dict")?))),
            Kind::List(_) => words(text.split_whitespace().map(Into::into).collect(), " "),
            _ => OptionValue::Str(text.to_owned()),
        },
    })
}

fn split_size(text: &str) -> Result<i64, Bad> {
    let text = text.trim().to_lowercase();
    let bytes = if text.bytes().all(|b| b.is_ascii_digit()) && !text.is_empty() {
        text.parse::<u64>().ok()
    } else {
        [('k', 10), ('m', 20), ('g', 30), ('t', 40)].into_iter().find_map(|(unit, shift)| {
            let n: f64 = text.split_once(unit)?.0.trim().parse().ok()?;
            let bytes = n * (1_u64 << shift) as f64;
            (bytes.is_finite() && bytes >= 0.0).then_some(bytes as u64)
        })
    };
    match bytes.filter(|&b| b > 0) {
        Some(b) => Ok(i64::try_from(b.min(PREMIUM_SPLIT)).unwrap_or(i64::MAX)),
        None => bad("split_size"),
    }
}

pub(super) fn metadata(text: &str) -> Option<Vec<(String, String)>> {
    let (mut parts, mut current) = (Vec::new(), String::new());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                chars.next();
                current.push('|');
            }
            '|' => parts.push(std::mem::take(&mut current)),
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    let mut pairs = Vec::new();
    for part in parts {
        let Some((key, value)) = part.split_once('=') else { continue };
        set(&mut pairs, key.trim().to_owned(), value.trim().to_owned());
    }
    (!pairs.is_empty()).then_some(pairs)
}

pub(super) fn dict(key: &str, text: &str, not_dict: &'static str) -> Result<Vec<(PyValue, PyValue)>, Bad> {
    let text = text.trim();
    if !(text.starts_with('{') && text.ends_with('}')) {
        return bad(not_dict);
    }
    let squeezed;
    let text = if matches!(key, "CLONE_DUMP_CHATS" | "CLONE_FILTERS") {
        text
    } else {
        squeezed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        &squeezed
    };
    match py_literal::parse(text) {
        Ok(PyValue::Dict(pairs)) if pairs.iter().all(|(k, _)| k.as_str().is_some()) => Ok(pairs),
        _ => bad(not_dict),
    }
}

pub(super) fn ffmpeg(pairs: Vec<(PyValue, PyValue)>) -> Result<Vec<(PyValue, PyValue)>, Bad> {
    for (name, cmds) in &pairs {
        let name = name.as_str().unwrap_or_default();
        let PyValue::List(cmds) = cmds else { return bad_with("ffmpeg_list", "name", name) };
        if cmds.is_empty() {
            return bad_with("ffmpeg_list", "name", name);
        }
        for cmd in cmds {
            let Some(cmd) = cmd.as_str().filter(|c| !c.trim().is_empty()) else {
                return bad_with("ffmpeg_empty", "name", name);
            };
            if !cmd.split_whitespace().any(|w| w == "-i") {
                return Err(Bad("ffmpeg_no_input", vec![("name", name.to_owned()), ("cmd", cmd.to_owned())]));
            }
        }
    }
    Ok(pairs)
}

fn clone_filters(pairs: Vec<(PyValue, PyValue)>) -> Result<Vec<(PyValue, PyValue)>, Bad> {
    let mut unknown: Vec<&str> =
        pairs.iter().filter_map(|(k, _)| k.as_str()).filter(|k| !["mn", "xn", "mc", "xc"].contains(k)).collect();
    if !unknown.is_empty() {
        unknown.sort_unstable();
        return bad_with("filters_keys", "keys", unknown.join(", "));
    }
    Ok(pairs)
}

pub(super) type Cat = (String, String, String);

pub(super) fn drive_cats(pairs: Vec<(PyValue, PyValue)>) -> Result<Vec<Cat>, Bad> {
    let mut cats = Vec::new();
    for (name, value) in pairs {
        let name = name.as_str().unwrap_or_default();
        if name.trim().to_lowercase() == "default" {
            return bad("default_cat");
        }
        let value = match value {
            PyValue::Str(s) => s,
            other => repr(&other),
        };
        let (id, index) = value.split_once('|').unwrap_or((&value, ""));
        cats.push((name.trim().to_owned(), id.trim().to_owned(), index.trim().to_owned()));
    }
    Ok(cats)
}

pub(super) fn cat_lines(text: &str) -> Vec<Cat> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let mut parts = l.split('|').map(|p| p.trim().to_owned());
            (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
        })
        .collect()
}

pub(super) fn drive_cat_lines(cats: &[Cat]) -> String {
    cats.iter().map(|(name, id, index)| format!("{name}|{id}|{index}")).collect::<Vec<_>>().join("\n")
}

pub(super) fn dump_chats(text: &str) -> Result<Vec<(String, String)>, Bad> {
    let text = text.trim();
    if text.starts_with('{') && text.ends_with('}') {
        let Ok(PyValue::Dict(pairs)) = py_literal::parse(text) else { return bad("dump_dict") };
        return Ok(pairs
            .into_iter()
            .map(|(k, v)| {
                let show = |v: PyValue| match v {
                    PyValue::Str(s) => s,
                    other => repr(&other),
                };
                (show(k).trim().to_owned(), show(v))
            })
            .collect());
    }
    let mut pairs = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match line.rsplit_once(' ') {
            Some((name, dest)) if !name.trim().is_empty() => pairs.push((name.trim().to_owned(), dest.to_owned())),
            _ => return bad_with("dump_line", "line", line),
        }
    }
    Ok(pairs)
}

pub(super) fn dest(text: &str) -> (&str, Option<i64>) {
    let (chat, thread) = text.split_once('|').unwrap_or((text, ""));
    let thread = thread.trim();
    (chat.trim(), thread.bytes().all(|b| b.is_ascii_digit()).then(|| thread.parse().ok()).flatten())
}

pub(super) fn set<K: PartialEq, V>(pairs: &mut Vec<(K, V)>, key: K, value: V) {
    match pairs.iter_mut().find(|(k, _)| *k == key) {
        Some(pair) => pair.1 = value,
        None => pairs.push((key, value)),
    }
}

pub(super) fn repr(value: &PyValue) -> String {
    let join = |items: Vec<String>| items.join(", ");
    match value {
        PyValue::None => "None".into(),
        PyValue::Bool(b) => if *b { "True" } else { "False" }.into(),
        PyValue::Int(n) => n.to_string(),
        PyValue::Float(f) => format!("{f:?}"),
        PyValue::Str(s) => {
            let mut out = String::from("'");
            for c in s.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '\'' => out.push_str("\\'"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c => out.push(c),
                }
            }
            out.push('\'');
            out
        }
        PyValue::List(items) => format!("[{}]", join(items.iter().map(repr).collect())),
        PyValue::Dict(pairs) => {
            format!("{{{}}}", join(pairs.iter().map(|(k, v)| format!("{}: {}", repr(k), repr(v))).collect()))
        }
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::py_literal::{self, PyValue};
    use rmlx_types::{Kind, OptionValue};

    use super::{Bad, dump_chats, metadata, repr, value};

    #[test]
    fn wzml_x_examples_read_as_wzml_x_reads_them() {
        let lines = "Movies -1001234567890\nTV Shows -1009876543210|12";
        let dumps = dump_chats(lines).unwrap();
        assert_eq!(
            dumps,
            [("Movies".into(), "-1001234567890".into()), ("TV Shows".into(), "-1009876543210|12".into())]
        );
        assert_eq!(super::dest(&dumps[1].1), ("-1009876543210", Some(12)));

        let pairs = metadata(r"title=A\|B|artist=C").unwrap();
        assert_eq!(pairs, [("title".into(), "A|B".into()), ("artist".into(), "C".into())]);

        let text = Kind::Str { choices: vec![] };
        let cat = value("DRIVE_CAT", r#"{"Default": "0Bxx", "TV": "1Ay|https://index.tv"}"#, &text);
        assert_eq!(cat, Err(Bad("default_cat", vec![])));
        let cat = value("DRIVE_CAT", r#"{"Movies": "0Bxx", "TV": "1Ay|https://index.tv"}"#, &text);
        assert_eq!(cat, Ok(OptionValue::Str("Movies|0Bxx|\nTV|1Ay|https://index.tv".into())));

        let ff = value("FFMPEG_CMDS", "{'convert': ['-c:a libmp3lame mltb.mp3']}", &text).unwrap_err();
        assert_eq!(ff.0, "ffmpeg_no_input");
        assert_eq!(value("LEECH_SPLIT_SIZE", "2.5gb", &text), Ok(OptionValue::Int(2_684_354_560)));
        assert_eq!(value("LEECH_SPLIT_SIZE", "big", &text), Err(Bad("split_size", vec![])));

        let odd = PyValue::Dict(vec![(PyValue::Str(r"it's a \ name".into()), PyValue::Int(-100))]);
        assert_eq!(py_literal::parse(&repr(&odd)), Ok(odd));
    }
}
