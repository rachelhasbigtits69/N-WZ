//! Tests that each plugin world imports and exports only what its kind may use.

#![cfg(test)]

use wit_parser::{Resolve, WorldItem};

const WORLDS: [(&str, bool, &[&str]); 7] = [
    ("command", false, &["invoke", "press"]),
    ("resolver", true, &["accepts", "resolve", "release"]),
    ("uploader", true, &["upload"]),
    ("search", false, &["kinds", "search"]),
    ("extractor", true, &["handles", "extract"]),
    ("compressor", true, &["formats", "compress"]),
    ("downloader", true, &["accepts", "download"]),
];

#[test]
fn each_world_imports_and_exports_what_its_kind_may_use() {
    let mut resolve = Resolve::default();
    let (package, _) = resolve.push_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/wit")).unwrap();
    assert_eq!(resolve.packages[package].worlds.len(), WORLDS.len());
    for (name, task, exports) in WORLDS {
        let world = &resolve.worlds[resolve.select_world(&[package], Some(name)).unwrap()];
        let names = |items: Vec<String>| {
            let mut items: Vec<String> = items
                .into_iter()
                .map(|n| n.trim_start_matches("rmlx:plugin/").trim_end_matches("@0.3.1").into())
                .collect();
            items.sort();
            items
        };
        let mut want = vec!["config", "fs", "http", "kv", "log", "run", "types"];
        if task {
            want.push("task");
        }
        if name == "command" {
            want.push("ai");
        }
        want.sort_unstable();
        assert_eq!(
            names(
                world
                    .imports
                    .iter()
                    .filter(|(_, item)| !matches!(item, WorldItem::Type { .. }))
                    .map(|(k, _)| resolve.name_world_key(k))
                    .collect()
            ),
            want,
            "{name} imports"
        );
        let mut exports = exports.to_vec();
        exports.sort_unstable();
        assert_eq!(names(world.exports.keys().map(|k| resolve.name_world_key(k)).collect()), exports, "{name} exports");
    }
}
