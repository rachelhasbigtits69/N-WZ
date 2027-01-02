//! `clean`: builds a child's entire environment from scratch, with `HOME` and `TMPDIR` in the task folder, as an
//! absolute path since the child starts inside it. On Windows the processor type goes along: without it SABnzbd takes a
//! busy PC for a 32-bit one and ends.

use std::env;
use std::ffi::OsString;

use super::Run;

#[cfg(unix)]
const SYSTEM_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

pub(super) fn clean(run: &Run) -> Vec<(OsString, OsString)> {
    let dir = std::path::absolute(&run.dir).map_or_else(|_| OsString::from(&run.dir), OsString::from);
    let folder = run.program.parent().filter(|folder| !folder.as_os_str().is_empty());
    let mut path: Vec<_> = folder.map(ToOwned::to_owned).into_iter().collect();
    #[cfg(unix)]
    path.extend(env::split_paths(SYSTEM_PATH));
    let mut vars =
        vec![("HOME".into(), dir.clone()), ("TMPDIR".into(), dir.clone()), ("LANG".into(), "C.UTF-8".into())];
    #[cfg(windows)]
    {
        let root = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let system = std::path::PathBuf::from(&root);
        path.extend([system.join("System32"), system.clone(), system.join(r"System32\Wbem")]);
        vars.extend([("TEMP".into(), dir.clone()), ("TMP".into(), dir)]);
        vars.push(("SystemRoot".into(), root));
        for key in ["PATHEXT", "COMSPEC", "PROCESSOR_ARCHITECTURE"] {
            if let Some(value) = env::var_os(key) {
                vars.push((key.into(), value));
            }
        }
    }
    if let Ok(path) = env::join_paths(path) {
        vars.push(("PATH".into(), path));
    }
    vars.extend(run.env.iter().cloned());
    vars
}
