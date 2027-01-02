//! Split-part helpers for merged streams. `part_key`, `part_series`: recognise `.partN` names; `split_trims`: overlap
//! cut per part; `order`: sorts parts; `timeline`: part starts and runtime; `merge_title`, `short`: titles; `blocker`:
//! why a range can't play as one video.

use std::collections::HashSet;

use super::source::Item;

const SPLIT_OVERLAP: u64 = 3;

#[must_use]
pub(crate) fn part_key(name: &str) -> Option<(String, u64, String)> {
    let ext_at = name.rfind('.')?;
    let tail = &name[ext_at + 1..];
    if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let ext = &name[ext_at..];
    let before_ext = &name[..ext_at];
    let bytes = before_ext.as_bytes();
    let mut digits_end = bytes.len();
    while digits_end > 0 && bytes[digits_end - 1].is_ascii_digit() {
        digits_end -= 1;
    }
    let digits = &before_ext[digits_end..];
    if digits.is_empty() || digits.len() > 4 {
        return None;
    }
    let before = &before_ext[..digits_end];
    let marker = before.len().checked_sub(5)?;
    if !before.as_bytes()[marker..].eq_ignore_ascii_case(b".part") {
        return None;
    }
    Some((before[..marker].to_owned(), digits.parse().ok()?, ext.to_lowercase()))
}

#[must_use]
pub(crate) fn part_series(names: &[&str]) -> Option<Vec<(String, u64, String)>> {
    if names.len() < 2 {
        return None;
    }
    let keys: Vec<_> = names.iter().map(|name| part_key(name)).collect::<Option<_>>()?;
    let (head, _, ext) = keys.first()?;
    if keys.iter().any(|(one, _, tail)| one != head || tail != ext) {
        return None;
    }
    let nums: Vec<u64> = keys.iter().map(|(_, num, _)| *num).collect();
    if nums.iter().collect::<HashSet<_>>().len() != nums.len() {
        return None;
    }
    Some(keys)
}

#[must_use]
pub(crate) fn split_trims(names: &[&str]) -> Option<Vec<u64>> {
    let keys = part_series(names)?;
    let nums: Vec<u64> = keys.iter().map(|(_, num, _)| *num).collect();
    let mut sorted = nums.clone();
    sorted.sort_unstable();
    if nums != sorted {
        return None;
    }
    let mut trims = vec![0];
    for pair in nums.windows(2) {
        trims.push(if pair[1].saturating_sub(pair[0]) == 1 { SPLIT_OVERLAP } else { 0 });
    }
    Some(trims)
}

#[must_use]
pub(crate) fn order(items: Vec<Item>) -> (Vec<Item>, bool) {
    let nums = {
        let names: Vec<&str> = items.iter().map(|item| item.name.as_str()).collect();
        part_series(&names).map(|keys| keys.iter().map(|(_, num, _)| *num).collect::<Vec<u64>>())
    };
    let Some(nums) = nums else { return (items, false) };
    let mut check = nums.clone();
    check.sort_unstable();
    let consecutive =
        check.first().is_some_and(|&first| check == (first..first + check.len() as u64).collect::<Vec<u64>>());
    if !consecutive {
        return (items, false);
    }
    let mut ordered: Vec<_> = nums.into_iter().zip(items).collect();
    ordered.sort_by_key(|(num, _)| *num);
    (ordered.into_iter().map(|(_, item)| item).collect(), true)
}

#[must_use]
pub(crate) fn timeline(durations: &[u64], trims: &[u64]) -> (Vec<u64>, u64) {
    let mut starts = Vec::with_capacity(durations.len());
    let mut at = 0;
    for (index, &one) in durations.iter().enumerate() {
        starts.push(at);
        at += one.saturating_sub(trims.get(index).copied().unwrap_or(0));
    }
    (starts, at)
}

#[must_use]
pub(crate) fn merge_title(name: &str) -> String {
    match part_key(name) {
        Some((head, _, ext)) => format!("{head}{ext}"),
        None => name.to_owned(),
    }
}

#[must_use]
pub(crate) fn short(name: &str, limit: usize) -> String {
    if name.is_empty() {
        return "File".to_owned();
    }
    if name.chars().count() <= limit {
        return name.to_owned();
    }
    name.chars().take(limit.saturating_sub(1)).chain(['…']).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Blocker {
    Incomplete { got: usize, asked: usize },
    Unplayable { name: String, mime: String },
    NoDuration { name: String },
    Mixed,
}

#[must_use]
pub(crate) fn blocker(items: &[Item], asked: usize) -> Option<Blocker> {
    if items.len() != asked {
        return Some(Blocker::Incomplete { got: items.len(), asked });
    }
    let mut kinds: HashSet<String> = HashSet::new();
    for item in items {
        let name = if item.name.is_empty() { "file".to_owned() } else { item.name.clone() };
        let mime = item.mime.to_lowercase();
        if !item.playable() {
            return Some(Blocker::Unplayable { name, mime: if mime.is_empty() { "unknown".to_owned() } else { mime } });
        }
        if item.duration == 0 {
            return Some(Blocker::NoDuration { name });
        }
        kinds.insert(mime.split_once('/').map_or(mime.as_str(), |(kind, _)| kind).to_owned());
    }
    (kinds.len() > 1).then_some(Blocker::Mixed)
}

#[cfg(test)]
mod tests {
    use rmlx_types::ChatRef;

    use super::{Blocker, Item, blocker, merge_title, order, short, split_trims, timeline};
    use crate::client::transport::MessageRef;

    fn item(name: &str, mime: &str, duration: u64) -> Item {
        Item {
            at: MessageRef { chat: ChatRef { chat: -100, thread: None }, id: 1 },
            name: name.into(),
            mime: mime.into(),
            size: 1,
            duration,
        }
    }

    #[test]
    fn merge_helpers_match_wzml_x() {
        assert_eq!(timeline(&[600, 600, 300], &[0, 4, 4]), (vec![0, 600, 1196], 1492));
        assert_eq!(split_trims(&["a.part1.mkv", "a.part2.mkv", "a.part4.mkv"]), Some(vec![0, 3, 0]));
        let (ordered, split) =
            order(vec![item("x.part2.mkv", "video/x-matroska", 1), item("x.part1.mkv", "video/x-matroska", 1)]);
        assert_eq!((ordered[0].name.as_str(), ordered[1].name.as_str(), split), ("x.part1.mkv", "x.part2.mkv", true));
        let parts = [item("x.part1.mkv", "video/x-matroska", 600), item("x.part2.mkv", "video/x-matroska", 600)];
        assert_eq!(blocker(&parts, 3), Some(Blocker::Incomplete { got: 2, asked: 3 }));
        assert_eq!(blocker(&parts, 2), None);
        assert_eq!(merge_title("a.part1.mkv"), "a.mkv");
        assert_eq!(short("", 22), "File");
        assert_eq!(short("a very long file name to cut here", 22), "a very long file name…");
    }
}
