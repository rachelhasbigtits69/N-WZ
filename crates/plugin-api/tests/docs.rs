//! Checks the docs that rustdoc can't. `every_plugin_toml_in_the_docs_is_accepted`: each complete `plugin.toml` of the
//! README and the guide parses, and `settings.md`'s fragment too. `blocks`: the TOML blocks of a page.

#![cfg(all(test, feature = "manifest"))]

use std::path::Path;

use rmlx_plugin_api::manifest::Manifest;

fn blocks(page: &str) -> impl Iterator<Item = &str> {
    page.split("```toml\n").skip(1).filter_map(|rest| rest.split("```").next())
}

#[test]
fn every_plugin_toml_in_the_docs_is_accepted() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let pages = std::fs::read_dir(root.join("docs")).unwrap().map(|page| page.unwrap().path());
    let mut checked = 0;
    for page in pages.chain([root.join("README.md")]) {
        let text = std::fs::read_to_string(&page).unwrap().replace("\r\n", "\n");
        for block in blocks(&text) {
            let whole = match block.trim_start() {
                fragment if fragment.starts_with("[config_schema") => {
                    format!("name = \"docs\"\nversion = \"0.1.0\"\nkind = \"search\"\napi = \"0.3\"\n{fragment}")
                }
                manifest if manifest.starts_with("name = ") => manifest.to_owned(),
                _ => continue,
            };
            Manifest::parse(&whole).unwrap_or_else(|e| panic!("{}: {e}\n{whole}", page.display()));
            checked += 1;
        }
    }
    assert_eq!(checked, 11);
}
