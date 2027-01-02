//! Container limits. `usable`: CPU count from quota or affinity, at least one; `memory_limit`: the container's memory
//! limit; `quota`, `memory`: read cgroup v2 or v1.

use std::fs;
use std::path::Path;

const ROOT: &str = "/sys/fs/cgroup";

#[must_use]
pub fn usable() -> usize {
    quota(Path::new(ROOT)).map_or_else(|| super::allowed().len(), |cpus| (cpus.round_ties_even() as usize).max(1))
}

#[must_use]
pub fn memory_limit() -> Option<u64> {
    memory(Path::new(ROOT))
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|text| text.trim().to_owned())
}

fn quota(root: &Path) -> Option<f64> {
    let positive = |quota: i64, period: i64| (quota > 0 && period > 0).then(|| quota as f64 / period as f64);
    if let Some(max) = read(&root.join("cpu.max")).filter(|max| max != "max")
        && let Some((quota, period)) = max.split_once(' ')
        && let (Ok(quota), Ok(period)) = (quota.parse(), period.trim().parse())
    {
        return positive(quota, period);
    }
    let v1 = |name: &str| read(&root.join("cpu").join(name))?.parse().ok();
    positive(v1("cpu.cfs_quota_us")?, v1("cpu.cfs_period_us")?)
}

fn memory(root: &Path) -> Option<u64> {
    if let Some(max) = read(&root.join("memory.max")).filter(|max| max != "max") {
        return max.parse().ok();
    }
    read(&root.join("memory/memory.limit_in_bytes"))?.parse().ok().filter(|&limit: &u64| limit < 1 << 62)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{memory, quota};

    #[test]
    fn quotas_from_v2_and_v1() {
        let v2 = tempfile::tempdir().unwrap();
        fs::write(v2.path().join("cpu.max"), "max 100000\n").unwrap();
        assert_eq!(quota(v2.path()), None);
        fs::write(v2.path().join("cpu.max"), "150000 100000\n").unwrap();
        assert_eq!(quota(v2.path()).map(f64::round_ties_even), Some(2.0));
        fs::write(v2.path().join("memory.max"), "536870912\n").unwrap();
        assert_eq!(memory(v2.path()), Some(1 << 29));

        let v1 = tempfile::tempdir().unwrap();
        fs::create_dir_all(v1.path().join("cpu")).unwrap();
        fs::write(v1.path().join("cpu/cpu.cfs_quota_us"), "-1").unwrap();
        fs::write(v1.path().join("cpu/cpu.cfs_period_us"), "100000").unwrap();
        assert_eq!(quota(v1.path()), None);
        fs::write(v1.path().join("cpu/cpu.cfs_quota_us"), "250000").unwrap();
        assert_eq!(quota(v1.path()).map(f64::round_ties_even), Some(2.0));
    }
}
