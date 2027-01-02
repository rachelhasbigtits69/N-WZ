//! Applying a `CpuLimit` outside Windows. `on_spawn_thread`: Linux affinity and nice, inherited by the child;
//! `on_child`: macOS nice; `renice`: keeps the bot's nice if raising is refused.

use std::io;

use super::CpuLimit;

#[cfg(target_os = "linux")]
pub(crate) fn on_spawn_thread(limit: &CpuLimit) -> io::Result<()> {
    if !limit.cpus.is_empty() {
        let mut set = rustix::thread::CpuSet::new();
        for &cpu in &limit.cpus {
            set.set(cpu);
        }
        rustix::thread::sched_setaffinity(None, &set)?;
    }
    if limit.nice != 0 {
        renice(None, limit.nice)?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn on_child(pid: u32, limit: &CpuLimit) -> io::Result<()> {
    if limit.nice != 0 {
        renice(rustix::process::Pid::from_raw(pid as i32), limit.nice)?;
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn renice(pid: Option<rustix::process::Pid>, nice: i32) -> io::Result<()> {
    match rustix::process::setpriority_process(pid, nice) {
        Err(rustix::io::Errno::ACCESS | rustix::io::Errno::PERM) => Ok(()),
        set => Ok(set?),
    }
}
