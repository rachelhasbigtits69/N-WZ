//! `Range` header parsing as WZML-X does it. `parse_range`: one range only, clamped, or unsatisfiable; `number`:
//! digits, saturating.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Range {
    Full,
    Part(u64, u64),
    Unsatisfiable,
}

fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(text.bytes().fold(0, |n, b| n.saturating_mul(10).saturating_add(u64::from(b - b'0'))))
}

pub(super) fn parse_range(header: Option<&str>, size: u64) -> Range {
    let Some(header) = header else { return Range::Full };
    let header = header.trim();
    if !header.get(..6).is_some_and(|prefix| prefix.eq_ignore_ascii_case("bytes=")) {
        return Range::Full;
    }
    if size == 0 {
        return Range::Unsatisfiable;
    }
    let spec = header[6..].split(',').next().unwrap_or("").trim();
    if let Some(rest) = spec.strip_prefix('-') {
        let Some(n) = number(rest) else { return Range::Unsatisfiable };
        if n == 0 {
            return Range::Unsatisfiable;
        }
        return Range::Part(size - n.min(size), size - 1);
    }
    let (first, last) = spec.split_once('-').unwrap_or((spec, ""));
    let Some(start) = number(first) else { return Range::Unsatisfiable };
    if start >= size {
        return Range::Unsatisfiable;
    }
    if last.is_empty() {
        return Range::Part(start, size - 1);
    }
    let Some(end) = number(last) else { return Range::Unsatisfiable };
    if end < start {
        return Range::Unsatisfiable;
    }
    Range::Part(start, end.min(size - 1))
}
