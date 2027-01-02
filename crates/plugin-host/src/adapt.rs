//! Plugins as the core traits: shared helpers for the adapters. `for_task`: a call that lasts as long as its task;
//! `blocking`: runs a quick call on its own thread and runtime, `None` past the timeout; `name`: the plugin's name,
//! used as adapter id.

mod archive;
mod command;
mod convert;
mod downloader;
mod resolver;
mod search;
mod uploader;

use std::future::Future;
use std::time::Duration;

pub use archive::{PluginCompressor, PluginExtractor};
pub use command::PluginCommand;
pub use downloader::PluginDownloader;
pub use resolver::PluginResolver;
use rmlx_types::TaskCtx;
pub use search::PluginSearch;
pub use uploader::PluginUploader;

use crate::runtime::{Call, Plugin};

const QUICK: Duration = Duration::from_secs(5);

fn for_task(ctx: &TaskCtx) -> Call {
    Call { task: Some(ctx.clone()), timeout: Some(Duration::MAX), actor: None }
}

fn blocking<T: Send, Fut: Future<Output = T>>(call: impl FnOnce() -> Fut + Send) -> Option<T> {
    std::thread::scope(|scope| {
        let run = scope.spawn(|| {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
            runtime.block_on(async { tokio::time::timeout(QUICK, call()).await }).ok()
        });
        run.join().ok().flatten()
    })
}

fn name(plugin: &Plugin) -> &str {
    &plugin.manifest().name
}
