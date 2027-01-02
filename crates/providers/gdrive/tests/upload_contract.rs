//! Runs the uploader contract suite for `gdrive` against the fake Drive.

#[allow(dead_code)]
#[path = "support/drive.rs"]
mod drive;

use std::sync::Arc;

use drive::{FakeDrive, OnFake, Stored, pickle};
use rmlx_testkit::{Env, uploader_contract};
use rmlx_types::{Destination, FileSet};

fn on_fake(env: &Env) -> OnFake {
    let drive = FakeDrive::start([]);
    let stored =
        Stored { bot_token: Some(pickle("bot", &drive.token_uri())), folder: env.folder(), ..Stored::default() };
    OnFake { drive, stored: Arc::new(stored) }
}

uploader_contract!(on_fake, |env: &Env| (
    FileSet::from(vec![env.file("a.bin", 3 << 20).unwrap()]),
    Destination::GDrive { id: Some("tp:dest".into()), index: None }
));
