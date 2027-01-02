//! Tests that no crate outside `tools` starts processes directly, except the plugin test harness.

#![cfg(test)]

use std::fs;
use std::path::{Path, PathBuf};

fn offenders(crates: &Path) -> Vec<PathBuf> {
    let (mut found, mut dirs) = (Vec::new(), vec![crates.to_owned()]);
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path != crates.join("tools")
                    && path != crates.join("plugin-template")
                    && !path.ends_with("tests")
                    && !path.ends_with("target")
                {
                    dirs.push(path);
                }
                continue;
            }
            let in_src = path.components().any(|c| c.as_os_str() == "src");
            if in_src
                && path.extension().is_some_and(|ext| ext == "rs")
                && fs::read_to_string(&path)
                    .unwrap()
                    .lines()
                    .any(|line| line.contains("process::") && line.contains("Command"))
            {
                found.push(path);
            }
        }
    }
    found
}

#[test]
fn only_the_runner_starts_programs() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let found = offenders(&crates);
    assert!(found.is_empty(), "start programs through rmlx_tools::process: {found:?}");
}

#[test]
fn a_command_outside_tools_is_found() {
    let tmp = tempfile::tempdir().unwrap();
    for (dir, source) in [("tools/src", "use std::process::Command;"), ("x/src", "std::process::Command::new(\"sh\");")]
    {
        fs::create_dir_all(tmp.path().join(dir)).unwrap();
        fs::write(tmp.path().join(dir).join("lib.rs"), source).unwrap();
    }
    assert_eq!(offenders(tmp.path()), [tmp.path().join("x/src/lib.rs")]);
}
