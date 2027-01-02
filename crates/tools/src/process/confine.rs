//! Confinement of the bot and its children. `harden_self`: no core dumps or memory reads, call first; `spawn`: applies
//! Landlock, `no_new_privs` and CPU settings; `limit`: resource limits; `restrict`: Landlock rules; `tool_folder`:
//! readable tool directory; `landlock_enforced`: kernel check.

use std::io;

#[cfg(target_os = "linux")]
use super::Access;
use super::Run;

pub fn harden_self() -> io::Result<Option<&'static str>> {
    #[cfg(unix)]
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    #[cfg(target_os = "linux")]
    {
        rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)?;
        if !linux::landlock_enforced() {
            return Ok(Some("this kernel has no Landlock: tools run without file confinement (architecture §21.6)"));
        }
    }
    Ok(None)
}

#[cfg(target_os = "linux")]
pub(super) fn spawn(command: &mut tokio::process::Command, run: &Run) -> io::Result<tokio::process::Child> {
    let runtime = tokio::runtime::Handle::try_current().map_err(io::Error::other)?;
    std::thread::scope(|scope| {
        let spawned = scope.spawn(|| {
            let _runtime = runtime.enter();
            if let Access::Confined { read, write } = &run.access {
                linux::restrict(run, read, write)?;
            }
            crate::cpu::apply::on_spawn_thread(&run.cpu)?;
            command.spawn()
        });
        spawned.join().map_err(|_| io::Error::other("the spawn thread panicked"))?
    })
}

#[cfg(not(target_os = "linux"))]
pub(super) fn spawn(command: &mut tokio::process::Command, _run: &Run) -> io::Result<tokio::process::Child> {
    command.spawn()
}

pub(super) fn limit(child: &tokio::process::Child, run: &Run) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    if matches!(run.access, Access::Confined { .. })
        && let Some(pid) = child.id().and_then(|pid| rustix::process::Pid::from_raw(pid.cast_signed()))
    {
        linux::limits(pid, run.memory)?;
    }
    #[cfg(target_os = "macos")]
    if let Some(pid) = child.id() {
        crate::cpu::apply::on_child(pid, &run.cpu)?;
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = (child, run);
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io;
    use std::path::{Path, PathBuf};

    use landlock::{
        ABI, Access, AccessFs, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus, path_beneath_rules,
    };
    use rustix::process::{Pid, Resource, Rlimit, getrlimit, prlimit};

    use super::Run;

    const ABI_KNOWN: ABI = ABI::V10;
    const SYSTEM: [&str; 7] = ["/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/etc/ld.so.cache"];
    const READ: [&str; 12] = [
        "/etc/ssl",
        "/etc/ca-certificates",
        "/etc/pki",
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/host.conf",
        "/etc/nsswitch.conf",
        "/etc/gai.conf",
        "/etc/localtime",
        "/dev/urandom",
        "/proc",
        "/sys/devices/system/cpu",
    ];
    const OPEN_FILES: u64 = 4096;
    const PROCESSES: u64 = 512;

    pub(super) fn restrict(run: &Run, read: &[PathBuf], write: &[PathBuf]) -> io::Result<()> {
        rustix::thread::set_no_new_privs(true)?;
        let readable = SYSTEM
            .iter()
            .chain(&READ)
            .map(PathBuf::from)
            .chain([tool_folder(&run.program)])
            .chain(run.cpu.cap.iter().map(|cap| cap.cpulimit.clone()))
            .chain(read.iter().cloned());
        let writable = [run.dir.clone(), "/dev/null".into()].into_iter().chain(write.iter().cloned());
        Ruleset::default()
            .handle_access(AccessFs::from_all(ABI_KNOWN))
            .and_then(|ruleset| ruleset.create())
            .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(readable, AccessFs::from_read(ABI_KNOWN))))
            .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(writable, AccessFs::from_all(ABI_KNOWN))))
            .and_then(|ruleset| ruleset.restrict_self())
            .map(drop)
            .map_err(io::Error::other)
    }

    fn tool_folder(program: &Path) -> PathBuf {
        let up = |path: &Path, marker: &str| {
            path.ancestors().skip(1).find(|dir| dir.join(marker).is_file()).map(Path::to_path_buf)
        };
        up(program, "tool.toml")
            .or_else(|| std::fs::canonicalize(program).ok().and_then(|real| up(&real, "pyvenv.cfg")))
            .unwrap_or_else(|| program.to_owned())
    }

    pub(super) fn limits(pid: Pid, memory: Option<u64>) -> io::Result<()> {
        let limits = [(Resource::Nofile, Some(OPEN_FILES)), (Resource::Nproc, Some(PROCESSES)), (Resource::As, memory)];
        for (resource, limit) in limits {
            let Some(limit) = limit else { continue };
            let limit = getrlimit(resource).maximum.map_or(limit, |max| max.min(limit));
            match prlimit(Some(pid), resource, Rlimit { current: Some(limit), maximum: Some(limit) }) {
                Err(rustix::io::Errno::SRCH) => return Ok(()),
                set => _ = set?,
            }
        }
        Ok(())
    }

    pub(super) fn landlock_enforced() -> bool {
        let probe = std::thread::spawn(|| {
            Ruleset::default()
                .handle_access(AccessFs::from_all(ABI_KNOWN))
                .and_then(|ruleset| ruleset.create())
                .and_then(|ruleset| ruleset.restrict_self())
                .is_ok_and(|status| status.ruleset != RulesetStatus::NotEnforced)
        });
        probe.join().unwrap_or(false)
    }

    #[test]
    fn a_linked_venv_program_reads_its_venv_and_a_plain_one_only_itself() {
        let root = tempfile::tempdir().unwrap();
        let venv = root.path().join("venv");
        std::fs::create_dir_all(venv.join("bin")).unwrap();
        std::fs::write(venv.join("pyvenv.cfg"), "").unwrap();
        std::fs::write(venv.join("bin/yt-dlp"), "").unwrap();
        let link = root.path().join("yt-dlp");
        std::os::unix::fs::symlink(venv.join("bin/yt-dlp"), &link).unwrap();
        assert_eq!(tool_folder(&link), venv.canonicalize().unwrap());
        let plain = root.path().join("ffmpeg");
        std::fs::write(&plain, "").unwrap();
        assert_eq!(tool_folder(&plain), plain);
    }
}
