//! One background sampler for CPU, memory, disk, network and uptime; readers take the last sample and never measure.
//! `Sampler`: runs a `Measure` off the async runtime each period; `SystemSource`: the real measurements; `kill`: asks
//! a process to stop, then kills it; `disk`: space and IO of a path's disk. Peak RSS is only the highest sampled.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use sysinfo::{Disks, Networks, Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, System};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sample {
    pub cpu: f32,
    pub ram_used: u64,
    pub ram_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub rss: u64,
    pub peak_rss: u64,
    pub disk_free: u64,
    pub disk_total: u64,
    pub disk_io: Option<(u64, u64)>,
    pub net_received: u64,
    pub net_sent: u64,
    pub packets_received: u64,
    pub packets_sent: u64,
    pub cpus: Cpus,
    pub system_uptime: Duration,
    pub uptime: Duration,
    pub top: Vec<Proc>,
}

pub const TOP: usize = 15;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cpus {
    pub logical: usize,
    pub physical: Option<usize>,
    pub instance: usize,
    pub usable: usize,
    pub mhz: u64,
    pub load: Option<[f64; 3]>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub mem: f32,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum KillError {
    #[error("no such process")]
    NotFound,
    #[error("the process can't be stopped from here")]
    Denied,
}

pub async fn kill(pid: u32) -> Result<String, KillError> {
    let pid = Pid::from_u32(pid);
    let find = move || {
        let mut system = System::new().ok()?;
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
        Some(system)
    };
    let blocking = |f: Box<dyn FnOnce() -> Option<System> + Send>| tokio::task::spawn_blocking(f);
    let system = blocking(Box::new(find)).await.ok().flatten().ok_or(KillError::NotFound)?;
    let process = system.process(pid).ok_or(KillError::NotFound)?;
    let name = process.name().to_string_lossy().into_owned();
    if !process.kill_with(Signal::Term).unwrap_or_else(|| process.kill()) {
        return Err(KillError::Denied);
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    if let Some(system) = blocking(Box::new(find)).await.ok().flatten()
        && let Some(process) = system.process(pid)
    {
        process.kill();
    }
    Ok(name)
}

pub trait Measure: Send {
    fn measure(&mut self) -> Sample;
}

pub struct Sampler {
    latest: ArcSwap<Sample>,
    source: Arc<Mutex<Box<dyn Measure>>>,
    missing: BTreeMap<String, Vec<String>>,
}

impl fmt::Debug for Sampler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sampler").field("latest", &self.latest.load()).finish_non_exhaustive()
    }
}

impl Sampler {
    #[must_use]
    pub fn new(source: Box<dyn Measure>, missing: BTreeMap<String, Vec<String>>) -> Self {
        Self { latest: ArcSwap::default(), source: Arc::new(Mutex::new(source)), missing }
    }

    #[must_use]
    pub fn fixed(sample: Sample) -> Self {
        struct Fixed(Sample);
        impl Measure for Fixed {
            fn measure(&mut self) -> Sample {
                self.0.clone()
            }
        }
        let sampler = Self::new(Box::new(Fixed(sample.clone())), BTreeMap::new());
        sampler.latest.store(Arc::new(sample));
        sampler
    }

    #[must_use]
    pub fn latest(&self) -> Arc<Sample> {
        self.latest.load_full()
    }

    #[must_use]
    pub const fn missing(&self) -> &BTreeMap<String, Vec<String>> {
        &self.missing
    }

    pub async fn run(&self, period: Duration, stop: &CancellationToken) {
        let mut every = tokio::time::interval(period);
        while stop.run_until_cancelled(every.tick()).await.is_some() {
            if stop.run_until_cancelled(self.sample()).await.is_none() {
                break;
            }
        }
    }

    async fn sample(&self) {
        let source = Arc::clone(&self.source);
        let measure = move || source.lock().unwrap_or_else(PoisonError::into_inner).measure();
        let Ok(mut sample) = tokio::task::spawn_blocking(measure).await else { return };
        sample.peak_rss = sample.rss.max(self.latest.load().peak_rss);
        self.latest.store(Arc::new(sample));
    }
}

pub struct SystemSource {
    system: System,
    networks: Networks,
    pid: Option<Pid>,
    downloads: PathBuf,
    started: Instant,
    physical: Option<usize>,
}

impl fmt::Debug for SystemSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SystemSource").field("downloads", &self.downloads).finish_non_exhaustive()
    }
}

impl SystemSource {
    pub fn new(downloads: PathBuf) -> Result<Self, sysinfo::Error> {
        Ok(Self {
            system: System::new()?,
            networks: Networks::new_with_refreshed_list()?,
            pid: sysinfo::get_current_pid().ok(),
            downloads,
            started: Instant::now(),
            physical: System::physical_core_count().ok(),
        })
    }
}

