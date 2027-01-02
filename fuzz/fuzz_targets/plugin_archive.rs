//! Fuzzes unpacking of plugin archives.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rmlx_plugin_host::unpack;

fuzz_target!(|data: &[u8]| {
    let Ok(dir) = tempfile::tempdir() else { return };
    let _ = unpack(data, &dir.path().join("out"));
});
