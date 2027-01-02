//! `Leech`: split size and document options of a leech; `of`: worked out from the flags, then settings, at least
//! `MIN_SPLIT` and capped by the uploader's part limit; `part_size`: one file's, larger when it would make too many.

use serde::{Deserialize, Serialize};

use crate::provider::Settings;
use crate::task::options::{OptionValue, UploadAs};
use crate::task::spec::{Destination, TaskSpec};

pub const BOT_PART_LIMIT: u64 = 2_097_152_000;
pub const MIN_SPLIT: u64 = 1 << 20;
const MAX_PARTS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leech {
    pub split_size: u64,
    pub max_split_size: u64,
    pub equal_splits: bool,
    pub as_doc: bool,
}

impl Leech {
    #[must_use]
    pub fn of(spec: &TaskSpec, settings: &dyn Settings, part_limit: u64) -> Option<Self> {
        if !matches!(spec.dest, Destination::Telegram { .. }) {
            return None;
        }
        let int = |key| match settings.get(key) {
            Some(OptionValue::Int(n)) => u64::try_from(n).ok().filter(|&n| n > 0),
            _ => None,
        };
        let flag = |key| matches!(settings.get(key), Some(OptionValue::Bool(true)));
        let split =
            spec.opts.split_size.filter(|&n| n > 0).or_else(|| int("LEECH_SPLIT_SIZE")).unwrap_or(BOT_PART_LIMIT);
        let as_doc = match spec.opts.upload_as {
            Some(UploadAs::Document) => true,
            Some(UploadAs::Media) => false,
            None => flag("AS_DOCUMENT"),
        };
        Some(Self {
            split_size: split.max(MIN_SPLIT).min(part_limit),
            max_split_size: part_limit,
            equal_splits: flag("EQUAL_SPLITS"),
            as_doc,
        })
    }

    #[must_use]
    pub fn part_size(&self, file: u64) -> u64 {
        self.split_size.max(file.div_ceil(MAX_PARTS)).min(self.max_split_size)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{BOT_PART_LIMIT, Leech, MIN_SPLIT};
    use crate::ids::UserId;
    use crate::provider::Settings;
    use crate::task::options::{OptionValue, TaskOptions, UploadAs};
    use crate::task::spec::{Destination, EngineHint, Origin, Source, TaskSpec};

    struct Map(HashMap<&'static str, OptionValue>);

    impl Settings for Map {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.get(key).cloned()
        }
    }

    fn leech(opts: TaskOptions, settings: &[(&'static str, OptionValue)]) -> Leech {
        let spec = TaskSpec {
            owner: UserId(1),
            origin: Origin::Api { token: 1 },
            source: Source::Magnet("m".into()),
            engine: EngineHint::Auto,
            opts,
            dest: Destination::leech(),
        };
        Leech::of(&spec, &Map(settings.iter().cloned().collect()), BOT_PART_LIMIT).unwrap()
    }

    #[test]
    fn the_flag_beats_the_setting_and_the_limit_caps_both() {
        let gib = 1 << 30;
        let opts = TaskOptions { split_size: Some(gib), ..TaskOptions::default() };
        let five = [("LEECH_SPLIT_SIZE", OptionValue::Int(5 << 20))];
        assert_eq!(leech(opts, &five).split_size, gib);
        assert_eq!(leech(TaskOptions::default(), &five).split_size, 5 << 20);
        let four = TaskOptions { split_size: Some(4 * gib), ..TaskOptions::default() };
        assert_eq!(leech(four, &[]).split_size, BOT_PART_LIMIT);
        let med = TaskOptions { upload_as: Some(UploadAs::Media), ..TaskOptions::default() };
        assert!(!leech(med, &[("AS_DOCUMENT", OptionValue::Bool(true))]).as_doc);
    }

    #[test]
    fn a_tiny_split_size_is_raised_and_a_huge_file_gets_larger_parts() {
        let flag = TaskOptions { split_size: Some(2), ..TaskOptions::default() };
        let saved = leech(TaskOptions::default(), &[("LEECH_SPLIT_SIZE", OptionValue::Int(2))]);
        assert_eq!((leech(flag, &[]).split_size, saved.split_size), (MIN_SPLIT, MIN_SPLIT));
        assert_eq!(saved.part_size(1 << 30), MIN_SPLIT);
        assert_eq!((1_u64 << 40).div_ceil(saved.part_size(1 << 40)), 10_000);
        assert_eq!(saved.part_size(u64::MAX), BOT_PART_LIMIT);
    }
}
