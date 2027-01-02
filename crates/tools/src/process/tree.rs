//! `Tree`: a child and its descendants (Unix process group, Windows job object with CPU limit); `kill`: kills them all
//! once.

use std::io;

use crate::cpu::CpuLimit;

pub(super) struct Tree {
    #[cfg(unix)]
    group: Option<rustix::process::Pid>,
    #[cfg(windows)]
    job: Option<win32job::Job>,
}

impl Tree {
    pub(super) fn new(child: &tokio::process::Child, limit: &CpuLimit) -> io::Result<Self> {
        #[cfg(unix)]
        {
            let _ = limit;
            Ok(Self { group: child.id().and_then(|id| rustix::process::Pid::from_raw(id.cast_signed())) })
        }
        #[cfg(windows)]
        {
            use win32job::{ExtendedLimitInfo, PriorityClass};
            let mut info = ExtendedLimitInfo::new();
            info.limit_kill_on_job_close();
            if !limit.cpus.is_empty() {
                let bits = usize::BITS as usize;
                info.limit_affinity(limit.cpus.iter().filter(|&&cpu| cpu < bits).fold(0, |mask, &cpu| mask | 1 << cpu));
            }
            match limit.nice {
                15.. => _ = info.limit_priority_class(PriorityClass::Idle),
                1.. => _ = info.limit_priority_class(PriorityClass::BelowNormal),
                ..0 => _ = info.limit_priority_class(PriorityClass::AboveNormal),
                0 => {}
            }
            let job = win32job::Job::create_with_limit_info(&info).map_err(io::Error::other)?;
            if let Some(handle) = child.raw_handle() {
                job.assign_process(handle as isize).map_err(io::Error::other)?;
            }
            Ok(Self { job: Some(job) })
        }
    }

    pub(super) fn kill(&mut self) {
        #[cfg(unix)]
        if let Some(group) = self.group.take() {
            _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        #[cfg(windows)]
        drop(self.job.take());
    }
}

impl std::fmt::Debug for Tree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tree").finish_non_exhaustive()
    }
}
