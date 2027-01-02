//! Fuzzes the `rclone.conf` safety check.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rmlx_types::options::rclone_conf;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = rclone_conf::check(text);
    }
});
