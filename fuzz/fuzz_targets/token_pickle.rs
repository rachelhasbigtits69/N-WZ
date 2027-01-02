//! Fuzzes reading of Google Drive `token.pickle` files.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rmlx_provider_gdrive::reads_token_pickle(data);
});
