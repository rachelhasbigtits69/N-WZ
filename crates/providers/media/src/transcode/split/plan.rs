//! Where to cut a video so that each part fits, without I/O. `budget`: the bytes a part may take, leaving room for its
//! headers; `cuts`: the furthest keyframe that still fits, again and again, or the next one when none does;
//! `even_cuts`: cuts by time for a file without usable keyframe offsets.

use crate::ffmpeg::Mark;

pub(super) const HEADROOM: u64 = 3_000_000;
const SHORTEST: f64 = 4.0;

pub(super) fn budget(part_size: u64) -> u64 {
    part_size - (part_size / 50).max(HEADROOM.min(part_size / 10))
}

pub(super) fn cuts(marks: &[Mark], size: u64, budget: u64) -> Vec<f64> {
    let mut picked = Vec::new();
    let Some((&(_, mut from), mut rest)) = marks.split_first() else { return picked };
    while size.saturating_sub(from) > budget {
        let fit = rest.iter().take_while(|mark| mark.1.saturating_sub(from) <= budget).count().max(1);
        let Some(&(time, offset)) = rest.get(fit - 1) else { break };
        picked.push(time);
        (from, rest) = (offset, &rest[fit..]);
    }
    picked
}

pub(super) fn even_cuts(duration: f64, size: u64, budget: u64) -> Vec<f64> {
    let step = budget as f64 * duration / size as f64;
    if !step.is_finite() || step < SHORTEST {
        return Vec::new();
    }
    (1u32..).map(|i| f64::from(i) * step).take_while(|&at| at < duration - SHORTEST).collect()
}

#[cfg(test)]
mod tests {
    use super::{budget, cuts, even_cuts};

    const MB: u64 = 1_000_000;

    #[test]
    fn the_budget_leaves_a_fiftieth_or_3_mb_or_a_tenth_for_headers() {
        assert_eq!([budget(2000 * MB), budget(100 * MB), budget(10 * MB)], [1960 * MB, 97 * MB, 9 * MB]);
        assert_eq!(budget(0), 0);
    }

    #[test]
    fn each_cut_is_the_furthest_keyframe_that_fits() {
        let every_4_s: Vec<_> = (0..10u32).map(|i| (f64::from(i) * 4.0, u64::from(i) * 10 * MB)).collect();
        assert_eq!(cuts(&every_4_s, 100 * MB, 35 * MB), [12.0, 24.0, 36.0], "the last 10 MB don't fit with the third");
        assert_eq!(cuts(&every_4_s, 100 * MB, 40 * MB), [16.0, 32.0]);
        assert!(cuts(&every_4_s, 100 * MB, 100 * MB).is_empty());
    }

    #[test]
    fn a_gap_over_the_budget_is_cut_at_the_next_keyframe() {
        let sparse = [(0.0, 0), (2.0, 5 * MB), (30.0, 60 * MB), (32.0, 65 * MB)];
        assert_eq!(cuts(&sparse, 70 * MB, 20 * MB), [2.0, 30.0]);
        assert!(cuts(&sparse[..1], 70 * MB, 20 * MB).is_empty());
        assert!(cuts(&[], 70 * MB, 20 * MB).is_empty());
    }

    #[test]
    fn even_cuts_keep_parts_of_at_least_4_s() {
        assert_eq!(even_cuts(100.0, 100 * MB, 30 * MB), [30.0, 60.0, 90.0]);
        assert_eq!(even_cuts(92.0, 92 * MB, 30 * MB), [30.0, 60.0], "none in the last 4 s");
        assert!(even_cuts(100.0, 100 * MB, 3 * MB).is_empty(), "3 s a part");
        assert!(even_cuts(0.0, 100, 10).is_empty() && even_cuts(10.0, 0, 10).is_empty());
    }
}
