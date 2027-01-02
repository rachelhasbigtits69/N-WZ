//! Fuzzes link classification with arbitrary text.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rmlx_engine::args::link::classify;

fuzz_target!(|data: &[u8]| {
    if let Ok(link) = std::str::from_utf8(data) {
        let _ = classify(link);
    }
});
