//! Test fixture resolver that resolves links and magnets to themselves after a short wait and traps on `trap.` hosts.
//! `slow`: keeps a `torrent` value until the task is cancelled; `stuck.` hosts never look.

use std::time::Duration;

use rmlx_plugin_api::resolver::{Guest, export_resolver};
use rmlx_plugin_api::types::{DirectFile, Error, ErrorKind, Resolution, Resolved, Source};
use rmlx_plugin_api::{kv, task};

struct Resolver;

impl Guest for Resolver {
    fn accepts(source: Source) -> Option<u8> {
        matches!(source, Source::Url(_) | Source::Magnet(_)).then_some(1)
    }

    fn resolve(source: Source) -> Result<Resolution, Error> {
        task::progress(0, Some(1));
        std::thread::sleep(Duration::from_millis(50));
        let resolved = match source {
            Source::Url(url) if url.contains("://trap.") => unreachable!("a trap"),
            Source::Url(url) if url.contains("://slow.") => return slow(true),
            Source::Url(url) if url.contains("://stuck.") => return slow(false),
            Source::Url(url) => {
                Resolved::Direct(vec![DirectFile { url, headers: Vec::new(), name: None, size: None, path: None }])
            }
            Source::Magnet(magnet) => Resolved::Magnet(magnet),
            _ => return Err(Error::failed("plugin_failed", "not a source it takes")),
        };
        task::progress(1, Some(1));
        Ok(Resolution { resolved, release: None })
    }

    fn release(_: String) {}
}

fn slow(looks: bool) -> Result<Resolution, Error> {
    kv::set("torrent", "added")?;
    while !(looks && task::cancelled()) {
        std::thread::sleep(Duration::from_millis(50));
    }
    kv::delete("torrent")?;
    Err(Error { kind: ErrorKind::Cancelled, ..Error::failed("cancelled", "stopped") })
}

export_resolver!(Resolver);