impl Measure for SystemSource {
    fn measure(&mut self) -> Sample {
        let system = &mut self.system;
        system.refresh_cpu_usage();
        system.refresh_cpu_frequency();
        system.refresh_memory();
        let kind = ProcessRefreshKind::nothing().with_memory().with_cpu();
        system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        let rss = self.pid.and_then(|pid| Some(system.process(pid)?.memory()));
        let total = system.total_memory().max(1) as f32;
        let mut top: Vec<Proc> = system
            .processes()
            .values()
            .map(|p| Proc {
                pid: p.pid().as_u32(),
                name: p.name().to_string_lossy().into_owned(),
                cpu: p.cpu_usage(),
                mem: p.memory() as f32 * 100.0 / total,
            })
            .filter(|p| p.cpu > 1.0 || p.mem > 1.0)
            .collect();
        top.sort_by(|a, b| (b.cpu + b.mem).total_cmp(&(a.cpu + a.mem)));
        top.truncate(TOP);
        self.networks.refresh(true);
        let (disk_free, disk_total, disk_io) = disk(&self.downloads).map_or((0, 0, None), |d| (d.0, d.1, Some(d.2)));
        let cpus = system.cpus();
        let mhz = cpus.iter().map(|c| c.frequency()).sum::<u64>() / cpus.len().max(1) as u64;
        let load = System::load_average().ok().map(|l| [l.one, l.five, l.fifteen]);
        let networks = || self.networks.values();
        Sample {
            cpu: system.global_cpu_usage(),
            ram_used: system.used_memory(),
            ram_total: system.total_memory(),
            swap_used: system.used_swap(),
            swap_total: system.total_swap(),
            rss: rss.unwrap_or(0),
            peak_rss: 0,
            disk_free,
            disk_total,
            disk_io,
            net_received: networks().map(|n| n.total_received()).sum(),
            net_sent: networks().map(|n| n.total_transmitted()).sum(),
            packets_received: networks().map(|n| n.total_packets_received()).sum(),
            packets_sent: networks().map(|n| n.total_packets_transmitted()).sum(),
            cpus: Cpus {
                logical: cpus.len(),
                physical: self.physical,
                instance: rmlx_tools::cpu::usable(),
                usable: rmlx_tools::cpu::allowed().len(),
                mhz,
                load,
            },
            system_uptime: Duration::from_secs(System::uptime().unwrap_or(0)),
            uptime: self.started.elapsed(),
            top,
        }
    }
}

pub(crate) fn disk(path: &Path) -> Option<(u64, u64, (u64, u64))> {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let disks = Disks::new_with_refreshed_list().ok()?;
    let disk = disks.iter().filter(|d| path.starts_with(d.mount_point()));
    let disk = disk.max_by_key(|d| d.mount_point().as_os_str().len())?;
    let io = disk.usage();
    Some((disk.available_space(), disk.total_space(), (io.total_read_bytes, io.total_written_bytes)))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    use super::{Measure, Sample, Sampler, SystemSource};

    struct Counting {
        count: Arc<AtomicUsize>,
        rss: Vec<u64>,
    }

    impl Measure for Counting {
        fn measure(&mut self) -> Sample {
            let n = self.count.fetch_add(1, SeqCst);
            Sample { rss: self.rss[n], cpu: 12.5, ..Sample::default() }
        }
    }

    #[tokio::test]
    async fn killing_a_missing_process_says_so() {
        assert_eq!(super::kill(u32::MAX - 1).await, Err(super::KillError::NotFound));
    }

    #[tokio::test]
    async fn a_fixed_sampler_reports_its_sample_before_and_after_a_tick() {
        let sample = Sample { rss: 7, ..Sample::default() };
        let sampler = Sampler::fixed(sample.clone());
        assert_eq!(*sampler.latest(), sample);
        sampler.sample().await;
        assert_eq!(*sampler.latest(), Sample { peak_rss: 7, ..sample });
    }

    #[tokio::test]
    async fn readers_never_measure_and_each_tick_measures_once() {
        let count = Arc::new(AtomicUsize::new(0));
        let missing = BTreeMap::from([("aria2".to_owned(), vec!["aria2c".to_owned()])]);
        let source = Counting { count: Arc::clone(&count), rss: vec![300, 100] };
        let sampler = Sampler::new(Box::new(source), missing.clone());
        for _ in 0..50 {
            assert_eq!(*sampler.latest(), Sample::default(), "nothing before the first tick");
        }
        assert_eq!(count.load(SeqCst), 0);

        sampler.sample().await;
        for _ in 0..50 {
            assert_eq!((sampler.latest().rss, sampler.latest().cpu), (300, 12.5));
        }
        assert_eq!(count.load(SeqCst), 1);

        sampler.sample().await;
        let latest = sampler.latest();
        assert_eq!((latest.rss, latest.peak_rss), (100, 300), "the peak is the highest RSS sampled");
        assert_eq!(count.load(SeqCst), 2);
        assert_eq!(sampler.missing(), &missing);
    }

    #[test]
    fn the_system_source_measures_this_machine() {
        let dir = tempfile::tempdir().unwrap();
        let sample = SystemSource::new(dir.path().into()).unwrap().measure();
        assert!(sample.ram_total > 0 && sample.rss > 0 && sample.disk_total > 0, "{sample:?}");
    }
}
