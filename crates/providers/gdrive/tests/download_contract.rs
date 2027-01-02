//! Runs the downloader contract suite for `gdrive` against the fake Drive.

#[allow(dead_code)]
#[path = "support/drive.rs"]
mod drive;

use std::sync::Arc;

use drive::{FakeDrive, OnFake, Stored, file, pickle};
use rmlx_testkit::{Env, downloader_contract, fixture_bytes};
use rmlx_types::Source;

fn on_fake(env: &Env) -> OnFake {
    let drive = FakeDrive::start([("1AbCdEfGhIjKlMnOpQr", file("clip.mp4", None, &fixture_bytes(65_536)))]);
    let stored =
        Stored { bot_token: Some(pickle("bot", &drive.token_uri())), folder: env.folder(), ..Stored::default() };
    OnFake { drive, stored: Arc::new(stored) }
}

downloader_contract!(on_fake, |_env| Source::GDriveId(
    "https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQr/view".into()
));
