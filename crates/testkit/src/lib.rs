//! Contract suites for every provider trait, fake providers and protocol fakes. `Check`: rule result; `block_on`: runs
//! an async check; `with_env`: types constructor closures. Each `*_contract!` macro turns rules into tests.

mod ai;
pub mod command;
mod env;
mod fake;
pub mod media;
mod remote;
mod rules;
mod server;
pub mod stream;
pub mod tools;
pub mod transfer;
mod update;

use std::future::Future;

pub use ai::{FakeAssistant, FakeComplete};
pub use command::FakeCommand;
pub use env::Env;
pub use media::compressor::FakeCompressor;
pub use media::extractor::FakeExtractor;
pub use media::prober::FakeProber;
pub use media::thumbnailer::FakeThumbnailer;
pub use media::transcoder::FakeTranscoder;
pub use remote::{FakeAccount, FakeRemote, FakeSeedrLinks};
pub use server::{FixtureServer, PAGE, fixture_bytes, refused_url};
pub use stream::{FakeDaemonUi, FakeStreamProbe, FakeStreamer};
pub use transfer::cloner::FakeCloner;
pub use transfer::downloader::FakeDownloader;
pub use transfer::resolver::FakeResolver;
pub use transfer::search::FakeSearch;
pub use transfer::torrent::FakeTorrent;
pub use transfer::uploader::FakeUploader;
pub use update::FakeUpdater;

pub type Check = Result<(), String>;

pub fn block_on(check: impl Future<Output = Check>) -> Check {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?.block_on(check)
}

pub fn with_env<T>(env: &Env, make: impl FnOnce(&Env) -> T) -> T {
    make(env)
}

#[doc(hidden)]
#[macro_export]
macro_rules! __contract {
    ($module:ident, $($suite:ident)::+, $new:expr, $input:expr; $($rule:ident),+) => {
        mod $module {
            use super::*;
            use $crate::$($suite)::+ as suite;
            $(
                #[test]
                fn $rule() -> $crate::Check {
                    $crate::block_on(async {
                        let env = $crate::Env::start().await.map_err(|e| e.to_string())?;
                        let provider = $crate::with_env(&env, $new);
                        let input = $crate::with_env(&env, $input);
                        suite::$rule(&provider, &env, &input).await
                    })
                }
            )+
        }
    };
}
