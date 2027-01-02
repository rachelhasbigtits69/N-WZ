//! Fuzzes session string parsing.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rmlx_telegram::session::Session;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = Session::parse("USER_SESSION_STRING", text);
    }
});
