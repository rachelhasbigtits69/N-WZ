//! The metadata `key=value` templates and their variables. `parse`, `merge`, `set`: dict-like ordered pairs; `Vars`:
//! one file's variables (`for_stream`, `fill`, `apply` with keys sanitized); `language_name`: ISO code to English
//! name.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

pub(super) type Template = Vec<(String, String)>;

pub(super) fn parse(text: &str) -> Template {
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
    let mut template = Template::new();
    for part in parts {
        let (key, value) = part.split_once('=').unwrap_or((&part, ""));
        set(&mut template, key, value);
    }
    template
}

pub(super) fn merge(mut base: Template, over: Template) -> Template {
    for (key, value) in over {
        set(&mut base, &key, &value);
    }
    base
}

fn set(template: &mut Template, key: &str, value: &str) {
    match template.iter_mut().find(|(k, _)| k == key) {
        Some((_, v)) => value.clone_into(v),
        None => template.push((key.to_owned(), value.to_owned())),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Vars(BTreeMap<&'static str, String>);

static YEAR: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\b(?:19|20)\d{2}\b").ok());

impl Vars {
    pub(super) fn new(file: &Path, audio: &[String], subtitles: &[String]) -> Self {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (stem, ext) = super::super::split_name(file);
        let mut vars = BTreeMap::from([
            ("filename", name),
            ("extension", ext.trim_start_matches('.').to_owned()),
            ("audiolang", first(audio, "unknown")),
            ("sublang", first(subtitles, "none")),
        ]);
        if let Some(year) = YEAR.as_ref().and_then(|re| re.find_iter(&stem).last()) {
            vars.insert("year", year.as_str().to_owned());
        }
        vars.insert("basename", stem);
        Self(vars)
    }

    pub(super) fn for_stream(&self, key: &'static str, language: &str) -> Self {
        let mut vars = self.clone();
        if !language.is_empty() && language != "unknown" {
            vars.0.insert(key, language_name(language));
        }
        vars
    }

    pub(super) fn fill(&self, template: &str) -> String {
        let mut out = String::with_capacity(template.len());
        let mut rest = template;
        while let Some(at) = rest.find(['{', '}']) {
            out.push_str(&rest[..at]);
            let tail = &rest[at..];
            if tail.starts_with("{{") || tail.starts_with("}}") {
                out.push_str(&tail[..1]);
                rest = &tail[2..];
                continue;
            }
            match tail.strip_prefix('{').and_then(|t| t.split_once('}')) {
                Some((name, after)) if self.0.contains_key(name) || name == "year" => {
                    out.push_str(self.0.get(name).map_or("", String::as_str));
                    rest = after;
                }
                _ => {
                    out.push_str(&tail[..1]);
                    rest = &tail[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }

    pub(super) fn apply(&self, template: &Template) -> Template {
        template.iter().map(|(k, v)| (sanitize(k), self.fill(v))).collect()
    }
}

fn first(languages: &[String], none: &str) -> String {
    languages
        .iter()
        .fold(none.to_owned(), |found, l| if found == none && l != "und" { language_name(l) } else { found })
}

fn sanitize(key: &str) -> String {
    key.chars().map(|c| if "<>:\"/\\?*".contains(c) { '_' } else { c }).take(100).collect()
}

pub(super) fn language_name(code: &str) -> String {
    let lower = code.to_lowercase();
    let found = match code.chars().count() {
        _ if ["unknown", "und", "none"].contains(&code) => None,
        2 => isolang::Language::from_639_1(&lower),
        3 => isolang::Language::from_639_3(&lower),
        _ => None,
    };
    found.map_or_else(|| code.to_owned(), |language| language.to_name().to_owned())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Vars, language_name, merge, parse};

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn templates_parse_and_merge_as_dicts() {
        assert_eq!(parse(r"title=A\|B|year=1|flag|title=C"), pairs(&[("title", "C"), ("year", "1"), ("flag", "")]));
        assert_eq!(parse("a=b=c|"), pairs(&[("a", "b=c")]));
        let merged = merge(parse("title=x|comment=y"), parse("title=z|artist=w"));
        assert_eq!(merged, pairs(&[("title", "z"), ("comment", "y"), ("artist", "w")]));
    }

    #[test]
    fn variables_fill_like_str_format() {
        let audio = ["und", "unknown", "hin", "eng"].map(String::from);
        let vars = Vars::new(Path::new("d/Movie 1999 2019.mkv"), &audio, &[]);
        let filled = vars.fill("{basename} ({year}) .{extension} {audiolang}/{sublang} {{x}} {nope} {");
        assert_eq!(filled, "Movie 1999 2019 (2019) .mkv Hindi/none {x} {nope} {");
        let subtitles = ["unknown", "eng"].map(String::from);
        let plain = Vars::new(Path::new("a.mkv"), &[], &subtitles);
        assert_eq!(plain.fill("[{year}] {audiolang} {sublang}"), "[] unknown unknown", "an untagged subtitle is first");
        let english = vars.for_stream("audiolang", "en");
        assert_eq!(english.fill("{audiolang}"), "English");
        let template = vars.apply(&parse("a:b/c={filename}"));
        assert_eq!(template, pairs(&[("a_b_c", "Movie 1999 2019.mkv")]));
        assert_eq!([language_name("ger"), language_name("deu"), language_name("xx")], ["ger", "German", "xx"]);
    }
}
