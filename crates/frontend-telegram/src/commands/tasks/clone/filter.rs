//! What a Telegram clone copies. `filter`: flags, else user settings, else bot's, validated only when the task starts;
//! `extensions`: normalises an extension list.

use rmlx_engine::args::{Args, Value};
use rmlx_types::{CloneFilter, CloneKinds, OptionValue, Settings};

use crate::commands::tasks::destination;

pub(super) fn filter(args: &Args, user: &dyn Settings) -> CloneFilter {
    let flagged = |name: &str| match args.flags.get(name) {
        Some(Value::Text(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    };
    let saved = |key: &str| match user.get(key) {
        Some(OptionValue::Str(text)) if !text.is_empty() => Some(text),
        _ => None,
    };
    let picked = |flag: &str, key: &str| flagged(flag).or_else(|| saved(key));
    let kinds = |text: &str| match text.trim().to_lowercase().as_str() {
        "doc" => CloneKinds::Doc,
        "med" => CloneKinds::Med,
        _ => CloneKinds::All,
    };
    let stored = destination::dict(user, "CLONE_FILTERS");
    let pattern = |flag: &str, key: &str| {
        flagged(flag).or_else(|| stored.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone()))
    };
    CloneFilter {
        kinds: picked("-ct", "CLONE_CONTENT_TYPE").map_or(CloneKinds::All, |text| kinds(&text)),
        excluded: picked("-ex", "CLONE_EXCLUDED_EXTENSIONS").map_or(Vec::new(), |text| extensions(&text)),
        include_name: pattern("-mn", "mn"),
        exclude_name: pattern("-xn", "xn"),
        include_caption: pattern("-mc", "mc"),
        exclude_caption: pattern("-xc", "xc"),
    }
}

fn extensions(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|ext| ext.trim_start_matches('.').trim().to_lowercase())
        .filter(|ext| !ext.is_empty())
        .collect()
}
