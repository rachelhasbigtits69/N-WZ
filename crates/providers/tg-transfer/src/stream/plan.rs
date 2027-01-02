//! Chunk plan of a range read. `shape`: a profile's settings, chunk size clamped and aligned to VaeGram's 512 KiB
//! parts; `plan_chunks`: aligned power-of-two chunks covering the range.

use rmlx_types::{OptionValue, Profile, Settings};

pub(super) const ALIGN: u64 = 512 * 1024;

pub(super) struct Shape {
    pub(super) align: u64,
    pub(super) first: u64,
    pub(super) max: u64,
    pub(super) window: usize,
    pub(super) clients: usize,
    pub(super) per_client: usize,
}

fn int(settings: &dyn Settings, key: &str, default: i64) -> i64 {
    match settings.get(key) {
        Some(OptionValue::Int(n)) => n,
        _ => default,
    }
}

pub(super) fn shape(profile: Profile, settings: &dyn Settings) -> Shape {
    let chunk = int(settings, "STREAM_CHUNK", 1024 * 1024).clamp(4096, 1024 * 1024) as u64;
    let chunk = (chunk / ALIGN * ALIGN).max(ALIGN);
    let window = int(settings, "STREAM_PIPELINE", 8).saturating_mul(2).clamp(4, 16) as usize;
    match profile {
        Profile::Playback => Shape {
            align: ALIGN,
            first: ALIGN,
            max: ALIGN,
            window: 4,
            clients: 1,
            per_client: int(settings, "STREAM_PER_CLIENT", 6).max(1) as usize,
        },
        Profile::Bulk => Shape { align: ALIGN, first: chunk, max: chunk, window, clients: 4, per_client: 2 },
        Profile::Probe => {
            Shape { align: ALIGN, first: chunk, max: chunk, window: (window / 2).max(2), clients: 1, per_client: 2 }
        }
    }
}

pub(super) fn plan_chunks(start: u64, end: u64, shape: &Shape) -> Vec<(u64, u64)> {
    let (align, max) = (shape.align, shape.max);
    let mut pos = start - start % align;
    let mut out = Vec::new();
    while pos < end {
        let mut c = if pos == 0 { max } else { pos.isolate_lowest_one() };
        let left = end - pos;
        let next = left.checked_next_power_of_two().unwrap_or(u64::MAX);
        c = c.min(max).min(align.max(next));
        if out.is_empty() {
            c = c.min(shape.first);
        }
        c = c.max(align);
        out.push((pos, c));
        pos = match pos.checked_add(c) {
            Some(next) => next,
            None => break,
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{ALIGN, Shape, plan_chunks};

    const KIB: u64 = 1024;

    fn shape(align: u64, first: u64, max: u64) -> Shape {
        Shape { align, first, max, window: 4, clients: 1, per_client: 6 }
    }

    #[test]
    fn the_plan_matches_wzmlx() {
        let wzmlx = shape(4 * KIB, 32 * KIB, 512 * KIB);
        assert_eq!(plan_chunks(5000, 5003, &wzmlx), [(4096, 4096)]);
        assert_eq!(plan_chunks(1000, 5000, &wzmlx), [(0, 8192)]);
        assert_eq!(plan_chunks(0, 200 * KIB, &wzmlx), [(0, 32768), (32768, 32768), (65536, 65536), (131072, 131072)]);
        let meg = shape(4 * KIB, 1024 * KIB, 1024 * KIB);
        assert_eq!(plan_chunks(0, 3 * 1024 * KIB, &meg), [(0, 1048576), (1048576, 1048576), (2097152, 1048576)]);
        assert_eq!(plan_chunks(1024 * KIB, 1024 * KIB + 10, &meg), [(1048576, 4096)]);
        let half = shape(512 * KIB, 512 * KIB, 1024 * KIB);
        assert_eq!(plan_chunks(5000, 1536 * KIB + 7, &half), [(0, 524288), (524288, 524288), (1048576, 1048576)]);
    }

    #[test]
    fn a_range_at_the_top_of_u64_plans_without_overflow() {
        let plan = plan_chunks(u64::MAX - 10, u64::MAX, &shape(ALIGN, ALIGN, 512 * KIB));
        assert_eq!(plan, [(u64::MAX - ALIGN + 1, ALIGN)]);
    }
}
