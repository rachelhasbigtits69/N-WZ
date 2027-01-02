//! Fuzzes parsing of plugin manifests.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rmlx_plugin_api::manifest::Manifest;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = Manifest::parse(text);
    }
});
