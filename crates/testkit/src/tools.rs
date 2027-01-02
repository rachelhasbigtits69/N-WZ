//! `require`: finds a real tool for tests, skipping when missing unless `RMLX_REQUIRE_TOOLS=1` makes that a failure.

use std::env;
use std::path::PathBuf;

#[must_use]
pub fn require(name: &str) -> Option<PathBuf> {
    let names: &[&str] = if name == "7z" { &["7z", "7zz"] } else { &[name] };
    let dirs = env::var_os("PATH").map(|p| env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let found = dirs
        .iter()
        .find_map(|dir| names.iter().flat_map(|n| [dir.join(n), dir.join(format!("{n}.exe"))]).find(|p| p.is_file()));
    if found.is_none() {
        assert!(env::var_os("RMLX_REQUIRE_TOOLS").is_none(), "RMLX_REQUIRE_TOOLS is set but {name} is missing");
        eprintln!("skipped: {name} isn't installed");
    }
    found
}
