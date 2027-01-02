//! Builds a plugin for `wasm32-wasip2` from a test. `build`: compiles the package in release and returns the `.wasm`;
//! `target_dir`: where cargo output goes.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Builds the plugin `package` of the `Cargo.toml` at `manifest` and returns the path of its `.wasm` file.
///
/// It runs `cargo build --release --target wasm32-wasip2 -p <package>` and waits for it. Cargo's output goes to the
/// terminal. The files go to a folder `plugin-guests` in `CARGO_TARGET_DIR` if that is set, else under the target
/// folder of the running test. The first build takes a while; later ones only check that nothing changed.
///
/// `package` is `name` in the plugin's `[package]`, which needs `crate-type = ["cdylib"]` in `[lib]` and no other
/// `name` there.
///
/// ```no_run
/// use std::path::Path;
///
/// let project = Path::new(env!("CARGO_MANIFEST_DIR"));
/// let wasm = rmlx_plugin_template::build(&project.join("Cargo.toml"), "hello")?;
/// # Ok::<(), std::io::Error>(())
/// ```
///
/// # Errors
///
/// When cargo can't start, or when the build fails: `building the hello plugin failed: ...`. The reason is in cargo's
/// output above it. [Troubleshooting](crate::guide::troubleshooting) has the usual ones.
pub fn build(manifest: &Path, package: &str) -> io::Result<PathBuf> {
    let target = target_dir()?.join("plugin-guests");
    let status = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")))
        .args(["build", "--release", "--target", "wasm32-wasip2", "-p", package, "--manifest-path"])
        .arg(manifest)
        .arg("--target-dir")
        .arg(&target)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!("building the {package} plugin failed: {status}")));
    }
    Ok(target.join("wasm32-wasip2/release").join(format!("{}.wasm", package.replace('-', "_"))))
}

fn target_dir() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        return Ok(dir.into());
    }
    let exe = std::env::current_exe()?;
    exe.ancestors()
        .nth(3)
        .map(Path::to_path_buf)
        .ok_or_else(|| io::Error::other("the test binary has no target folder"))
}
