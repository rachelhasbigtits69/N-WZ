//! Tests that the registry names both archive providers, in order, on a host with no tools.

use std::path::PathBuf;
use std::sync::Arc;

use rmlx_provider_archive::{compressors, extractors};
use rmlx_tools::{Host, Registry};
use rmlx_types::{OptionValue, Settings};

struct NoSettings;

impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

fn host() -> Host {
    Host {
        tools: Arc::new(Registry::default()),
        data: PathBuf::new(),
        settings: Arc::new(NoSettings),
        daemon: Arc::new(|_| unreachable!("archive runs no daemon")),
    }
}

#[test]
fn the_registry_names_both_providers() {
    let ids: Vec<String> = extractors(&host()).iter().map(|x| x.id().to_owned()).collect();
    assert_eq!(ids, ["archive", "7z"]);
    let ids: Vec<String> = compressors(&host()).iter().map(|x| x.id().to_owned()).collect();
    assert_eq!(ids, ["archive", "7z"]);
}
