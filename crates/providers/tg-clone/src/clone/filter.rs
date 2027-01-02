//! Which messages a clone copies, by content type, excluded extensions and name or caption patterns, compiled once per
//! task. `Filter::new`: compiles a `CloneFilter`, refusing invalid or over-500-character patterns; `keep`, `verdict`:
//! judge a message; `norm_extension`, `pattern`: parse the settings.

use regex::{Regex, RegexBuilder};
use rmlx_types::{CloneFilter, CloneKinds, TaskError};

use super::message::{Kind, Msg};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Pass,
    Skip,
    Type,
    Ext,
    Name,
    Caption,
}

#[derive(Debug)]
pub(crate) struct Filter {
    kinds: CloneKinds,
    excluded: Vec<String>,
    name_in: Option<Regex>,
    name_ex: Option<Regex>,
    cap_in: Option<Regex>,
    cap_ex: Option<Regex>,
}

const MAX_PATTERN: usize = 500;

impl Filter {
    pub(crate) fn new(filter: &CloneFilter) -> Result<Self, TaskError> {
        Ok(Self {
            kinds: filter.kinds,
            excluded: filter.excluded.iter().filter_map(|ext| norm_extension(ext)).collect(),
            name_in: pattern(&filter.include_name, "-mn")?,
            name_ex: pattern(&filter.exclude_name, "-xn")?,
            cap_in: pattern(&filter.include_caption, "-mc")?,
            cap_ex: pattern(&filter.exclude_caption, "-xc")?,
        })
    }

    pub(crate) fn keep(&self, m: &Msg) -> bool {
        self.verdict(m) == Verdict::Pass
    }

    pub(crate) fn verdict(&self, m: &Msg) -> Verdict {
        if m.skip {
            return Verdict::Skip;
        }
        match self.kinds {
            CloneKinds::Doc if m.kind != Kind::Document => return Verdict::Type,
            CloneKinds::Med
                if !matches!(
                    m.kind,
                    Kind::Video | Kind::Audio | Kind::Photo | Kind::Animation | Kind::Voice | Kind::VideoNote
                ) =>
            {
                return Verdict::Type;
            }
            CloneKinds::All if m.kind == Kind::Text && m.caption.is_empty() => return Verdict::Type,
            _ => {}
        }
        if !self.excluded.is_empty() && self.excluded.iter().any(|ext| m.name.trim().to_lowercase().ends_with(ext)) {
            return Verdict::Ext;
        }
        if self.name_in.as_ref().is_some_and(|re| !re.is_match(&m.name)) {
            return Verdict::Name;
        }
        if self.name_ex.as_ref().is_some_and(|re| re.is_match(&m.name)) {
            return Verdict::Name;
        }
        if self.cap_in.as_ref().is_some_and(|re| !re.is_match(&m.caption)) {
            return Verdict::Caption;
        }
        if self.cap_ex.as_ref().is_some_and(|re| re.is_match(&m.caption)) {
            return Verdict::Caption;
        }
        Verdict::Pass
    }
}

fn norm_extension(ext: &str) -> Option<String> {
    let ext = ext.trim().trim_start_matches('.').trim().to_lowercase();
    (!ext.is_empty()).then_some(ext)
}

fn pattern(value: &Option<String>, label: &str) -> Result<Option<Regex>, TaskError> {
    let bad = |text: String| TaskError::with_args("tg_clone.bad_pattern", &[("error", text.as_str())], text.clone());
    let Some(value) = value.as_deref().map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let value = if value.starts_with('[') && value.ends_with(']') { value[1..value.len() - 1].trim() } else { value };
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().count() > MAX_PATTERN {
        return Err(bad(format!("{label} pattern is too long, max {MAX_PATTERN} characters")));
    }
    RegexBuilder::new(value)
        .case_insensitive(true)
        .build()
        .map(Some)
        .map_err(|err| bad(format!("Bad {label} pattern: {err}")))
}

#[cfg(test)]
mod tests {
    use super::{Filter, Verdict};
    use crate::clone::message::{Kind, Msg};
    use rmlx_types::{CloneFilter, CloneKinds, TaskError};

    fn kinds(kinds: CloneKinds) -> CloneFilter {
        CloneFilter { kinds, ..CloneFilter::default() }
    }

    #[test]
    fn content_types_keep_their_kind_and_all_keeps_text_with_a_caption() {
        let video = Msg::text(1, -100, "").kind(Kind::Video).named("a.mp4");
        assert!(Filter::new(&kinds(CloneKinds::Med)).unwrap().keep(&video));
        assert!(!Filter::new(&kinds(CloneKinds::Doc)).unwrap().keep(&video));
        let doc = Msg::text(2, -100, "").kind(Kind::Document).named("a.pdf");
        assert!(Filter::new(&kinds(CloneKinds::Doc)).unwrap().keep(&doc));
        assert!(!Filter::new(&kinds(CloneKinds::Med)).unwrap().keep(&doc));
        let all = Filter::new(&kinds(CloneKinds::All)).unwrap();
        assert!(!all.keep(&Msg::text(3, -100, "")));
        assert!(all.keep(&Msg::text(4, -100, "just text")));
    }

    #[test]
    fn an_empty_or_service_message_is_dropped_first() {
        let filter = Filter::new(&kinds(CloneKinds::Med)).unwrap();
        assert_eq!(filter.verdict(&Msg::text(1, -100, "")), Verdict::Skip);
    }

    #[test]
    fn excluded_extensions_drop_by_suffix_case_insensitively() {
        let filter = Filter::new(&CloneFilter { excluded: vec!["mkv".into()], ..kinds(CloneKinds::All) }).unwrap();
        let video = |name: &str| Msg::text(1, -100, "").kind(Kind::Video).named(name);
        assert!(!filter.keep(&video("a.MKV")));
        assert!(filter.keep(&video("a.mp4")));
    }

    #[test]
    fn name_and_caption_patterns_match_anywhere_case_insensitively() {
        let name = Filter::new(&CloneFilter { include_name: Some("^a".into()), ..kinds(CloneKinds::All) }).unwrap();
        let video = |name: &str| Msg::text(1, -100, "").kind(Kind::Video).named(name);
        assert!(name.keep(&video("abc.mp4")));
        assert!(!name.keep(&video("b.mp4")));

        let caption =
            Filter::new(&CloneFilter { exclude_caption: Some("SPAM".into()), ..kinds(CloneKinds::All) }).unwrap();
        let text = |caption: &str| Msg::text(1, -100, caption);
        assert!(!caption.keep(&text("no spam here")));
        assert!(caption.keep(&text("clean")));
    }

    #[test]
    fn an_invalid_pattern_is_refused_with_wzmlx_text() {
        let err = Filter::new(&CloneFilter { include_name: Some("(".into()), ..kinds(CloneKinds::All) }).unwrap_err();
        let TaskError::Failed { key, detail, .. } = err else { unreachable!() };
        assert_eq!(key, "tg_clone.bad_pattern");
        assert!(detail.starts_with("Bad -mn pattern"), "{detail}");
    }

    #[test]
    fn a_pattern_over_500_characters_is_refused() {
        let err =
            Filter::new(&CloneFilter { include_name: Some("a".repeat(501)), ..kinds(CloneKinds::All) }).unwrap_err();
        let TaskError::Failed { detail, .. } = err else { unreachable!() };
        assert_eq!(detail, "-mn pattern is too long, max 500 characters");
        let fifty = Filter::new(&CloneFilter { include_caption: Some("b".repeat(500)), ..kinds(CloneKinds::All) });
        assert!(fifty.is_ok());
    }
}
