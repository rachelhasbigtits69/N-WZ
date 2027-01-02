//! Split-part parsing for merged playback. `part_key`: stem, number and extension of a `.partN` name; `split_trims`:
//! seconds to cut from each part's start when names form one series.

const OVERLAP: u64 = 3;

fn part_key(name: &str) -> Option<(&str, u64, &str)> {
    let ext_at = name.rfind('.')?;
    let tail = &name[ext_at + 1..];
    if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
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
    Some((&before[..marker], digits.parse().ok()?, tail))
}

pub(super) fn split_trims(names: &[&str]) -> Option<Vec<u64>> {
    if names.len() < 2 {
        return None;
    }
    let keys: Vec<_> = names.iter().map(|name| part_key(name)).collect::<Option<_>>()?;
    let (head, _, ext) = keys.first().copied()?;
    let mut numbers = Vec::with_capacity(keys.len());
    for (stem, number, tail) in &keys {
        if *stem != head || !tail.eq_ignore_ascii_case(ext) {
            return None;
        }
        if numbers.contains(number) {
            return None;
        }
        numbers.push(*number);
    }
    if numbers.windows(2).any(|pair| pair[1] < pair[0]) {
        return None;
    }
    let mut trims = vec![0];
    for pair in numbers.windows(2) {
        trims.push(if pair[1] == pair[0] + 1 { OVERLAP } else { 0 });
    }
    Some(trims)
}

#[cfg(test)]
mod tests {
    use super::split_trims;

    #[test]
    fn consecutive_parts_overlap_and_gaps_do_not() {
        assert_eq!(split_trims(&["Show.part1.mkv", "Show.part2.mkv", "Show.part4.mkv"]), Some(vec![0, 3, 0]));
        assert_eq!(split_trims(&["Show.part1.mkv", "Other.part2.mkv"]), None);
        assert_eq!(split_trims(&["Show.part1.mkv"]), None);
        assert_eq!(split_trims(&["Show.part2.mkv", "Show.part1.mkv"]), None);
    }
}
