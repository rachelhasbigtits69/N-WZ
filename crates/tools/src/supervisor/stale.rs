//! `clean_stale`: kills daemons left by a crashed run and removes their secret config files, only when `identity`
//! shows the pid is still the same process, since pids are reused.

use std::fs;
use std::io;
use std::path::Path;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

pub fn clean_stale(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    let mut sys = System::new().map_err(io::Error::other)?;
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "pid") {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        if let Some((pid, recorded)) = text.split_once(' ')
            && let Ok(pid) = pid.parse()
            && identity(&mut sys, pid).as_deref() == Some(recorded)
            && let Some(process) = sys.process(Pid::from_u32(pid))
        {
            #[cfg(unix)]
            if let Some(group) = rustix::process::Pid::from_raw(pid.cast_signed()) {
                _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            }
            process.kill();
        }
        if let Some(name) = path.file_stem() {
            let mut config = name.to_owned();
            config.push(".conf");
            _ = fs::remove_file(dir.join(name).join(config));
        }
        fs::remove_file(&path)?;
    }
    Ok(())
}

pub(super) fn identity(sys: &mut System, pid: u32) -> Option<String> {
    let pid = Pid::from_u32(pid);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    let process = sys.process(pid)?;
    Some(format!("{} {}", process.start_time(), process.name().to_string_lossy()))
}
