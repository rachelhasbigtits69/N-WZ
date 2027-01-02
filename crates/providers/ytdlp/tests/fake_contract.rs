//! Runs the downloader contract suite for `ytdlp` against the fake program.

#[path = "support/fake.rs"]
mod fake;

use fake::OnFake;
use rmlx_testkit::downloader_contract;

downloader_contract!(|_| OnFake);
