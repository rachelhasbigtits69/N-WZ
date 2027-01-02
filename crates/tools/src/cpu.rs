//! CPU limits for child processes. `Cap`: percent cap via `cpulimit`, Linux only; `CpuLimit`: cores and nice;
//! `for_daemons`: cores left free of ffmpeg; `allowed`: CPUs this process may use.

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod apply;
mod cgroup;
mod layout;

pub use cgroup::{memory_limit, usable};
pub use layout::{ffmpeg, known, service};

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rmlx_types::{OptionValue, Settings};

use crate::registry::Registry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cap {
    pub percent: u8,
    pub cpulimit: PathBuf,
    pub foreground: bool,
}

impl Cap {
    #[must_use]
    pub fn new(percent: u8, tools: &Registry) -> Option<Self> {
        if !cfg!(target_os = "linux") || percent == 0 {
            return None;
        }
        tools.find("cpulimit").map(|cpulimit| Self { percent, foreground: foreground(&cpulimit), cpulimit })
    }
}

fn foreground(cpulimit: &Path) -> bool {
    static FOREGROUND: OnceLock<bool> = OnceLock::new();
    *FOREGROUND.get_or_init(|| {
        std::process::Command::new(cpulimit).arg("--help").output().is_ok_and(|out| {
            [out.stdout, out.stderr].iter().any(|text| String::from_utf8_lossy(text).contains("--foreground"))
        })
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CpuLimit {
    pub cpus: Vec<usize>,
    pub nice: i32,
    pub cap: Option<Cap>,
}

#[must_use]
pub fn for_daemons(settings: &dyn Settings) -> Vec<usize> {
    let ffmpeg = match settings.get("FFMPEG_CORES") {
        Some(OptionValue::Str(spec)) => spec,
        Some(OptionValue::Int(n)) => n.to_string(),
        _ => "auto".to_owned(),
    };
    service(&ffmpeg, &allowed())
}

#[must_use]
pub fn allowed() -> Vec<usize> {
    #[cfg(target_os = "linux")]
    if let Ok(set) = rustix::thread::sched_getaffinity(None) {
        let cpus: Vec<usize> = (0..rustix::thread::CpuSet::MAX_CPU).filter(|&cpu| set.is_set(cpu)).collect();
        if !cpus.is_empty() {
            return cpus;
        }
    }
    (0..std::thread::available_parallelism().map_or(1, usize::from)).collect()
}
