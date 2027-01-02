//! Exports the target triple for `rmlx --version`, which self-update also reads to pick a release archive.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if let Ok(target) = std::env::var("TARGET") {
        println!("cargo::rustc-env=RMLX_TARGET={target}");
    }
}
