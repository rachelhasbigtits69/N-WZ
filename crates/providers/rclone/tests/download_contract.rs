//! Runs the downloader contract suite for `rclone` against the fake program.

#[expect(dead_code)]
#[path = "support/fake.rs"]
mod fake;

use fake::{OnFake, Stored};
use rmlx_testkit::downloader_contract;
use rmlx_types::Source;

fn on_fake(_: &rmlx_testkit::Env) -> OnFake {
    let conf = "[src]\ntype = fake\nfiles = dir/a.bin:65536 dir/sub/b.bin:1000\n";
    OnFake { stored: Stored { bot: Some(conf.into()), ..Stored::default() } }
}

downloader_contract!(on_fake, |_env| Source::RclonePath("src:dir".into()));
