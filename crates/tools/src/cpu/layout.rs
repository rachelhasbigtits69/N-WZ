//! Splitting CPUs between ffmpeg and daemons. `ffmpeg`: cores for an `FFMPEG_CORES` value, `auto` for one it can't
//! read; `known`: whether it can, read by `cores`; `service`: cores left for daemons, unpinned on small hosts; `ids`:
//! parse a CPU list.

const AUTO_SHARE: f64 = 0.6;

#[must_use]
pub fn ffmpeg(spec: &str, cpus: &[usize]) -> Vec<usize> {
    cores(spec, cpus).unwrap_or_else(|| share(cpus, AUTO_SHARE))
}

#[must_use]
pub fn known(spec: &str, cpus: &[usize]) -> bool {
    cores(spec, cpus).is_some()
}

fn cores(spec: &str, cpus: &[usize]) -> Option<Vec<usize>> {
    let spec = spec.trim().to_lowercase();
    if spec.is_empty() || spec == "auto" {
        return Some(share(cpus, AUTO_SHARE));
    }
    if matches!(spec.as_str(), "all" | "0" | "max") {
        return Some(cpus.to_vec());
    }
    if let Some(pct) = spec.strip_suffix('%') {
        return pct.trim().parse::<f64>().ok().filter(|pct| *pct >= 0.0).map(|pct| share(cpus, pct / 100.0));
    }
    if spec.bytes().all(|b| b.is_ascii_digit()) {
        return Some(take(cpus, spec.parse::<f64>().unwrap_or(f64::MAX)));
    }
    Some(ids(&spec, cpus)).filter(|picked| !picked.is_empty())
}

#[must_use]
pub fn service(spec: &str, cpus: &[usize]) -> Vec<usize> {
    if cpus.len() <= 2 {
        return Vec::new();
    }
    let taken = ffmpeg(spec, cpus);
    cpus.iter().copied().filter(|cpu| !taken.contains(cpu)).collect()
}

fn share(cpus: &[usize], share: f64) -> Vec<usize> {
    take(cpus, (cpus.len() as f64 * share).ceil())
}

fn take(cpus: &[usize], count: f64) -> Vec<usize> {
    let count = if count.is_nan() { 1 } else { (count as usize).clamp(1, cpus.len().max(1)) };
    cpus.iter().copied().take(count).collect()
}

fn ids(spec: &str, cpus: &[usize]) -> Vec<usize> {
    let mut picked = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        let range = match part.split_once('-') {
            Some((lo, hi)) => lo.trim().parse::<i64>().ok().zip(hi.trim().parse::<i64>().ok()),
            None => part.parse::<i64>().ok().map(|id| (id, id)),
        };
        let Some((lo, hi)) = range else {
            return Vec::new();
        };
        picked.extend(cpus.iter().copied().filter(|&cpu| (lo..=hi).contains(&(cpu as i64))));
    }
    picked.sort_unstable();
    picked.dedup();
    picked
}

#[cfg(test)]
mod tests {
    use super::{ffmpeg, known, service};

    #[test]
    fn layouts_match_wzmlx() {
        let cpus = |n: usize| (0..n).collect::<Vec<_>>();
        for (spec, n, want) in [
            ("auto", 8, 5),
            ("", 1, 1),
            ("auto", 2, 2),
            ("all", 4, 4),
            ("0", 8, 8),
            ("3", 2, 2),
            ("50%", 8, 4),
            ("10%", 4, 1),
            ("junk", 4, 3),
        ] {
            assert_eq!(ffmpeg(spec, &cpus(n)), cpus(want), "{spec} on {n}");
        }
        assert_eq!(ffmpeg("0-2, 5,9", &cpus(8)), [0, 1, 2, 5]);
        assert_eq!(ffmpeg("1-x", &cpus(8)), cpus(5));
        for (spec, want) in
            [("auto", true), ("50%", true), ("0-2,5", true), ("junk", false), ("1-x", false), ("9-12", false)]
        {
            assert_eq!(known(spec, &cpus(8)), want, "{spec}");
        }
        assert_eq!(service("auto", &cpus(8)), [5, 6, 7]);
        assert_eq!(service("auto", &cpus(2)), Vec::<usize>::new());
        assert_eq!(service("all", &cpus(4)), Vec::<usize>::new());
    }
}
