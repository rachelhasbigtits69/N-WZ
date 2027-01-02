//! Fuzzes argument parsing, checking that printed arguments parse back the same.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rmlx_engine::args::parse;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let args = parse(text);
    assert_eq!(parse(&args.to_string()), args, "{text:?}");
    let _ = args.task(false);
    let _ = args.task(true);
});
