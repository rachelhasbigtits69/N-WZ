//! Tests that the default features register every built-in provider.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use rmlx_tools::{Host, Registry, Roots, Spec, Supervisor};
use rmlx_types::{OptionValue, Settings, StepId};

#[cfg(all(feature = "archive", feature = "media"))]
mod parity;
#[cfg(all(feature = "archive", feature = "media"))]
mod pipeline;
#[cfg(all(
    feature = "http",
    feature = "torrent",
    feature = "aria2",
    feature = "qbittorrent",
    feature = "tg-transfer",
    feature = "ytdlp",
    feature = "gdrive",
    feature = "rclone"
))]
mod routing;

struct NoSettings;

impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

fn tools(dir: &Path, names: &[&str]) -> Registry {
    for name in names {
        std::fs::write(dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)), "").unwrap();
    }
    let roots = Roots { config: BTreeMap::new(), images: dir.join("none"), path: vec![dir.to_owned()] };
    Registry::discover(roots).unwrap()
}

fn host(tools: Registry) -> Host {
    let clock = Arc::new(std::time::Instant::now);
    Host {
        tools: Arc::new(tools),
        data: "data".into(),
        settings: Arc::new(NoSettings),
        daemon: Arc::new(move |spec: Spec| {
            Arc::new(Supervisor::new(spec, "data/run".into(), "downloads".into(), clock.clone()))
        }),
    }
}

#[cfg(all(
    feature = "http",
    feature = "torrent",
    feature = "aria2",
    feature = "qbittorrent",
    feature = "tg-transfer",
    feature = "ytdlp",
    feature = "gdrive",
    feature = "rclone",
    feature = "jdownloader",
    feature = "sabnzbd",
    feature = "seedr",
    feature = "tg-clone",
    feature = "youtube",
    feature = "archive",
    feature = "media"
))]
#[test]
fn the_default_features_register_every_built_in() {
    let built = super::build(&host(Registry::default()), None, &HashSet::new(), Default::default());
    let downloaders: Vec<_> = built.downloaders.ids().collect();
    assert_eq!(
        downloaders,
        [
            "http",
            "torrent",
            "aria2",
            "qbittorrent",
            "tg-transfer",
            "ytdlp",
            "gdrive",
            "rclone",
            "jdownloader",
            "sabnzbd"
        ]
    );
    assert_eq!(built.uploaders.ids().collect::<Vec<_>>(), ["tg-transfer", "gdrive", "rclone", "youtube", "saved"]);
    assert_eq!(built.cloners.ids().collect::<Vec<_>>(), ["gdrive", "rclone", "tg-clone"]);
    assert_eq!(built.remotes.ids().collect::<Vec<_>>(), ["gdrive", "rclone"]);
    assert_eq!(built.accounts.ids().collect::<Vec<_>>(), ["seedr"]);
    assert_eq!(built.search.ids().collect::<Vec<_>>(), ["torrent-api", "qbittorrent"]);
    assert!(built.seedr_links.is_some());
    let mut steps: Vec<_> = built.steps.iter().map(|s| s.id()).collect();
    steps.sort();
    assert_eq!(
        steps,
        [
            StepId::RemoveExcluded,
            StepId::Join,
            StepId::Extract,
            StepId::FfmpegCustom,
            StepId::Metadata,
            StepId::NameSwap,
            StepId::Screenshots,
            StepId::Convert,
            StepId::SampleVideo,
            StepId::Compress,
            StepId::Split
        ]
    );
}
